use anyhow::Context;
use cosmic_protocols::{
    toplevel_info::v1::client::{
        zcosmic_toplevel_handle_v1::{self, ZcosmicToplevelHandleV1},
        zcosmic_toplevel_info_v1::{self, ZcosmicToplevelInfoV1},
    },
    toplevel_management::v1::client::zcosmic_toplevel_manager_v1::ZcosmicToplevelManagerV1,
};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::client::{
        self, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
        globals::registry_queue_init,
        protocol::{
            wl_keyboard::WlKeyboard,
            wl_output::{Transform, WlOutput},
            wl_pointer::WlPointer,
            wl_seat::WlSeat,
            wl_shm::Format,
            wl_surface::WlSurface,
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use std::{collections::HashMap, ffi::c_void, ptr::NonNull};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tracing::debug;
use wayland_protocols::ext::{
    background_effect::v1::client::{
        ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
        ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
    },
    foreign_toplevel_list::v1::client::{
        ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
        ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
    },
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
        ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
        ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
    },
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::XdgActivationV1,
};

use crate::wayland_client_event::WaylandClientEvent;

/// One in-flight capture of a single toplevel: source, session and (once the
/// compositor has sent its buffer constraints) the frame being copied into.
#[derive(Debug)]
struct CaptureState {
    source: ExtImageCaptureSourceV1,
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    width: i32,
    height: i32,
    format: Option<Format>,
    buffer: Option<Buffer>,
}

impl CaptureState {
    fn destroy(self) {
        if let Some(frame) = self.frame {
            frame.destroy();
        }
        self.session.destroy();
        self.source.destroy();
    }
}

/// Lower is better. Every format here is 4 bytes per pixel.
fn shm_format_rank(format: Format) -> Option<u8> {
    match format {
        Format::Argb8888 => Some(0),
        Format::Xrgb8888 => Some(1),
        Format::Abgr8888 => Some(2),
        Format::Xbgr8888 => Some(3),
        _ => None,
    }
}

/// Converts a captured buffer to packed RGB, 3 bytes per pixel. `None` for a format
/// `shm_format_rank` never picks.
pub fn capture_to_rgb(format: Format, bytes: &[u8]) -> Option<Vec<u8>> {
    shm_format_rank(format)?;
    let rgb = match format {
        // Little-endian words: the bytes in memory run blue, green, red, then alpha or padding.
        Format::Argb8888 | Format::Xrgb8888 => bytes.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect(),
        Format::Abgr8888 | Format::Xbgr8888 => bytes.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
        _ => return None,
    };
    Some(rgb)
}

#[derive(Debug)]
struct Toplevel {
    ext: ExtForeignToplevelHandleV1,
    cosmic: ZcosmicToplevelHandleV1,
}

#[derive(Debug)]
pub struct Surfaces {
    pub layer_surface: LayerSurface,
    pub wl_surface: WlSurface,
    blur: Option<ExtBackgroundEffectSurfaceV1>,
    viewport: Option<WpViewport>,
    fractional_scale: Option<WpFractionalScaleV1>,
}

impl Drop for Surfaces {
    fn drop(&mut self) {
        if let Some(viewport) = self.viewport.take() {
            viewport.destroy();
        }
        if let Some(fractional_scale) = self.fractional_scale.take() {
            fractional_scale.destroy();
        }
        if let Some(blur) = self.blur.take() {
            blur.destroy();
        }
    }
}

#[derive(Debug)]
pub struct WaylandClient {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor_state: CompositorState,
    layer_shell: LayerShell,
    seat_state: SeatState,
    shm: Shm,
    connection: Connection,
    surfaces: Option<Surfaces>,
    wl_tx: UnboundedSender<WaylandClientEvent>,
    modifiers: Modifiers,
    pool: SlotPool,

    toplevels: HashMap<u32, Toplevel>,
    active_toplevel: Option<u32>,
    toplevel_info: ZcosmicToplevelInfoV1,
    toplevel_manager: ZcosmicToplevelManagerV1,
    capture_source_manager: ExtForeignToplevelImageCaptureSourceManagerV1,
    copy_capture_manager: ExtImageCopyCaptureManagerV1,
    captures: HashMap<u32, CaptureState>,
    background_effect_manager: Option<ExtBackgroundEffectManagerV1>,
    /// Fractional scaling needs both globals; without either the surface stays at scale 1.
    fractional_scale_manager: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    /// Hands out tokens that let a program started from the switcher take focus.
    activation_manager: Option<XdgActivationV1>,
    /// Serial of the latest keyboard or pointer input the switcher received,
    /// which the compositor checks when it is given a token request.
    input_serial: Option<u32>,

    themed_pointer: Option<ThemedPointer>,
    current_cursor: Option<CursorIcon>,
    requested_cursor: CursorIcon,
    current_output: Option<WlOutput>,
}

pub struct RawHandles {
    pub raw_display_handle: RawDisplayHandle,
    pub raw_window_handle: RawWindowHandle,
}

unsafe impl Send for RawHandles {}

impl WaylandClient {
    pub fn init() -> anyhow::Result<(Self, EventQueue<Self>, UnboundedReceiver<WaylandClientEvent>)> {
        let connection = Connection::connect_to_env()?;
        let (globals, event_queue): (_, EventQueue<Self>) = registry_queue_init(&connection)?;
        let qh = event_queue.handle();
        let compositor_state = CompositorState::bind(&globals, &qh)?;
        let layer_shell = LayerShell::bind(&globals, &qh)?;

        let (wl_tx, wl_rx) = mpsc::unbounded_channel();

        let seat_state = SeatState::new(&globals, &qh);

        // zcosmic_toplevel_info v2+ hands out a cosmic handle per ext handle;
        // it must be bound before the ext list starts announcing toplevels.
        let toplevel_info = globals
            .bind::<ZcosmicToplevelInfoV1, _, _>(&qh, 2..=3, ())
            .context("compositor lacks zcosmic_toplevel_info_v1 >= 2 (is this COSMIC?)")?;
        let toplevel_manager = globals
            .bind::<ZcosmicToplevelManagerV1, _, _>(&qh, 1..=4, ())
            .context("compositor lacks zcosmic_toplevel_manager_v1")?;
        let _toplevel_list = globals
            .bind::<ExtForeignToplevelListV1, _, _>(&qh, 1..=1, ())
            .context("compositor lacks ext_foreign_toplevel_list_v1")?;
        let capture_source_manager = globals
            .bind::<ExtForeignToplevelImageCaptureSourceManagerV1, _, _>(&qh, 1..=1, ())
            .context("compositor lacks ext_foreign_toplevel_image_capture_source_manager_v1")?;
        let background_effect_manager = globals.bind::<ExtBackgroundEffectManagerV1, _, _>(&qh, 1..=1, ()).ok();
        let fractional_scale_manager = globals.bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ()).ok();
        let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).ok();
        let activation_manager = globals.bind::<XdgActivationV1, _, _>(&qh, 1..=1, ()).ok();
        let copy_capture_manager = globals
            .bind::<ExtImageCopyCaptureManagerV1, _, _>(&qh, 1..=1, ())
            .context("compositor lacks ext_image_copy_capture_manager_v1")?;

        // Bind shared memory
        let shm = Shm::bind(&globals, &qh)?;

        // A starting size: the pool grows when a larger buffer is allocated.
        let pool = SlotPool::new(1920 * 1920 * 4, &shm)?;
        let output_state = OutputState::new(&globals, &qh);
        let current_output = output_state.outputs().next().clone();

        let wayland_app = Self {
            registry_state: RegistryState::new(&globals),
            output_state,
            connection,
            compositor_state,
            layer_shell,
            seat_state,
            shm,
            surfaces: None,
            wl_tx,
            modifiers: Default::default(),
            pool,
            toplevels: HashMap::new(),
            active_toplevel: None,
            toplevel_info,
            toplevel_manager,
            capture_source_manager,
            copy_capture_manager,
            captures: HashMap::new(),
            background_effect_manager,
            fractional_scale_manager,
            viewporter,
            activation_manager,
            input_serial: None,

            themed_pointer: None,
            current_cursor: None,
            requested_cursor: CursorIcon::Default,
            current_output,
        };

        Ok((wayland_app, event_queue, wl_rx))
    }

    pub fn get_modifiers(&self) -> &Modifiers {
        &self.modifiers
    }

    fn set_cursor(&mut self) {
        if let Some(ref mut pointer) = self.themed_pointer
            && pointer.set_cursor(&self.connection, self.requested_cursor).is_ok()
        {
            self.current_cursor = self.requested_cursor.into();
        }
    }

    pub fn request_cursor(&mut self, icon: CursorIcon) {
        self.requested_cursor = icon;
        if let Some(current_icon) = self.current_cursor
            && current_icon != icon
        {
            self.set_cursor();
        }
    }

    pub fn create_surfaces(
        &mut self,
        queue_handle: &QueueHandle<Self>,
        width: u32,
        height: u32,
        top: Option<u32>,
        blur_corner_radius: Option<f32>,
    ) -> anyhow::Result<()> {
        let wl_surface = self.compositor_state.create_surface(queue_handle);

        let layer_surface = self.layer_shell.create_layer_surface(
            queue_handle,
            wl_surface.clone(),
            Layer::Overlay,
            Some(env!("CARGO_CRATE_NAME")),
            None,
        );

        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer_surface.set_exclusive_zone(-1); // Don't reserve space
        layer_surface.set_size(width, height);
        Self::place(&layer_surface, top);
        layer_surface.commit();

        let blur = self.make_blur(queue_handle, &wl_surface, width, height, blur_corner_radius)?;

        // The buffer is rendered at the preferred fractional scale; the viewport
        // maps it onto the logical surface size.
        let (viewport, fractional_scale) = match (&self.viewporter, &self.fractional_scale_manager) {
            (Some(viewporter), Some(manager)) => {
                let viewport = viewporter.get_viewport(&wl_surface, queue_handle, ());
                viewport.set_destination(width as i32, height as i32);
                let fractional = manager.get_fractional_scale(&wl_surface, queue_handle, ());
                (Some(viewport), Some(fractional))
            }
            _ => (None, None),
        };

        layer_surface.commit();

        let surfaces = Surfaces {
            wl_surface,
            layer_surface,
            blur,
            viewport,
            fractional_scale,
        };

        self.surfaces = Some(surfaces);

        Ok(())
    }

    fn make_blur(
        &self,
        queue_handle: &QueueHandle<Self>,
        wl_surface: &WlSurface,
        width: u32,
        height: u32,
        corner_radius: Option<f32>,
    ) -> anyhow::Result<Option<ExtBackgroundEffectSurfaceV1>> {
        let (Some(manager), Some(radius)) = (&self.background_effect_manager, corner_radius) else {
            return Ok(None);
        };
        let effect = manager.get_background_effect(wl_surface, queue_handle, ());
        let region = Region::new(&self.compositor_state)?;
        add_rounded_rect(&region, width as i32, height as i32, radius);
        effect.set_blur_region(Some(region.wl_region()));
        Ok(Some(effect))
    }

    /// Centers the surface horizontally. Vertically it sits `top` pixels below
    /// the output's top edge, or centered when `top` is `None`. Anchoring all
    /// four edges would make COSMIC stretch it over the whole output.
    fn place(layer_surface: &LayerSurface, top: Option<u32>) {
        match top {
            Some(top) => {
                layer_surface.set_anchor(Anchor::TOP);
                layer_surface.set_margin(top as i32, 0, 0, 0);
            }
            None => {
                layer_surface.set_anchor(Anchor::empty());
                layer_surface.set_margin(0, 0, 0, 0);
            }
        }
    }

    /// Replaces the open surface's blur region; `None` leaves it unblurred.
    pub fn set_blur(
        &mut self,
        queue_handle: &QueueHandle<Self>,
        width: u32,
        height: u32,
        blur_corner_radius: Option<f32>,
    ) -> anyhow::Result<()> {
        let Some(surfaces) = self.surfaces.as_mut() else {
            return Ok(());
        };
        if let Some(old) = surfaces.blur.take() {
            old.destroy();
        }
        let wl_surface = surfaces.wl_surface.clone();
        let blur = self.make_blur(queue_handle, &wl_surface, width, height, blur_corner_radius)?;
        if let Some(surfaces) = self.surfaces.as_mut() {
            surfaces.blur = blur;
        }
        Ok(())
    }

    /// Changes the open switcher's size, position and blur region; the
    /// compositor answers with a configure that re-creates the render surface.
    pub fn resize_surface(
        &mut self,
        queue_handle: &QueueHandle<Self>,
        width: u32,
        height: u32,
        top: Option<u32>,
        blur_corner_radius: Option<f32>,
    ) -> anyhow::Result<()> {
        if self.surfaces.is_none() {
            return Ok(());
        }
        self.set_blur(queue_handle, width, height, blur_corner_radius)?;
        let surfaces = self.surfaces.as_mut().unwrap();
        surfaces.layer_surface.set_size(width, height);
        // The configure that answers this sets the logical size, once a
        // buffer of the new size can be drawn.
        Self::place(&surfaces.layer_surface, top);
        self.surfaces.as_ref().unwrap().layer_surface.commit();
        Ok(())
    }

    /// Logical size the compositor sees; the buffer may be larger by the scale.
    pub fn set_logical_size(&mut self, width: u32, height: u32) {
        if let Some(Surfaces {
            viewport: Some(viewport),
            ..
        }) = &self.surfaces
        {
            viewport.set_destination(width as i32, height as i32);
        }
    }

    pub fn create_buffer(&mut self, width: i32, height: i32) -> anyhow::Result<Buffer> {
        let (buffer, _) = self.pool.create_buffer(width, height, width * 4, Format::Argb8888)?;
        Ok(buffer)
    }

    pub fn get_buffer_mut<T>(&mut self, buffer: &Buffer, handle_buffer: impl FnOnce(&mut [u8]) -> T) -> T {
        let canvas = buffer.canvas(&mut self.pool).unwrap();

        handle_buffer(canvas)
    }

    pub fn update_surface_buffer(&mut self, buffer: &Buffer) {
        let Some(Surfaces { wl_surface, .. }) = &mut self.surfaces else {
            tracing::warn!("No active surface");
            return;
        };

        wl_surface.attach(Some(buffer.wl_buffer()), 0, 0);
        wl_surface.damage_buffer(0, 0, buffer.stride() / 4, buffer.height());
        wl_surface.commit();
    }

    pub fn has_surfaces(&self) -> bool {
        self.surfaces.is_some()
    }

    pub fn destroy_surfaces(&mut self) {
        self.current_cursor = None;
        self.surfaces.take();
    }

    pub fn request_paint(&mut self, qh: &QueueHandle<Self>) {
        if let Some(surfaces) = &self.surfaces {
            surfaces.wl_surface.frame(qh, surfaces.wl_surface.clone());
            surfaces.wl_surface.commit();
        }
    }

    pub fn get_raw_handles(&self) -> anyhow::Result<RawHandles> {
        let surfaces = self.surfaces.as_ref().context("surfaces is None")?;
        let display_ptr = self.connection.backend().display_ptr() as *mut c_void;
        let surface_ptr = surfaces.wl_surface.id().as_ptr() as *mut c_void;

        let raw_display_handle = {
            let display = NonNull::new(display_ptr).context("display_ptr is null")?;
            let handle = WaylandDisplayHandle::new(display);
            RawDisplayHandle::Wayland(handle)
        };

        let raw_window_handle = {
            let surface = NonNull::new(surface_ptr).context("surface_ptr is null")?;
            let handle = WaylandWindowHandle::new(surface);
            RawWindowHandle::Wayland(handle)
        };

        Ok(RawHandles {
            raw_display_handle,
            raw_window_handle,
        })
    }

    /// Asks the compositor for a focus token on behalf of the open switcher.
    /// It arrives as `WaylandClientEvent::ActivationToken`. Returns false when
    /// no request could be made (no protocol support, or no surface), so the
    /// caller should go on without one.
    pub fn request_activation_token(&self, queue_handle: &QueueHandle<Self>, app_id: &str) -> bool {
        let (Some(manager), Some(surfaces)) = (&self.activation_manager, &self.surfaces) else {
            return false;
        };
        let request = manager.get_activation_token(queue_handle, ());
        request.set_app_id(app_id.to_owned());
        request.set_surface(&surfaces.wl_surface);
        if let (Some(seat), Some(serial)) = (self.seat_state.seats().next(), self.input_serial) {
            request.set_serial(serial, &seat);
        }
        request.commit();
        true
    }

    pub fn activate_window(&mut self, id: u32) {
        let Some(toplevel) = self.toplevels.get(&id) else {
            return;
        };

        tracing::debug!("activating window {}", id);

        if let Some(seat) = &self.seat_state.seats().next() {
            self.toplevel_manager.activate(&toplevel.cosmic, seat);
        };
    }

    pub fn close_window(&mut self, id: u32) {
        if let Some(toplevel) = self.toplevels.get(&id) {
            self.toplevel_manager.close(&toplevel.cosmic);
        }
    }

    pub fn toplevel_ids(&self) -> Vec<u32> {
        self.toplevels.keys().copied().collect()
    }

    /// Starts a one-shot capture of a toplevel's own contents. Works for windows
    /// that are covered, minimized or on another workspace. A capture already in
    /// flight for the same window is left to finish.
    pub fn capture_toplevel(&mut self, id: u32, queue_handle: &QueueHandle<Self>) {
        if self.captures.contains_key(&id) {
            return;
        }
        let Some(toplevel) = self.toplevels.get(&id) else {
            return;
        };

        let source = self
            .capture_source_manager
            .create_source(&toplevel.ext, queue_handle, ());
        let session = self.copy_capture_manager.create_session(
            &source,
            ext_image_copy_capture_manager_v1::Options::empty(),
            queue_handle,
            id,
        );

        self.captures.insert(
            id,
            CaptureState {
                source,
                session,
                frame: None,
                width: 0,
                height: 0,
                format: None,
                buffer: None,
            },
        );
    }

    fn end_capture(&mut self, id: u32) {
        if let Some(capture) = self.captures.remove(&id) {
            capture.destroy();
        }
    }

    pub fn get_monitor_width(&self) -> Option<u32> {
        self.get_monitor_size().map(|(width, _)| width)
    }

    /// The current output's logical size.
    pub fn get_monitor_size(&self) -> Option<(u32, u32)> {
        let Some(current_output) = &self.current_output else {
            tracing::warn!("No current output??");
            return None;
        };

        let Some(info) = self.output_state.info(current_output) else {
            tracing::warn!("Could not find output state for current output");
            return None;
        };

        if let Some((output_w, output_h)) = info.logical_size {
            Some((output_w as u32, output_h as u32))
        } else {
            tracing::warn!("Logical size missing for current output");
            None
        }
    }
}

impl CompositorHandler for WaylandClient {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: i32) {}

    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: Transform) {}

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.wl_tx.send(WaylandClientEvent::PaintRequest).unwrap();
    }

    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, output: &WlOutput) {
        self.current_output = output.clone().into();
    }

    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
}

impl OutputHandler for WaylandClient {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl LayerShellHandler for WaylandClient {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.wl_tx.send(WaylandClientEvent::LayerShellClosed).unwrap();
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        layer_surface_configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.wl_tx
            .send(WaylandClientEvent::LayerShellConfigure(layer_surface_configure))
            .unwrap();
    }
}

impl ProvidesRegistryState for WaylandClient {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

impl SeatHandler for WaylandClient {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.seat_state.get_keyboard(qh, &seat, None).is_err() {
            tracing::warn!("Failed to get keyboard capability");
        }

        if capability == Capability::Pointer && self.themed_pointer.is_none() {
            let surface = self.compositor_state.create_surface(qh);
            match self
                .seat_state
                .get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), surface, ThemeSpec::default())
            {
                Ok(pointer) => self.themed_pointer = Some(pointer),
                Err(e) => tracing::warn!("Failed to get themed pointer: {:?}", e),
            }
        }
    }

    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, _: Capability) {}

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl KeyboardHandler for WaylandClient {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        serial: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.input_serial = Some(serial);
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: &WlSurface, _: u32) {}

    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, serial: u32, event: KeyEvent) {
        self.input_serial = Some(serial);
        if let Ok(event) = WaylandClientEvent::from_wl_key_event(event, true, false, self.modifiers) {
            self.wl_tx.send(event).unwrap()
        }
    }

    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, event: KeyEvent) {
        if let Ok(event) = WaylandClientEvent::from_wl_key_event(event, false, false, self.modifiers) {
            self.wl_tx.send(event).unwrap()
        }
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: smithay_client_toolkit::seat::keyboard::RawModifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
        self.wl_tx.send(WaylandClientEvent::ModifierChange).unwrap();
    }

    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, event: KeyEvent) {
        if let Ok(event) = WaylandClientEvent::from_wl_key_event(event, true, true, self.modifiers) {
            self.wl_tx.send(event).unwrap()
        }
    }
}

impl PointerHandler for WaylandClient {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        for event in events {
            if let PointerEventKind::Press { serial, .. } = event.kind {
                self.input_serial = Some(serial);
            }
        }
        // Set cursor on enter events
        for event in events {
            if matches!(event.kind, PointerEventKind::Enter { .. }) {
                self.set_cursor();
                break;
            }
        }

        if let Ok(event) = WaylandClientEvent::from_wl_pointer_events(events, self.modifiers) {
            self.wl_tx.send(event).unwrap()
        }
    }
}

impl ShmHandler for WaylandClient {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_compositor!(WaylandClient);
delegate_output!(WaylandClient);
delegate_layer!(WaylandClient);
delegate_seat!(WaylandClient);
delegate_keyboard!(WaylandClient);
delegate_pointer!(WaylandClient);
delegate_registry!(WaylandClient);
delegate_shm!(WaylandClient);

macro_rules! ignore_events {
    ($($iface:ty),* $(,)?) => {$(
        impl Dispatch<$iface, ()> for WaylandClient {
            fn event(
                _: &mut Self,
                _: &$iface,
                _: <$iface as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}

ignore_events!(
    WpFractionalScaleManagerV1,
    WpViewporter,
    WpViewport,
    XdgActivationV1,
    ExtBackgroundEffectManagerV1,
    ExtBackgroundEffectSurfaceV1,
    ZcosmicToplevelManagerV1,
    ExtForeignToplevelImageCaptureSourceManagerV1,
    ExtImageCaptureSourceV1,
    ExtImageCopyCaptureManagerV1,
);

impl Dispatch<ZcosmicToplevelInfoV1, ()> for WaylandClient {
    fn event(
        _: &mut Self,
        _: &ZcosmicToplevelInfoV1,
        _: zcosmic_toplevel_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    // The deprecated v1 `toplevel` event is never sent at v2+, but its child
    // object still needs a declared type.
    client::event_created_child!(WaylandClient, ZcosmicToplevelInfoV1, [
        zcosmic_toplevel_info_v1::EVT_TOPLEVEL_OPCODE => (ZcosmicToplevelHandleV1, 0)
    ]);
}

impl Dispatch<ExtForeignToplevelListV1, ()> for WaylandClient {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_list_v1::Event;

        match event {
            Event::Toplevel { toplevel } => {
                let id = toplevel.id().protocol_id();
                let cosmic = state.toplevel_info.get_cosmic_toplevel(&toplevel, qh, id);
                state.toplevels.insert(id, Toplevel { ext: toplevel, cosmic });
                state.wl_tx.send(WaylandClientEvent::TopLevelAdded(id)).unwrap();
            }
            Event::Finished => {
                for (_, toplevel) in state.toplevels.drain() {
                    toplevel.cosmic.destroy();
                    toplevel.ext.destroy();
                }
            }
            _ => (),
        }
    }

    client::event_created_child!(WaylandClient, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ())
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for WaylandClient {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event;

        let id = handle.id().protocol_id();

        let client_event = match event {
            Event::Title { title } => WaylandClientEvent::TopLevelTitleUpdate(id, title),
            Event::AppId { app_id } => WaylandClientEvent::TopLevelAppIdUpdate(id, app_id),
            Event::Closed => {
                state.end_capture(id);
                if state.active_toplevel == Some(id) {
                    state.active_toplevel = None;
                }
                if let Some(toplevel) = state.toplevels.remove(&id) {
                    toplevel.cosmic.destroy();
                    toplevel.ext.destroy();
                }
                WaylandClientEvent::TopLevelRemoved(id)
            }
            _ => return,
        };

        state.wl_tx.send(client_event).unwrap();
    }
}

impl Dispatch<ZcosmicToplevelHandleV1, u32> for WaylandClient {
    fn event(
        state: &mut Self,
        _: &ZcosmicToplevelHandleV1,
        event: zcosmic_toplevel_handle_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let zcosmic_toplevel_handle_v1::Event::State { state: window_state } = event else {
            return;
        };

        if became_active(&window_state, state.active_toplevel, *id) {
            state.active_toplevel = Some(*id);
            state.wl_tx.send(WaylandClientEvent::TopLevelActivated(*id)).unwrap();
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, u32> for WaylandClient {
    fn event(
        state: &mut Self,
        session: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        id: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;

        let id = *id;
        let Some(capture) = state.captures.get_mut(&id) else {
            return;
        };
        if capture.session != *session {
            return;
        }

        match event {
            Event::BufferSize { width, height } => {
                capture.width = width as i32;
                capture.height = height as i32;
            }
            Event::ShmFormat {
                format: WEnum::Value(format),
            } => {
                let Some(rank) = shm_format_rank(format) else {
                    return;
                };
                if capture
                    .format
                    .and_then(shm_format_rank)
                    .is_none_or(|current| rank < current)
                {
                    capture.format = Some(format);
                }
            }
            Event::Done => {
                if capture.frame.is_some() {
                    return;
                }
                let (width, height) = (capture.width, capture.height);
                let Some(format) = capture.format.filter(|_| width > 0 && height > 0) else {
                    debug!("capture {}: no usable shm format or size", id);
                    state.end_capture(id);
                    return;
                };

                let Ok((buffer, _)) = state.pool.create_buffer(width, height, width * 4, format) else {
                    tracing::error!("could not create capture buffer from pool");
                    state.end_capture(id);
                    return;
                };

                let capture = state.captures.get_mut(&id).unwrap();
                let frame = capture.session.create_frame(qh, id);
                frame.attach_buffer(buffer.wl_buffer());
                frame.damage_buffer(0, 0, width, height);
                frame.capture();
                capture.frame = Some(frame);
                capture.buffer = Some(buffer);
            }
            Event::Stopped => state.end_capture(id),
            _ => (),
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, u32> for WaylandClient {
    fn event(
        state: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;

        let id = *id;
        if state
            .captures
            .get(&id)
            .is_none_or(|capture| capture.frame.as_ref() != Some(frame))
        {
            return;
        }

        match event {
            Event::Ready => {
                let mut capture = state.captures.remove(&id).unwrap();
                if let (Some(buffer), Some(format)) = (capture.buffer.take(), capture.format) {
                    state
                        .wl_tx
                        .send(WaylandClientEvent::ScreencopyDone(id, buffer, format))
                        .unwrap();
                }
                capture.destroy();
            }
            Event::Failed { reason } => {
                debug!("capture {} failed: {:?}", id, reason);
                state.end_capture(id);
            }
            _ => (),
        }
    }
}

/// Covers a rounded rectangle with horizontal strips, so the blur doesn't
/// show past the panel's rounded corners.
fn add_rounded_rect(region: &Region, width: i32, height: i32, radius: f32) {
    let r = (radius.round() as i32).clamp(0, width.min(height) / 2);
    region.add(0, r, width, height - 2 * r);
    for row in 0..r {
        let dy = r as f32 - row as f32 - 0.5;
        let inset = r - ((r * r) as f32 - dy * dy).max(0.0).sqrt().round() as i32;
        region.add(inset, row, width - 2 * inset, 1);
        region.add(inset, height - 1 - row, width - 2 * inset, 1);
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for WaylandClient {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let wp_fractional_scale_v1::Event::PreferredScale { scale } = event else {
            return;
        };
        // The protocol sends the scale as a numerator over 120.
        let scale = scale as f32 / 120.0;
        debug!("preferred fractional scale {scale}");
        let _ = state.wl_tx.send(WaylandClientEvent::ScaleChanged(scale));
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for WaylandClient {
    fn event(
        state: &mut Self,
        token: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let xdg_activation_token_v1::Event::Done { token: value } = event else {
            return;
        };
        debug!("activation token granted");
        token.destroy();
        let _ = state.wl_tx.send(WaylandClientEvent::ActivationToken(value));
    }
}

/// Whether a toplevel's state list makes it the newly active window. State is
/// re-sent on every change (maximize, workspace...); only a change of which
/// window is active counts.
fn became_active(window_state: &[u8], active: Option<u32>, id: u32) -> bool {
    let activated = zcosmic_toplevel_handle_v1::State::Activated as u32;
    let is_active = window_state
        .chunks_exact(4)
        .any(|bytes| u32::from_ne_bytes(bytes.try_into().unwrap()) == activated);
    is_active && active != Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_list(states: &[zcosmic_toplevel_handle_v1::State]) -> Vec<u8> {
        states.iter().flat_map(|s| (*s as u32).to_ne_bytes()).collect()
    }

    #[test]
    fn a_window_whose_state_lists_activated_becomes_active() {
        use zcosmic_toplevel_handle_v1::State;
        let list = state_list(&[State::Maximized, State::Activated]);
        assert!(became_active(&list, None, 7));
        assert!(became_active(&list, Some(3), 7));
    }

    #[test]
    fn a_state_list_without_activated_does_not_activate() {
        use zcosmic_toplevel_handle_v1::State;
        assert!(!became_active(&state_list(&[State::Maximized]), None, 7));
        assert!(!became_active(&[], None, 7));
    }

    #[test]
    fn the_window_that_is_already_active_is_not_activated_again() {
        use zcosmic_toplevel_handle_v1::State;
        assert!(!became_active(&state_list(&[State::Activated]), Some(7), 7));
    }

    #[test]
    fn each_pickable_format_converts_to_rgb_channel_order() {
        // One pixel, bytes as they sit in memory.
        assert_eq!(
            capture_to_rgb(Format::Argb8888, &[30, 20, 10, 255]),
            Some(vec![10, 20, 30])
        );
        assert_eq!(
            capture_to_rgb(Format::Xrgb8888, &[30, 20, 10, 0]),
            Some(vec![10, 20, 30])
        );
        assert_eq!(
            capture_to_rgb(Format::Abgr8888, &[10, 20, 30, 255]),
            Some(vec![10, 20, 30])
        );
        assert_eq!(
            capture_to_rgb(Format::Xbgr8888, &[10, 20, 30, 0]),
            Some(vec![10, 20, 30])
        );
    }

    #[test]
    fn several_pixels_convert_in_order() {
        let bytes = [3, 2, 1, 0, 6, 5, 4, 0];
        assert_eq!(capture_to_rgb(Format::Xrgb8888, &bytes), Some(vec![1, 2, 3, 4, 5, 6]));
    }

    #[test]
    fn a_format_the_picker_never_chooses_is_skipped() {
        assert_eq!(capture_to_rgb(Format::Bgr888, &[1, 2, 3]), None);
        assert_eq!(capture_to_rgb(Format::Rgb565, &[1, 2]), None);
    }
}
