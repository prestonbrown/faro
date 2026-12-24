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

mod activation;
mod capture;
mod handlers;
mod surfaces;
mod toplevels;

use capture::CaptureState;
pub use capture::capture_to_rgb;
pub use surfaces::RawHandles;
use surfaces::Surfaces;
use toplevels::Toplevel;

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

    /// Asks for a `PaintRequest` at the next refresh.
    pub fn request_paint(&mut self, qh: &QueueHandle<Self>) {
        self.request_paint_with_next_commit(qh);
        if let Some(surfaces) = &self.surfaces {
            surfaces.wl_surface.commit();
        }
    }

    /// Asks for a `PaintRequest` at the refresh that shows the next committed frame.
    pub fn request_paint_with_next_commit(&mut self, qh: &QueueHandle<Self>) {
        if let Some(surfaces) = &self.surfaces {
            surfaces.wl_surface.frame(qh, surfaces.wl_surface.clone());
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
