use std::{
    collections::HashMap,
    mem,
    time::{Duration, Instant},
};

use anyhow::Context;
use fast_image_resize::images::Image;
use smithay_client_toolkit::reexports::client::protocol::wl_shm::Format;
use smithay_client_toolkit::reexports::client::{EventQueue, backend::ReadEventsGuard};
use smithay_client_toolkit::seat::keyboard::Modifiers;
use smithay_client_toolkit::shm::slot::Buffer;
use tokio::{
    io::unix::AsyncFd,
    sync::mpsc::{self, UnboundedReceiver, UnboundedSender},
};
use tracing::{debug, trace};

use crate::{
    config_worker::{ConfigEvent, ConfigHandle, RenderBackend},
    gui::{Gui, GuiEvent},
    gui_state::Activation,
    image_resizer::ImageResizer,
    ipc::{Direction, FaroIpc, IpcCommand, Modifier},
    launch::SETTINGS_APP_ID,
    preview_queue::{PreviewQueue, PutOff},
    renderer::{Renderer, SoftwareRenderer, WgpuRenderer},
    repaint::{Painted, Repaint},
    sched::Favored,
    timer::Timer,
    wayland_client::{WaylandClient, capture_to_rgb},
    wayland_client_event::WaylandClientEvent,
};

pub struct Daemon {
    height: u32,
    width: u32,
    /// The size last asked of the compositor, which a configure may differ from.
    requested: (u32, u32),
    /// Where the switcher's top edge is pinned, once a search has shrunk it;
    /// `None` while the compositor centers it.
    top: Option<u32>,
    renderer: Box<dyn Renderer>,
    /// The configured backend the daemon has settled on: the one `renderer` was
    /// built for (even when a GPU backend fell back to software), or one it could
    /// not restart into, so neither case is retried on every loop.
    render_backend: RenderBackend,
    wayland_client: WaylandClient,
    wayland_client_q: EventQueue<WaylandClient>,
    wayland_client_rx: UnboundedReceiver<WaylandClientEvent>,

    renderer_tx: UnboundedSender<()>,
    renderer_rx: UnboundedReceiver<()>,

    preview_resizer: ImageResizer<u32>,

    gui: Gui,
    repaint: Repaint,

    /// Previews that arrived while the switcher was open and would change an
    /// item's width; applied on hide so the open layout doesn't reflow.
    pending_previews: HashMap<u32, (Vec<u8>, u32)>,

    ipc_listener: UnboundedReceiver<IpcCommand>,
    visible: bool,
    /// Preferred fractional scale; kept across shows so the next open starts right.
    scale: f32,
    /// The current surface has had its first layer-shell configure.
    configured: bool,

    screenshot_timer: Timer,

    /// Modifier keys that are required to be pressed for the window to show
    required_modifiers: Vec<Modifier>,

    config_handle: ConfigHandle,

    /// When a held switcher becomes visible; `None` when nothing is held.
    reveal_deadline: Option<Instant>,

    /// The gear was clicked and the daemon is waiting for a focus token.
    settings_request: SettingsRequest,

    /// Windows that get a fresh preview while the switcher is open.
    preview_queue: PreviewQueue,
    /// The switcher has just been hidden: go on with previews once the switch itself is on its way.
    previews_after_hide: bool,
    /// Previews to go on with once nothing moves.
    put_off: PutOff<Picture>,

    /// Keeps the loop, which draws, ahead of other programs while the switcher is open.
    favored: Option<Favored>,

    /// When the current show request arrived, until its first frame is painted.
    first_frame_since: Option<Instant>,

    /// When a held switcher was revealed, until its first visible frame is painted.
    visible_since: Option<Instant>,
}

/// When a freshly requested switcher should appear. A switcher kept open by
/// held modifiers waits `show_delay_ms`, so a quick tap never shows it;
/// without modifiers (`--stay-open`) or with no delay it appears at once
/// (`None`).
fn reveal_at(now: Instant, has_required_modifiers: bool, show_delay_ms: u32) -> Option<Instant> {
    (has_required_modifiers && show_delay_ms > 0).then(|| now + Duration::from_millis(u64::from(show_delay_ms)))
}

/// Whether a modifier that keeps the switcher open is no longer held.
fn required_modifier_released(required: &[Modifier], held: &Modifiers) -> bool {
    required.iter().any(|modifier| !match modifier {
        Modifier::Ctrl => held.ctrl,
        Modifier::Alt => held.alt,
        Modifier::Shift => held.shift,
        Modifier::Super => held.logo,
    })
}

/// What releasing a required modifier does to an open switcher.
#[derive(Debug, PartialEq, Eq)]
enum ModifierRelease {
    /// Switch to the selection.
    Activate(Activation),
    /// Close without choosing.
    Hide,
    /// Nothing is open, or a modifier is still held.
    Ignore,
}

fn on_modifiers_changed(visible: bool, released: bool, selected: Option<Activation>) -> ModifierRelease {
    match (visible && released, selected) {
        (false, _) => ModifierRelease::Ignore,
        (true, Some(activation)) => ModifierRelease::Activate(activation),
        (true, None) => ModifierRelease::Hide,
    }
}

/// Where the switcher's top edge is pinned after a resize. Restyling centers it
/// again; once a search makes it shorter than `full_height` the top is pinned
/// where the full-height window's top is (`monitor_height` is read only then);
/// an existing pin stays.
fn pinned_top(
    top: Option<u32>,
    restyled: bool,
    height: u32,
    full_height: u32,
    monitor_height: impl FnOnce() -> Option<u32>,
) -> Option<u32> {
    let top = if restyled { None } else { top };
    if top.is_none() && height != full_height {
        monitor_height().map(|monitor| monitor.saturating_sub(full_height) / 2)
    } else {
        top
    }
}

/// What to do with a freshly resized preview.
#[derive(Debug, PartialEq, Eq)]
enum PreviewAction {
    /// Show it now.
    Apply,
    /// Keep it until the switcher hides, so an open layout doesn't reflow.
    Hold,
}

/// A preview is applied at once when the switcher is hidden or it keeps the
/// item's current preview size; otherwise it waits.
fn preview_action(visible: bool, current: Option<[usize; 2]>, incoming: [usize; 2]) -> PreviewAction {
    if !visible || current == Some(incoming) {
        PreviewAction::Apply
    } else {
        PreviewAction::Hold
    }
}

/// A preview on its way from the compositor to the screen.
enum Picture {
    /// A window's own contents, as the compositor copied them.
    Captured(u32, Buffer, Format),
    /// Scaled down, ready to show.
    Resized(u32, Image<'static>),
}

/// What woke the daemon loop.
enum Wake {
    /// A held switcher's show delay ran out.
    Reveal,
    /// A preview capture has taken too long to wait for.
    NextPreview,
    /// It is time to try a failed frame again.
    PaintRetry,
    /// The wait for the settings focus token ran out.
    SettingsTokenTimeout,
    /// The Wayland connection has events to read.
    WaylandReadable,
    WaylandClient(Option<WaylandClientEvent>),
    RendererFrame,
    Preview(u32, Image<'static>),
    Ipc(Option<IpcCommand>),
    ScreenshotTimer(Option<()>),
    Gui(GuiEvent),
    Config(ConfigEvent),
}

/// Completes when `deadline` passes; never when there is none.
async fn deadline_elapsed(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await,
        None => std::future::pending().await,
    }
}

/// How long to wait for the compositor's focus token before opening the
/// settings window without one.
const TOKEN_WAIT: Duration = Duration::from_millis(500);

/// Opening the settings window waits briefly for a focus token, so the window
/// (or one already open behind others) can take focus.
#[derive(Debug, Default)]
struct SettingsRequest {
    deadline: Option<Instant>,
}

impl SettingsRequest {
    fn start(&mut self, now: Instant) {
        self.deadline = Some(now + TOKEN_WAIT);
    }

    /// The token, when a request is waiting for it.
    fn token(&mut self, token: String) -> Option<String> {
        self.deadline.take().map(|_| token)
    }

    /// Whether the wait is over without a token; true once per request.
    fn expired(&mut self, now: Instant) -> bool {
        match self.deadline {
            Some(deadline) if now >= deadline => {
                self.deadline = None;
                true
            }
            _ => false,
        }
    }
}

/// Installs the paging test hook: with `FARO_TEST_PAGEOUT` set, SIGUSR1 pushes every page of
/// the daemon out to swap. Only in `page-out-test` builds.
#[cfg(feature = "page-out-test")]
fn spawn_page_out_hook() {
    if std::env::var_os("FARO_TEST_PAGEOUT").is_none() {
        return;
    }
    tokio::spawn(async {
        let Ok(mut usr1) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1()) else {
            return;
        };
        while usr1.recv().await.is_some() {
            crate::memory::page_out();
            tracing::info!("paged out for the test");
        }
    });
}

/// Test hook: with `FARO_TEST_HOLD` set, `--stay-open` waits out the show delay too, so a session
/// without a real keyboard can time it. Only in `page-out-test` builds.
fn hold_for_test() -> bool {
    cfg!(feature = "page-out-test") && std::env::var_os("FARO_TEST_HOLD").is_some()
}

/// Replaces this process with a fresh run of the same binary and arguments,
/// keeping its process ID. Returns only if that fails.
fn restart_in_place() -> anyhow::Error {
    use std::os::unix::process::CommandExt;
    let mut args = std::env::args_os();
    let mut command = std::process::Command::new("/proc/self/exe");
    if let Some(arg0) = args.next() {
        command.arg0(arg0);
    }
    anyhow::Error::new(command.args(args).exec()).context("could not restart the daemon")
}

impl Daemon {
    pub const DEFAULT_REQ_MODIFIER: [Modifier; 1] = [Modifier::Alt];

    pub async fn start() -> anyhow::Result<()> {
        // IPC Listener makes sure that this is the only instance running
        let ipc_listener = FaroIpc::start_server().await?;
        crate::sched::warn_if_lowered();
        crate::setup::first_run();
        let config_handle = ConfigHandle::new();
        #[cfg(feature = "page-out-test")]
        spawn_page_out_hook();

        let (wayland_client, wayland_client_q, wayland_client_rx) = WaylandClient::init()?;

        let (renderer_tx, renderer_rx) = mpsc::unbounded_channel();

        let preview_resizer = ImageResizer::new();
        let render_backend = Self::wanted_backend(&config_handle);
        let renderer: Box<dyn Renderer> = match render_backend {
            RenderBackend::Software => Box::new(SoftwareRenderer::new()),
            backends => match WgpuRenderer::new(backends).await {
                Ok(gpu) => Box::new(gpu),
                Err(err) => {
                    tracing::warn!("GPU rendering unavailable, using the software renderer: {err:#}");
                    Box::new(SoftwareRenderer::new())
                }
            },
        };

        debug!("Initialized wayland layer client");

        let mut daemon = Self {
            height: 400,
            width: 800,
            requested: (800, 400),
            top: None,
            renderer,
            render_backend,
            wayland_client,
            wayland_client_q,
            wayland_client_rx,
            renderer_tx,
            renderer_rx,
            preview_resizer,
            gui: Gui::new(config_handle.get_config()),
            repaint: Repaint::default(),
            pending_previews: HashMap::new(),
            ipc_listener,
            visible: false,
            scale: 1.0,
            configured: false,
            screenshot_timer: Timer::new(Duration::from_secs(5)),
            required_modifiers: Self::DEFAULT_REQ_MODIFIER.to_vec(),
            config_handle,
            settings_request: SettingsRequest::default(),
            preview_queue: PreviewQueue::default(),
            previews_after_hide: false,
            put_off: PutOff::default(),
            reveal_deadline: None,
            favored: None,
            first_frame_since: None,
            visible_since: None,
        };

        Daemon::run_loop(&mut daemon).await
    }

    /// The renderer the configured backend calls for.
    fn wanted_backend(config_handle: &ConfigHandle) -> RenderBackend {
        config_handle.get_config().render_backend.effective()
    }

    async fn run_loop(&mut self) -> anyhow::Result<()> {
        loop {
            self.wayland_client_q.flush()?;

            // The request to switch windows has been sent, so work on previews no longer delays it.
            if mem::take(&mut self.previews_after_hide) && !self.visible {
                self.refresh_next_preview()?;
                self.wayland_client_q.flush()?;
            }

            // The switcher's textures live in its renderer, so a new backend needs a
            // fresh daemon. Waiting until it is hidden, with no request queued,
            // keeps the restart unseen and loses no Alt+Tab.
            let wanted = Self::wanted_backend(&self.config_handle);
            if !self.visible && wanted != self.render_backend && self.ipc_listener.is_empty() {
                tracing::info!(
                    "Restarting to switch the render backend from {:?} to {wanted:?}",
                    self.render_backend
                );
                let err = restart_in_place();
                tracing::warn!("Keeping the {:?} renderer: {err:#}", self.render_backend);
                self.render_backend = wanted;
            }

            let Some(read_guard) = self.wayland_client_q.prepare_read() else {
                self.wayland_client_q.dispatch_pending(&mut self.wayland_client)?;
                continue;
            };

            let wake = self.next_wake(&read_guard).await?;

            // A prepared read blocks every other reader of the connection, including
            // the GPU driver's swapchain, so it is released before anything runs.
            if matches!(wake, Wake::WaylandReadable) {
                read_guard.read()?;
            } else {
                drop(read_guard);
            }

            self.handle(wake).await?;
        }
    }

    /// Waits for whatever wakes the loop next. `read_guard` is borrowed only so
    /// the Wayland connection's descriptor can be polled.
    async fn next_wake(&mut self, read_guard: &ReadEventsGuard) -> anyhow::Result<Wake> {
        // SAFETY: the descriptor is borrowed from `read_guard`, which outlives
        // `async_fd`, and the connection keeps it open and unchanged meanwhile.
        let async_fd = unsafe { AsyncFd::register(read_guard.connection_fd()) }.map_err(std::io::Error::from)?;

        let token_deadline = self.settings_request.deadline;
        let reveal_deadline = self.reveal_deadline;
        let retry_deadline = self.repaint.retry_at();
        let preview_deadline = self.preview_queue.deadline().filter(|_| self.at_rest());
        Ok(tokio::select! {
            _ = deadline_elapsed(reveal_deadline) => Wake::Reveal,
            _ = deadline_elapsed(preview_deadline) => Wake::NextPreview,
            _ = deadline_elapsed(retry_deadline) => Wake::PaintRetry,
            _ = deadline_elapsed(token_deadline) => Wake::SettingsTokenTimeout,
            _ = async_fd.readable() => Wake::WaylandReadable,
            result = self.wayland_client_rx.recv() => Wake::WaylandClient(result),
            Some(()) = self.renderer_rx.recv() => Wake::RendererFrame,
            Some((id, preview_image)) = self.preview_resizer.recv() => Wake::Preview(id, preview_image),
            result = self.ipc_listener.recv() => Wake::Ipc(result),
            result = self.screenshot_timer.wait() => Wake::ScreenshotTimer(result),
            Some(event) = self.gui.recv() => Wake::Gui(event),
            Some(event) = self.config_handle.recv() => Wake::Config(event),
        })
    }

    async fn handle(&mut self, wake: Wake) -> anyhow::Result<()> {
        match wake {
            Wake::Reveal => self.reveal(),
            Wake::NextPreview => self.refresh_next_preview(),
            Wake::SettingsTokenTimeout => {
                if self.settings_request.expired(Instant::now()) {
                    self.open_settings(None)?;
                }
                Ok(())
            }
            Wake::WaylandReadable => {
                self.wayland_client_q.dispatch_pending(&mut self.wayland_client)?;
                Ok(())
            }
            Wake::WaylandClient(result) => {
                let event = result.context("wayland client has crashed")?;
                trace!("received wayland client event {:?}", event);
                self.handle_wayland_event(event).await
            }
            Wake::RendererFrame | Wake::PaintRetry => self.paint(),
            Wake::Preview(id, preview_image) => self.take_picture(Picture::Resized(id, preview_image)),
            Wake::Ipc(result) => {
                let command = result.context("ipc server has crashed")?;
                tracing::debug!("ipc event: {:?}", command);
                self.handle_ipc(command)
            }
            Wake::ScreenshotTimer(result) => {
                result.context("screenshot timer has unexpectedly crashed")?;
                self.capture_previews();
                Ok(())
            }
            Wake::Gui(event) => self.handle_gui_event(event),
            Wake::Config(ConfigEvent::Updated) => {
                self.gui.update_from_config(self.config_handle.get_config());
                // Covers a COSMIC config directory created after the watch was set up.
                self.gui.reload_palette();
                Ok(())
            }
            Wake::Config(ConfigEvent::ThemeChanged) => {
                self.gui.reload_palette();
                if self.visible && self.wayland_client.has_surfaces() {
                    self.request_repaint()?;
                }
                Ok(())
            }
        }
    }

    async fn handle_wayland_event(&mut self, event: WaylandClientEvent) -> anyhow::Result<()> {
        match event {
            WaylandClientEvent::ActivationToken(token) => {
                if let Some(token) = self.settings_request.token(token) {
                    self.open_settings(Some(&token))?;
                }
            }
            WaylandClientEvent::LayerShellConfigure(configure) => {
                let (width, height) = configure.new_size;
                self.width = if width == 0 { self.width } else { width };
                self.height = if height == 0 { self.height } else { height };

                if !self.visible || !self.wayland_client.has_surfaces() {
                    return Ok(());
                }

                self.configured = true;
                self.wayland_client.set_logical_size(self.width, self.height);
                self.renderer.init_surface(
                    &mut self.wayland_client,
                    self.width,
                    self.height,
                    self.scale,
                    self.renderer_tx.clone(),
                )?;
            }
            WaylandClientEvent::LayerShellClosed => {
                tracing::debug!("the compositor closed the switcher surface");
                if self.visible {
                    self.update_visibility(false)?;
                }
            }
            WaylandClientEvent::ScaleChanged(scale) => {
                if (scale - self.scale).abs() > f32::EPSILON {
                    debug!("scale {} -> {}", self.scale, scale);
                    self.scale = scale;
                    if self.visible && self.configured && self.wayland_client.has_surfaces() {
                        self.renderer.init_surface(
                            &mut self.wayland_client,
                            self.width,
                            self.height,
                            self.scale,
                            self.renderer_tx.clone(),
                        )?;
                    }
                }
            }
            WaylandClientEvent::Egui(events) => {
                self.gui.handle_events(events);
                self.fit_if_visible()?;

                if self.gui.needs_repaint() {
                    self.request_repaint()?
                }
            }
            WaylandClientEvent::PaintRequest => {
                if self.repaint.answered(self.gui.is_animating()) {
                    self.paint()?;
                } else {
                    self.refresh_next_preview()?;
                }
            }
            WaylandClientEvent::ModifierChange => {
                let wl_modifiers = self.wayland_client.get_modifiers();

                let released = required_modifier_released(&self.required_modifiers, wl_modifiers);
                match on_modifiers_changed(self.visible, released, self.gui.selected_activation()) {
                    ModifierRelease::Activate(activation) => self.activate(activation)?,
                    ModifierRelease::Hide => self.update_visibility(false)?,
                    ModifierRelease::Ignore => {}
                }
            }
            WaylandClientEvent::TopLevelAdded(id) => {
                self.gui.add_item(id);
                self.fit_if_visible()?;
            }
            WaylandClientEvent::TopLevelActivated(id) => {
                self.gui.signal_item_activation(id);

                // take screenshot for preview
                if self.visible && self.wayland_client.has_surfaces() {
                    return Ok(());
                }

                self.screenshot_timer.ping_after(Duration::from_secs(1)).await?;
            }
            WaylandClientEvent::TopLevelTitleUpdate(id, new_title) => {
                self.gui.update_item_title(id, new_title);
                self.fit_if_visible()?;
            }
            WaylandClientEvent::TopLevelAppIdUpdate(id, new_app_id) => {
                self.gui.update_item_app_id(id, new_app_id);
                self.fit_if_visible()?;
            }
            WaylandClientEvent::TopLevelRemoved(id) => {
                self.gui.remove_item(id);
                self.fit_if_visible()?;
            }
            WaylandClientEvent::ScreencopyDone(id, buffer, format) => {
                self.take_picture(Picture::Captured(id, buffer, format))?;
            }
            WaylandClientEvent::CaptureFailed(id) => self.preview_done(id)?,
        }
        Ok(())
    }

    /// Works on a preview's next stage, or puts it off while cards move: converting a capture takes the time
    /// of a frame, and a picture changing under way shows as flicker.
    fn take_picture(&mut self, picture: Picture) -> anyhow::Result<()> {
        let moving = self.visible && (self.gui.is_held() || self.gui.is_animating());
        let Some(picture) = self.put_off.offer(picture, moving) else {
            return Ok(());
        };
        match picture {
            Picture::Captured(id, buffer, format) => self.handle_capture(id, &buffer, format),
            Picture::Resized(id, preview_image) => self.handle_preview(id, preview_image),
        }
    }

    fn handle_capture(&mut self, id: u32, buffer: &Buffer, format: Format) -> anyhow::Result<()> {
        let _span = tracing::trace_span!("Resize", id = id).entered();
        tracing::trace!("start");
        let pixels = self
            .wayland_client
            .get_buffer_mut(buffer, |slice| capture_to_rgb(format, slice));
        let Some(pixels) = pixels else {
            tracing::warn!("Skipping capture {id}: unsupported pixel format {format:?}");
            return self.preview_done(id);
        };
        let (width, height) = (pixels.len() as u32 / buffer.height() as u32 / 3, buffer.height() as u32);
        self.preview_resizer
            .resize_rgb_pixels(id, (pixels, width), self.gui.calculate_preview_size((width, height)));
        Ok(())
    }

    fn handle_preview(&mut self, id: u32, preview_image: Image<'static>) -> anyhow::Result<()> {
        let size = [preview_image.width() as usize, preview_image.height() as usize];
        match preview_action(self.visible, self.gui.item_preview_size(id), size) {
            PreviewAction::Apply => {
                self.pending_previews.remove(&id);
                self.gui
                    .update_item_preview(id, preview_image.buffer(), preview_image.width());
                if self.visible {
                    self.request_repaint()?;
                }
            }
            PreviewAction::Hold => {
                self.pending_previews
                    .insert(id, (preview_image.buffer().to_vec(), preview_image.width()));
            }
        }
        self.preview_done(id)
    }

    fn handle_ipc(&mut self, command: IpcCommand) -> anyhow::Result<()> {
        match command {
            IpcCommand::Ping => (),
            IpcCommand::Show {
                direction,
                mut modifiers,
                style,
            } => {
                mem::swap(&mut self.required_modifiers, &mut modifiers);
                if self.visible {
                    if let Some(direction) = direction {
                        match direction {
                            Direction::Previous => self.gui.select_previous_item(),
                            Direction::Next => self.gui.select_next_item(),
                        }
                        self.request_repaint()?;
                    }
                    self.reveal()?;
                } else {
                    self.gui.set_style_override(style);
                    let delay = self.config_handle.get_config().window.show_delay;
                    let deadline = reveal_at(
                        Instant::now(),
                        !self.required_modifiers.is_empty() || hold_for_test(),
                        delay,
                    );
                    self.reveal_deadline = deadline;
                    self.update_visibility(true)?;
                }
            }
            IpcCommand::Hide => self.update_visibility(false)?,
        }
        Ok(())
    }

    /// Captures the active window and any without a preview, while hidden.
    fn capture_previews(&mut self) {
        if self.visible {
            return;
        }

        let qh = self.wayland_client_q.handle();
        if let Some(active_window_id) = self.get_active_window_id() {
            self.wayland_client.capture_toplevel(active_window_id, &qh);
        }
        for id in self.wayland_client.toplevel_ids() {
            if self.gui.item_preview_size(id).is_none() {
                self.wayland_client.capture_toplevel(id, &qh);
            }
        }
    }

    /// Whether the switcher is open with nothing moving and nothing waiting to be painted.
    fn at_rest(&self) -> bool {
        self.visible && self.repaint.is_idle() && !self.gui.is_held() && !self.gui.is_animating()
    }

    fn preview_done(&mut self, id: u32) -> anyhow::Result<()> {
        self.preview_queue.finished(id);
        self.refresh_next_preview()
    }

    /// While the switcher is hidden or at rest: goes on with a preview that was put off, or else captures the
    /// next window whose preview is due.
    fn refresh_next_preview(&mut self) -> anyhow::Result<()> {
        if self.visible && !self.at_rest() {
            return Ok(());
        }
        if let Some(picture) = self.put_off.take() {
            return self.take_picture(picture);
        }
        if let Some(id) = self.preview_queue.next(Instant::now()) {
            self.wayland_client
                .capture_toplevel(id, &self.wayland_client_q.handle());
        }
        Ok(())
    }

    fn handle_gui_event(&mut self, event: GuiEvent) -> anyhow::Result<()> {
        match event {
            GuiEvent::Activate(activation) => {
                if self.visible {
                    self.activate(activation)?;
                }
            }
            GuiEvent::CloseClicked(window_id) => {
                self.wayland_client.close_window(window_id);
            }
            GuiEvent::StyleChosen(style) => {
                self.config_handle.set_style(style);
                self.gui.set_style_override(Some(style));
                if self.visible {
                    self.fit_surface(true)?;
                }
            }
            GuiEvent::SettingsClicked => {
                let qh = self.wayland_client_q.handle();
                if self.visible && self.wayland_client.request_activation_token(&qh, SETTINGS_APP_ID) {
                    self.settings_request.start(Instant::now());
                } else {
                    self.open_settings(None)?;
                }
            }
            GuiEvent::Dismissed => {
                if self.visible {
                    self.update_visibility(false)?;
                }
            }
        }
        Ok(())
    }

    /// Makes a held switcher visible: starts its fade and turns on blur.
    fn reveal(&mut self) -> anyhow::Result<()> {
        self.reveal_deadline = None;
        if !self.visible || !self.gui.is_held() {
            return Ok(());
        }
        tracing::trace!("revealed");
        self.visible_since = Some(Instant::now());
        self.gui.reveal();
        self.wayland_client.set_blur(
            &self.wayland_client_q.handle(),
            self.width,
            self.height,
            self.blur_radius(),
        )?;
        // Painted right away: a busy compositor can be late with its next frame callback.
        if self.configured { self.paint() } else { Ok(()) }
    }

    /// The blur region's corner radius, or `None` while blur is off or the
    /// switcher is held (a blur region would show through a transparent frame).
    fn blur_radius(&self) -> Option<f32> {
        (self.gui.blur() && !self.gui.is_held()).then(|| self.gui.corner_radius())
    }

    fn get_active_window_id(&self) -> Option<u32> {
        self.gui.get_first_item_id()
    }

    fn request_repaint(&mut self) -> anyhow::Result<()> {
        if self.repaint.want() {
            self.ask_for_frame();
        }
        Ok(())
    }

    fn ask_for_frame(&mut self) {
        trace!("repaint requested");
        self.wayland_client.request_paint(&self.wayland_client_q.handle());
    }

    fn fit_if_visible(&mut self) -> anyhow::Result<()> {
        if self.visible { self.fit_surface(false) } else { Ok(()) }
    }

    /// Resizes the open switcher when its layout asks for a different size:
    /// a search filters entries, windows open or close, or the style changes
    /// (`restyled`), which centers it again.
    ///
    /// The switcher opens centered. The first time a search makes it shorter
    /// than its full height, its top edge is pinned where the full-height
    /// window's top is on the output it is on, so the search field stays put
    /// for the rest of the time it is open.
    fn fit_surface(&mut self, restyled: bool) -> anyhow::Result<()> {
        if !self.wayland_client.has_surfaces() {
            return Ok(());
        }
        let (width, height, full_height) = self.gui.get_window_dimensions();
        if (width, height) == self.requested && !restyled {
            return Ok(());
        }
        let wayland_client = &self.wayland_client;
        self.top = pinned_top(self.top, restyled, height, full_height, || {
            wayland_client
                .get_monitor_size()
                .map(|(_, monitor_height)| monitor_height)
        });
        self.requested = (width, height);
        (self.width, self.height) = (width, height);
        self.wayland_client.resize_surface(
            &self.wayland_client_q.handle(),
            width,
            height,
            self.top,
            self.blur_radius(),
        )?;
        self.request_repaint()
    }

    /// Hides the switcher and opens the settings window.
    fn open_settings(&mut self, activation_token: Option<&str>) -> anyhow::Result<()> {
        if self.visible {
            self.update_visibility(false)?;
        }
        if let Err(err) = crate::launch::spawn_settings(activation_token) {
            tracing::warn!("Could not open settings: {err:#}");
        }
        Ok(())
    }

    /// Hides the switcher, then switches to the chosen window or starts the
    /// chosen app.
    fn activate(&mut self, activation: Activation) -> anyhow::Result<()> {
        self.update_visibility(false)?;
        match activation {
            Activation::Window(window_id) => self.wayland_client.activate_window(window_id),
            Activation::Launch(app_id) => {
                if let Err(err) = crate::launch::launch_app(&app_id) {
                    crate::launch::report_failure(&app_id, &err);
                }
            }
        }
        Ok(())
    }

    fn update_visibility(&mut self, visible: bool) -> anyhow::Result<()> {
        self.visible = visible;
        if !visible {
            self.reveal_deadline = None;
        }

        if visible {
            // already visible
            if self.wayland_client.has_surfaces() {
                return Ok(());
            }
            tracing::trace!("showing the switcher");
            self.favored = Favored::current_thread();
            self.first_frame_since = Some(Instant::now());
            self.gui.reset_selected_item();
            self.gui.refresh_icons();
            if self.reveal_deadline.is_some() {
                self.gui.hold();
            }

            if self.config_handle.requires_monitor_width()
                && let Some(monitor_width) = self.wayland_client.get_monitor_width()
            {
                tracing::trace!("Monitor width: {}", monitor_width);
                self.gui.set_monitor_width(monitor_width);
            }
            let (width, height, _) = self.gui.get_window_dimensions();
            (self.width, self.height) = (width, height);
            self.requested = (width, height);
            self.top = None;

            self.configured = false;
            self.repaint = Repaint::default();
            self.wayland_client.create_surfaces(
                &self.wayland_client_q.handle(),
                self.width,
                self.height,
                None,
                self.blur_radius(),
            )?;

            // The stored previews show first; fresh ones follow once the switcher is at rest.
            self.preview_queue.fill(self.gui.windows_by_distance());
            tracing::trace!("surfaces requested");
        } else {
            self.favored = None;
            self.preview_queue.closed(self.get_active_window_id());
            self.previews_after_hide = true;
            self.configured = false;
            self.renderer.destroy_surface(&mut self.wayland_client)?;
            self.wayland_client.destroy_surfaces();
            self.repaint = Repaint::default();
            self.first_frame_since = None;
            self.visible_since = None;

            for (id, (pixels, width)) in self.pending_previews.drain() {
                self.gui.update_item_preview(id, &pixels, width);
            }
            crate::memory::trim_heap();
        }

        Ok(())
    }

    fn paint(&mut self) -> anyhow::Result<()> {
        // While something moves, one commit carries both the picture and the request for the next frame.
        if self.repaint.starts(self.visible && self.gui.is_animating()) {
            self.wayland_client
                .request_paint_with_next_commit(&self.wayland_client_q.handle());
        }

        let painted = self.renderer.render(&mut self.wayland_client, &mut self.gui)?;
        if !self.visible {
            return Ok(());
        }
        let moving = self.gui.is_animating();
        if self.repaint.ended(painted, moving, Instant::now()) {
            self.ask_for_frame();
        }
        if painted != Painted::Committed {
            return Ok(());
        }
        tracing::trace!("painted, selection at {:.4}", self.gui.selection_position());
        if let Some(since) = self.first_frame_since.take() {
            tracing::info!("first frame {:.1} ms", since.elapsed().as_secs_f64() * 1000.0);
        }

        if self.gui.open_progress() > 0.0
            && let Some(since) = self.visible_since.take()
        {
            tracing::info!(
                "visible {:.1} ms after the show delay",
                since.elapsed().as_secs_f64() * 1000.0
            );
        }

        self.refresh_next_preview()?;

        // Update cursor icon
        use smithay_client_toolkit::seat::pointer::CursorIcon;
        match self.gui.get_cursor_icon() {
            egui::CursorIcon::Default => self.wayland_client.request_cursor(CursorIcon::Default),
            egui::CursorIcon::PointingHand => self.wayland_client.request_cursor(CursorIcon::Pointer),
            _ => (),
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(ctrl: bool, alt: bool, shift: bool, logo: bool) -> Modifiers {
        Modifiers {
            ctrl,
            alt,
            shift,
            logo,
            ..Modifiers::default()
        }
    }

    #[test]
    fn releasing_a_required_modifier_is_detected_for_each_modifier() {
        let cases = [
            (
                Modifier::Ctrl,
                held(false, true, true, true),
                held(true, false, false, false),
            ),
            (
                Modifier::Alt,
                held(true, false, true, true),
                held(false, true, false, false),
            ),
            (
                Modifier::Shift,
                held(true, true, false, true),
                held(false, false, true, false),
            ),
            (
                Modifier::Super,
                held(true, true, true, false),
                held(false, false, false, true),
            ),
        ];
        for (modifier, others_only, only_it) in cases {
            assert!(
                required_modifier_released(&[modifier], &others_only),
                "{modifier:?} released"
            );
            assert!(!required_modifier_released(&[modifier], &only_it), "{modifier:?} held");
        }
    }

    #[test]
    fn the_switcher_closes_when_any_one_of_several_required_modifiers_is_released() {
        let both = [Modifier::Ctrl, Modifier::Alt];
        assert!(!required_modifier_released(&both, &held(true, true, false, false)));
        assert!(required_modifier_released(&both, &held(true, false, false, false)));
        assert!(required_modifier_released(&both, &held(false, true, false, false)));
    }

    fn sel() -> Option<Activation> {
        Some(Activation::Window(4))
    }

    #[test]
    fn releasing_a_modifier_on_an_open_switcher_activates_the_selection() {
        assert_eq!(
            on_modifiers_changed(true, true, sel()),
            ModifierRelease::Activate(Activation::Window(4))
        );
    }

    #[test]
    fn releasing_a_modifier_with_nothing_selected_just_hides() {
        assert_eq!(on_modifiers_changed(true, true, None), ModifierRelease::Hide);
    }

    #[test]
    fn modifier_changes_are_ignored_while_hidden_or_still_held() {
        assert_eq!(on_modifiers_changed(false, true, sel()), ModifierRelease::Ignore);
        assert_eq!(on_modifiers_changed(true, false, sel()), ModifierRelease::Ignore);
        assert_eq!(on_modifiers_changed(true, false, None), ModifierRelease::Ignore);
    }

    #[test]
    fn a_search_shrinking_the_switcher_pins_the_top_of_the_full_height_window() {
        assert_eq!(pinned_top(None, false, 200, 600, || Some(1000)), Some(200));
    }

    #[test]
    fn a_full_height_switcher_stays_centered() {
        assert_eq!(
            pinned_top(None, false, 600, 600, || panic!("no monitor read needed")),
            None
        );
    }

    #[test]
    fn an_existing_pin_is_kept_without_asking_the_monitor() {
        assert_eq!(
            pinned_top(Some(150), false, 100, 600, || panic!("no monitor read needed")),
            Some(150)
        );
    }

    #[test]
    fn restyling_drops_the_pin_and_pins_again_from_the_monitor() {
        assert_eq!(pinned_top(Some(150), true, 600, 600, || panic!("unused")), None);
        assert_eq!(pinned_top(Some(150), true, 300, 600, || Some(800)), Some(100));
    }

    #[test]
    fn a_window_taller_than_the_monitor_pins_to_the_top_edge() {
        assert_eq!(pinned_top(None, false, 300, 900, || Some(800)), Some(0));
    }

    #[test]
    fn no_known_monitor_leaves_the_top_unpinned() {
        assert_eq!(pinned_top(None, false, 300, 600, || None), None);
    }

    #[test]
    fn a_preview_applies_at_once_while_hidden() {
        assert_eq!(preview_action(false, Some([10, 10]), [20, 10]), PreviewAction::Apply);
    }

    #[test]
    fn a_preview_of_the_same_size_applies_while_open() {
        assert_eq!(preview_action(true, Some([10, 10]), [10, 10]), PreviewAction::Apply);
    }

    #[test]
    fn a_preview_that_changes_either_dimension_waits_while_open() {
        assert_eq!(preview_action(true, Some([10, 10]), [20, 10]), PreviewAction::Hold);
        assert_eq!(preview_action(true, Some([10, 10]), [10, 20]), PreviewAction::Hold);
        assert_eq!(preview_action(true, None, [20, 10]), PreviewAction::Hold);
    }

    #[test]
    fn nothing_is_released_when_no_modifier_is_required() {
        assert!(!required_modifier_released(&[], &held(false, false, false, false)));
    }

    #[test]
    fn the_switcher_waits_for_the_show_delay_only_while_modifiers_are_held() {
        let now = Instant::now();
        assert_eq!(reveal_at(now, true, 150), Some(now + Duration::from_millis(150)));
        assert_eq!(reveal_at(now, false, 150), None, "--stay-open shows at once");
        assert_eq!(reveal_at(now, true, 0), None, "a zero delay shows at once");
    }

    #[test]
    fn a_token_is_used_only_while_a_settings_request_waits_for_it() {
        let mut request = SettingsRequest::default();
        assert_eq!(request.token("late".into()), None);

        request.start(Instant::now());
        assert_eq!(request.token("tok".into()), Some("tok".into()));
        assert_eq!(request.token("again".into()), None, "one token per request");
    }

    #[test]
    fn a_request_expires_once_after_the_wait_and_not_before() {
        let mut request = SettingsRequest::default();
        let start = Instant::now();
        assert!(!request.expired(start + TOKEN_WAIT * 2), "nothing is waiting");

        request.start(start);
        assert!(!request.expired(start + TOKEN_WAIT / 2));
        assert!(request.expired(start + TOKEN_WAIT));
        assert!(!request.expired(start + TOKEN_WAIT * 2), "expires once");
        assert_eq!(request.token("late".into()), None, "a late token is dropped");
    }
}
