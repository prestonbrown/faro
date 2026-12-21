use std::{
    iter,
    sync::{Arc, Mutex},
};

use anyhow::Context;
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use smithay_client_toolkit::shm::slot::Buffer;
use tokio::sync::mpsc::UnboundedSender;
use wgpu::{
    Adapter, BackendOptions, Backends, CurrentSurfaceTexture, Instance, InstanceDescriptor, InstanceFlags,
    MemoryBudgetThresholds, TextureFormat,
};

use crate::{
    gui::Gui,
    sched,
    wayland_client::{RawHandles, WaylandClient},
};

/// Buffer size in pixels for a logical size at a fractional scale.
fn physical_size(width: u32, height: u32, scale: f32) -> (u32, u32) {
    (
        (width as f32 * scale).round().max(1.0) as u32,
        (height as f32 * scale).round().max(1.0) as u32,
    )
}

pub trait Renderer {
    fn init_surface(
        &mut self,
        wayland_client: &mut WaylandClient,
        width: u32,
        height: u32,
        scale: f32,
        request_paint: UnboundedSender<()>,
    ) -> anyhow::Result<()>;
    fn destroy_surface(&mut self, wayland_client: &mut WaylandClient) -> anyhow::Result<()>;
    fn render(&mut self, wayland_client: &mut WaylandClient, gui: &mut Gui) -> anyhow::Result<()>;
}

struct WgpuState {
    instance: Instance,
    adapter: Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

struct WgpuSurface {
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
}

/// One Vulkan/GL surface per Wayland surface: drivers refuse a second one, so a
/// new size or scale reconfigures the surface that exists.
#[derive(Default)]
enum SurfaceSlot {
    #[default]
    Empty,
    /// Creation runs off-thread; the latest requested size is applied when it lands.
    /// `request` tells this creation from one started for an earlier Wayland surface.
    Creating {
        request: u64,
        width: u32,
        height: u32,
    },
    Ready(WgpuSurface),
}

impl SurfaceSlot {
    fn is_creating(&self, wanted: u64) -> bool {
        matches!(self, Self::Creating { request, .. } if *request == wanted)
    }
}

pub struct WgpuRenderer {
    state: Arc<WgpuState>,
    maybe_surface: Arc<Mutex<SurfaceSlot>>,
    /// Held while a creation task uses the raw `wl_surface` pointer.
    creation: Arc<Mutex<()>>,
    /// Number of the latest creation.
    request: u64,
    egui_renderer: Option<egui_wgpu::Renderer>,
    scale: f32,
}

impl WgpuRenderer {
    pub async fn new(backends: impl Into<Backends>) -> anyhow::Result<Self> {
        let instance = wgpu::Instance::new(InstanceDescriptor {
            backends: backends.into(),
            flags: InstanceFlags::default(),
            memory_budget_thresholds: MemoryBudgetThresholds::default(),
            backend_options: BackendOptions::default(),
            display: None,
        });

        tracing::debug!("requesting adapter...");
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: None,
                force_fallback_adapter: false,
            })
            .await?;

        let adapter_info = adapter.get_info();
        tracing::info!("Adapter [{}][{}] acquired.", adapter_info.name, adapter_info.backend);
        // A CPU rasterizer (llvmpipe, lavapipe) is slower than the software renderer.
        anyhow::ensure!(
            adapter_info.device_type != wgpu::DeviceType::Cpu,
            "only a CPU adapter ({}) is available",
            adapter_info.name
        );
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_features: wgpu::Features::default(),
                required_limits: wgpu::Limits::default(),
                label: None,
                memory_hints: wgpu::MemoryHints::default(),
                experimental_features: wgpu::ExperimentalFeatures::default(),
                trace: Default::default(),
            })
            .await?;

        tracing::debug!("device aquired, continuing...");

        let state = WgpuState {
            instance,
            adapter,
            device,
            queue,
        };

        let renderer = Self {
            state: Arc::new(state),
            maybe_surface: Arc::new(Mutex::new(SurfaceSlot::Empty)),
            creation: Arc::default(),
            request: 0,
            egui_renderer: None,
            scale: 1.0,
        };

        tracing::info!("wgpu initialized successfully");
        Ok(renderer)
    }

    fn init_wgpu_surface(
        state: &WgpuState,
        raw_handles: RawHandles,
        width: u32,
        height: u32,
    ) -> anyhow::Result<WgpuSurface> {
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: raw_handles.raw_display_handle.into(),
            raw_window_handle: raw_handles.raw_window_handle,
        };

        let surface = unsafe { state.instance.create_surface_unsafe(target)? };

        let surface_caps = surface.get_capabilities(&state.adapter);
        tracing::debug!("caps: {:?}", surface_caps);

        let surface_format = match surface_caps.formats.contains(&TextureFormat::Rgba8Unorm) {
            true => TextureFormat::Rgba8Unorm,
            false => *surface_caps
                .formats
                .first()
                .context("the adapter can't draw to this surface")?,
        };

        let alpha_mode = match surface_caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            true => wgpu::CompositeAlphaMode::PreMultiplied,
            false => surface_caps.alpha_modes[0],
        };

        tracing::debug!("using format {:?} {:?}", surface_format, alpha_mode);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };

        surface.configure(&state.device, &config);

        Ok(WgpuSurface {
            surface,
            surface_config: config,
        })
    }
}

impl Renderer for WgpuRenderer {
    fn init_surface(
        &mut self,
        wayland_client: &mut WaylandClient,
        width: u32,
        height: u32,
        scale: f32,
        request_paint: UnboundedSender<()>,
    ) -> anyhow::Result<()> {
        let (width, height) = physical_size(width, height, scale);
        tracing::debug!("wgpu surface {width}x{height} px at scale {scale}");
        self.scale = scale;

        {
            let mut slot = self.maybe_surface.lock().unwrap();
            match &mut *slot {
                SurfaceSlot::Ready(wgpu_surface) => {
                    wgpu_surface.surface_config.width = width;
                    wgpu_surface.surface_config.height = height;
                    wgpu_surface
                        .surface
                        .configure(&self.state.device, &wgpu_surface.surface_config);
                    let _ = request_paint.send(());
                    return Ok(());
                }
                SurfaceSlot::Creating {
                    width: w, height: h, ..
                } => {
                    (*w, *h) = (width, height);
                    return Ok(());
                }
                SurfaceSlot::Empty => {
                    self.request += 1;
                    *slot = SurfaceSlot::Creating {
                        request: self.request,
                        width,
                        height,
                    };
                }
            }
        }

        let raw_handles = wayland_client.get_raw_handles()?;
        let state = self.state.clone();
        let maybe_surface = self.maybe_surface.clone();
        let creation = self.creation.clone();
        let request = self.request;

        tokio::task::spawn_blocking(move || {
            // `destroy_surface` empties the slot, then waits for this lock. So a slot that
            // still holds this request means the `wl_surface` outlives the lock.
            let _creating = creation.lock().unwrap();
            if !maybe_surface.lock().unwrap().is_creating(request) {
                return;
            }
            let created = Self::init_wgpu_surface(&state, raw_handles, width, height);
            let mut slot = maybe_surface.lock().unwrap();
            let SurfaceSlot::Creating { width, height, .. } = *slot else {
                // Hidden while the surface was being created.
                return;
            };
            let mut wgpu_surface = match created {
                Ok(wgpu_surface) => wgpu_surface,
                Err(err) => {
                    tracing::warn!("Critical error: failed to create wgpu surface: {err:#}");
                    *slot = SurfaceSlot::Empty;
                    return;
                }
            };
            if (wgpu_surface.surface_config.width, wgpu_surface.surface_config.height) != (width, height) {
                wgpu_surface.surface_config.width = width;
                wgpu_surface.surface_config.height = height;
                wgpu_surface
                    .surface
                    .configure(&state.device, &wgpu_surface.surface_config);
            }
            *slot = SurfaceSlot::Ready(wgpu_surface);
            drop(slot);
            let _ = request_paint.send(());
        });
        Ok(())
    }

    fn destroy_surface(&mut self, _: &mut WaylandClient) -> anyhow::Result<()> {
        *self.maybe_surface.lock().unwrap() = SurfaceSlot::Empty;
        // The caller destroys the `wl_surface` next; a creation in progress still uses it.
        drop(self.creation.lock().unwrap());
        Ok(())
    }

    fn render(&mut self, _: &mut WaylandClient, gui: &mut Gui) -> anyhow::Result<()> {
        let _span = tracing::trace_span!("Paint").entered();

        let SurfaceSlot::Ready(WgpuSurface {
            surface,
            surface_config,
        }) = &mut *self.maybe_surface.lock().unwrap()
        else {
            tracing::warn!("Render called but no surface!");
            return Ok(());
        };

        tracing::trace!("acquiring frame");
        let CurrentSurfaceTexture::Success(surface_texture) = surface.get_current_texture() else {
            return Ok(());
        };
        tracing::trace!("frame acquired");

        let view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let width = surface_config.width;
        let height = surface_config.height;

        let mut encoder = self
            .state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Render Encoder"),
            });

        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [width, height],
            pixels_per_point: self.scale,
        };

        let (textures_delta, clipped_primitives) =
            gui.get_output(width as f32 / self.scale, height as f32 / self.scale, self.scale);

        tracing::trace!("Updating textures");

        let egui_renderer = self.egui_renderer.get_or_insert_with(|| {
            egui_wgpu::Renderer::new(
                &self.state.device,
                surface_config.format,
                egui_wgpu::RendererOptions::default(),
            )
        });

        for (id, image_delta) in &textures_delta.set {
            egui_renderer.update_texture(&self.state.device, &self.state.queue, *id, image_delta);
        }

        tracing::trace!("Updating buffers");

        egui_renderer.update_buffers(
            &self.state.device,
            &self.state.queue,
            &mut encoder,
            &clipped_primitives,
            &screen_descriptor,
        );

        {
            tracing::trace!("Beginning render pass");

            let render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            egui_renderer.render(
                &mut render_pass.forget_lifetime(),
                &clipped_primitives,
                &screen_descriptor,
            );
        }

        tracing::trace!("Freeing textures");
        for id in &textures_delta.free {
            egui_renderer.free_texture(id);
        }

        tracing::trace!("Submitting queue");
        self.state.queue.submit(iter::once(encoder.finish()));

        tracing::trace!("presenting");
        surface_texture.present();

        tracing::trace!("presented");
        Ok(())
    }
}

/// Threads that rasterize a frame. Drawing is split by primitive and by tile row, so more threads
/// shorten frames until the cards run out of work; the pool exists only while the switcher is shown.
const MAX_RENDER_THREADS: usize = 4;

/// Raster threads ask for a better place in line than ordinary work: a frame is a few milliseconds of
/// work, and on a machine busy with compile jobs a thread waiting its turn is what misses the frame.
/// The kernel grants this only when the user's `RLIMIT_NICE` allows it; otherwise the threads run as usual.
const RASTER_FAVOR: sched::Favor = sched::Favor {
    nice: Some(-10),
    slice_ns: Some(100_000),
};

pub struct SoftwareRenderer {
    buffer: Option<Buffer>,
    scale: f32,
    sw_render: EguiSoftwareRender,
    pool: Option<rayon::ThreadPool>,
}

fn render_pool() -> anyhow::Result<rayon::ThreadPool> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(MAX_RENDER_THREADS);
    spawn_pool(threads)
}

fn spawn_pool(threads: usize) -> anyhow::Result<rayon::ThreadPool> {
    Ok(rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(512 * 1024)
        .thread_name(|index| format!("faro-raster-{index}"))
        .start_handler(|index| {
            let applied = sched::favor_current_thread(RASTER_FAVOR);
            tracing::debug!("raster thread {index} scheduling: {applied:?}");
        })
        .build()?)
}

impl Default for SoftwareRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl SoftwareRenderer {
    pub fn new() -> Self {
        let sw_render = EguiSoftwareRender::new(ColorFieldOrder::Bgra);

        Self {
            buffer: None,
            scale: 1.0,
            sw_render,
            pool: None,
        }
    }
}

impl SoftwareRenderer {
    /// Builds the raster pool once per show. When threads cannot be spawned the frame is drawn on the
    /// calling thread instead.
    fn ensure_pool(&mut self, spawn: impl FnOnce() -> anyhow::Result<rayon::ThreadPool>) {
        if self.pool.is_some() {
            return;
        }
        match spawn() {
            Ok(pool) => self.pool = Some(pool),
            Err(err) => tracing::warn!("cannot start raster threads, drawing on one thread: {err}"),
        }
    }
}

/// Draws one frame, on `pool` when there is one and on the calling thread otherwise. Both apply the
/// frame's texture changes.
fn draw_frame(
    pool: Option<&rayon::ThreadPool>,
    sw_render: &mut EguiSoftwareRender,
    buffer: &mut BufferMutRef,
    primitives: &[egui::ClippedPrimitive],
    textures_delta: &egui::TexturesDelta,
    scale: f32,
) {
    match pool {
        Some(pool) => pool.install(|| sw_render.render(buffer, primitives, textures_delta, scale)),
        None => sw_render.render(buffer, primitives, textures_delta, scale),
    }
}

impl Renderer for SoftwareRenderer {
    fn init_surface(
        &mut self,
        wayland_client: &mut WaylandClient,
        width: u32,
        height: u32,
        scale: f32,
        request_paint: UnboundedSender<()>,
    ) -> anyhow::Result<()> {
        let (width, height) = physical_size(width, height, scale);
        tracing::debug!("creating {width}x{height} px buffer at scale {scale}");
        self.scale = scale;
        self.ensure_pool(render_pool);
        self.buffer = wayland_client.create_buffer(width as i32, height as i32)?.into();
        tracing::debug!("created buffer");
        request_paint.send(())?;
        Ok(())
    }

    fn destroy_surface(&mut self, _: &mut WaylandClient) -> anyhow::Result<()> {
        self.buffer.take();
        self.pool.take();
        Ok(())
    }

    fn render(&mut self, wayland_client: &mut WaylandClient, gui: &mut Gui) -> anyhow::Result<()> {
        tracing::trace!("render requested!!");
        // A paint queued just before the switcher hid arrives after its buffer is gone.
        let Some(buffer) = &mut self.buffer else {
            tracing::debug!("Render called but no buffer");
            return Ok(());
        };

        let (width, height) = (buffer.stride() / 4, buffer.height());
        let (textures_delta, clipped_primitives) =
            gui.get_output(width as f32 / self.scale, height as f32 / self.scale, self.scale);

        wayland_client.get_buffer_mut(buffer, |pixels| {
            // Transparency is not handled correctly if we do not reset the buffer
            pixels.fill(0);

            let (pixelbuf, _): (&mut [[u8; 4]], &mut [u8]) = pixels.as_chunks_mut();
            let mut buffer_ref = BufferMutRef::new(pixelbuf, width as usize, height as usize);

            let sw_render = &mut self.sw_render;
            let scale = self.scale;
            draw_frame(
                self.pool.as_ref(),
                sw_render,
                &mut buffer_ref,
                &clipped_primitives,
                &textures_delta,
                scale,
            );
        });

        wayland_client.update_surface_buffer(buffer);
        tracing::trace!("render complete!!");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, ColorImage, TextureId, epaint};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    /// A 4x4 frame holding one rect that samples the 1x1 white texture sent in the same frame's delta.
    fn white_rect_frame() -> (Vec<egui::ClippedPrimitive>, egui::TexturesDelta) {
        let id = TextureId::Managed(7);
        let mut delta = egui::TexturesDelta::default();
        let image = ColorImage::new([1, 1], vec![Color32::WHITE]);
        delta
            .set
            .push((id, epaint::ImageDelta::full(image, egui::TextureOptions::NEAREST)));
        let mut mesh = epaint::Mesh::with_texture(id);
        let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(4.0, 4.0));
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
        let prim = egui::ClippedPrimitive {
            clip_rect: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(4.0, 4.0)),
            primitive: epaint::Primitive::Mesh(mesh),
        };
        (vec![prim], delta)
    }

    fn draw(pool: Option<&rayon::ThreadPool>) -> Vec<[u8; 4]> {
        let (prims, delta) = white_rect_frame();
        let mut renderer = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
        let mut pixels = vec![[0u8; 4]; 16];
        let mut buffer = BufferMutRef::new(&mut pixels, 4, 4);
        draw_frame(pool, &mut renderer, &mut buffer, &prims, &delta, 1.0);
        pixels
    }

    #[test]
    fn frame_without_a_pool_applies_texture_uploads() {
        assert!(draw(None).iter().all(|p| *p == [255, 255, 255, 255]));
    }

    #[test]
    fn frame_on_a_pool_matches_the_main_thread() {
        let pool = spawn_pool(2).unwrap();
        assert_eq!(draw(Some(&pool)), draw(None));
    }

    #[test]
    fn failed_thread_spawn_leaves_no_pool_and_keeps_drawing() {
        let mut renderer = SoftwareRenderer::new();
        renderer.ensure_pool(|| anyhow::bail!("no threads"));
        assert!(renderer.pool.is_none());
    }

    #[test]
    fn pool_is_built_once_per_show() {
        let spawns = Arc::new(AtomicUsize::new(0));
        let mut renderer = SoftwareRenderer::new();
        for _ in 0..3 {
            let spawns = spawns.clone();
            renderer.ensure_pool(move || {
                spawns.fetch_add(1, Ordering::SeqCst);
                spawn_pool(1)
            });
        }
        assert_eq!(spawns.load(Ordering::SeqCst), 1);
        renderer.pool.take();
        renderer.ensure_pool(|| spawn_pool(1));
        assert!(renderer.pool.is_some());
    }
}
