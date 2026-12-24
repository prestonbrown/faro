//! The layer surface, its buffers, blur and fractional scale.

use super::*;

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

pub struct RawHandles {
    pub raw_display_handle: RawDisplayHandle,
    pub raw_window_handle: RawWindowHandle,
}

unsafe impl Send for RawHandles {}

impl WaylandClient {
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

    /// Whether the compositor is done reading `buffer`, so that it may be drawn into.
    pub fn is_free(&mut self, buffer: &Buffer) -> bool {
        buffer.canvas(&mut self.pool).is_some()
    }

    pub fn get_buffer_mut<T>(&mut self, buffer: &Buffer, handle_buffer: impl FnOnce(&mut [u8]) -> T) -> T {
        let canvas = buffer.canvas(&mut self.pool).unwrap();

        handle_buffer(canvas)
    }

    /// Puts `buffer` on screen; `false` when that was not possible. It is not free again until the compositor
    /// releases it.
    pub fn update_surface_buffer(&mut self, buffer: &Buffer) -> bool {
        let Some(Surfaces { wl_surface, .. }) = &mut self.surfaces else {
            tracing::warn!("No active surface");
            return false;
        };

        if let Err(err) = buffer.attach_to(wl_surface) {
            tracing::warn!("Drew into a buffer still in use: {err}");
            return false;
        }
        wl_surface.damage_buffer(0, 0, buffer.stride() / 4, buffer.height());
        wl_surface.commit();
        true
    }

    pub fn has_surfaces(&self) -> bool {
        self.surfaces.is_some()
    }

    pub fn destroy_surfaces(&mut self) {
        self.current_cursor = None;
        self.surfaces.take();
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
