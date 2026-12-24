//! Times the software renderer without a compositor.
//!
//! `swbench MONITOR_WIDTH SCALE fan|carousel|grid [OUT.png]` lays out 12 synthetic windows for a monitor
//! MONITOR_WIDTH points wide, steps the selection six times on a fixed 60 Hz animation clock and prints the
//! wall time per frame in milliseconds. Environment:
//!
//! - `COMPARE=1` also renders every frame with the unmodified upstream renderer and reports the pixel difference.
//! - `NOCACHE=1` turns the primitive cache off.
//! - `CACHE=1` draws through the renderer's primitive cache instead of straight into the frame as the daemon does.
//! - `STEPS=n` changes the number of selection steps.
//! - `THREADS=n` draws on n threads (default 1), the calling thread included unless `CACHE=1`.
//! - `PACED=1` waits for a 60 Hz tick before each frame, so the threads sleep between frames as they do in the daemon.
//! - `JUMPS=n` advances the animation clock by n microseconds per frame and reports how much of the picture
//!   changes from one frame to the next, so a small n shows anything that changes at once.
//! - `FAVOR=1` asks for the daemon's thread priority, to measure scheduling under load.
//!
//! `swbench diff A.png B.png [OUT.png]` prints the largest and mean channel difference of two images and
//! writes a map of the pixels that differ by more than 8.
use std::time::{Duration, Instant};

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use egui_software_backend_upstream as upstream;
use faro::{config_worker::Config, gui::Gui, ipc::Style, raster_pool::RasterPool, sched};

/// A point on the wall clock.
#[derive(Clone, Copy)]
struct Wall(f64);

impl Wall {
    fn now() -> Self {
        let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
        Wall(ts.tv_sec as f64 + ts.tv_nsec as f64 * 1e-9)
    }

    fn ms_since(self, earlier: Wall) -> f64 {
        (self.0 - earlier.0) * 1e3
    }
}

fn preview(seed: u32) -> Vec<u8> {
    let (w, h) = (640usize, 360usize);
    let mut px = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let text = (y / 14 % 2 == 0) && ((x * 7 + y * 13 + seed as usize * 31) % 11 < 6) && x > 20 && x < 500;
            let base = 24 + (seed as usize * 9) % 40;
            let v = if y < 24 {
                60
            } else if text {
                200
            } else {
                base + y / 8
            };
            // Neighbors differ as much as a dark and a light window do.
            let v = if seed.is_multiple_of(2) { v / 4 } else { 255 - v / 4 };
            px.extend([v as u8, (v + seed as usize) as u8, (v / 2 + x / 16) as u8]);
        }
    }
    px
}

fn percentile(values: &mut [f64], p: f64) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    values[((values.len() as f64 * p) as usize).min(values.len() - 1)]
}

fn diff_images(a: &str, b: &str) {
    let (a, b) = (image::open(a).unwrap().to_rgba8(), image::open(b).unwrap().to_rgba8());
    assert_eq!(a.dimensions(), b.dimensions());
    let (mut max, mut sum, mut over) = (0u8, 0u64, 0u64);
    for (x, y) in a.as_raw().iter().zip(b.as_raw()) {
        let d = x.abs_diff(*y);
        max = max.max(d);
        sum += d as u64;
        over += (d > 8) as u64;
    }
    if let Some(out) = std::env::args().nth(4) {
        let mut map = image::RgbaImage::new(a.width(), a.height());
        for (x, y, p) in a.enumerate_pixels() {
            let q = b.get_pixel(x, y);
            let d = (0..4).map(|c| p[c].abs_diff(q[c])).max().unwrap();
            let v = p[0] / 4;
            map.put_pixel(
                x,
                y,
                if d > 8 {
                    image::Rgba([255, 0, 0, 255])
                } else {
                    image::Rgba([v, v, v, 255])
                },
            );
        }
        map.save(out).unwrap();
    }
    println!(
        "max channel diff {max}, mean {:.4}, {over} channels differ by more than 8",
        sum as f64 / a.as_raw().len() as f64
    );
}

type Pixels = Vec<[u8; 4]>;

struct Bench {
    gui: Gui,
    points: (f32, f32),
    scale: f32,
    size: (usize, usize),
    renderer: EguiSoftwareRender,
    pixels: Vec<[u8; 4]>,
    upstream: Option<(upstream::EguiSoftwareRender, Vec<[u8; 4]>)>,
    pool: rayon::ThreadPool,
    banded: bool,
    raster_pool: RasterPool,
    paced: bool,
    start: Instant,
    clock: Instant,
    tick: Duration,
    /// The last frame, and the mean channel difference between each pair of frames.
    jumps: Option<(Pixels, Vec<f64>)>,
    ui_ms: Vec<f64>,
    raster_ms: Vec<f64>,
    upstream_ms: Vec<f64>,
    max_diff: u8,
    sum_diff: u64,
    compared: u64,
}

impl Bench {
    /// Renders one frame 1/60 s after the last; returns false once the animation is at rest.
    fn frame(&mut self, record: bool) {
        self.clock += self.tick;
        if self.paced {
            // The next 60 Hz tick, as a compositor's frame callback would come.
            let since = self.start.elapsed().as_micros() as u64;
            std::thread::sleep(Duration::from_micros(16_667 - since % 16_667));
        }
        let (w, h) = self.points;
        let (pw, ph) = self.size;
        let t0 = Wall::now();
        let (delta, prims) = self.gui.get_output_at(self.clock, w, h, self.scale);
        let t1 = Wall::now();
        self.pixels.fill([0; 4]);
        let mut buffer = BufferMutRef::new(&mut self.pixels, pw, ph);
        if self.banded {
            self.renderer
                .render_banded(&mut buffer, &prims, &delta, self.scale, |work| {
                    self.raster_pool.run(work)
                });
        } else {
            self.pool
                .install(|| self.renderer.render(&mut buffer, &prims, &delta, self.scale));
        }
        let t2 = Wall::now();
        if record {
            self.ui_ms.push(t1.ms_since(t0));
            self.raster_ms.push(t2.ms_since(t1));
        }
        if let Some((last, jumps)) = &mut self.jumps {
            let pairs = self.pixels.as_flattened().iter().zip(last.as_flattened());
            let sum: u64 = pairs.map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
            if record {
                jumps.push(sum as f64 / (last.len() * 4) as f64);
            }
            last.copy_from_slice(&self.pixels);
        }
        if let Some((renderer, pixels)) = &mut self.upstream {
            pixels.fill([0; 4]);
            let mut buffer = upstream::BufferMutRef::new(pixels, pw, ph);
            let r0 = Wall::now();
            renderer.render(&mut buffer, &prims, &delta, self.scale);
            if record {
                self.upstream_ms.push(Wall::now().ms_since(r0));
            }
            for (a, b) in self.pixels.iter().zip(pixels.iter()) {
                for c in 0..4 {
                    let d = a[c].abs_diff(b[c]);
                    self.max_diff = self.max_diff.max(d);
                    self.sum_diff += d as u64;
                }
            }
            self.compared += 1;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "diff" {
        diff_images(&args[2], &args[3]);
        return;
    }
    let monitor: u32 = args[1].parse().unwrap();
    let scale: f32 = args[2].parse().unwrap();
    let style = match args[3].as_str() {
        "fan" => Style::Fan,
        "carousel" => Style::Carousel,
        _ => Style::Grid,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = runtime.enter();
    let mut gui = Gui::new(&Config::default());
    for id in 0..12u32 {
        gui.add_item(id);
        gui.update_item_title(id, format!("Terminal {id}"));
        gui.update_item_app_id(id, "com.system76.CosmicTerm".into());
        gui.update_item_preview(id, &preview(id), 640);
    }
    gui.set_style_override(Some(style));
    gui.set_monitor_width(monitor);
    gui.reset_selected_item();
    let (w, h, _) = gui.get_window_dimensions();
    let size = ((w as f32 * scale).round() as usize, (h as f32 * scale).round() as usize);
    eprintln!("window {w}x{h} points, buffer {}x{}", size.0, size.1);

    let favored = std::env::var_os("FAVOR").is_some();
    let favor = move || {
        if favored && !sched::favor_drawing_thread() {
            eprintln!("not allowed to raise a thread's priority");
        }
    };
    favor();
    let banded = std::env::var_os("CACHE").is_none();
    let helpers = std::env::var("THREADS").map_or(0, |n| n.parse::<usize>().unwrap() - 1);
    let compare = std::env::var_os("COMPARE").is_some();
    let jumps: Option<u64> = std::env::var("JUMPS").ok().map(|n| n.parse().unwrap());
    let mut bench = Bench {
        gui,
        points: (w as f32, h as f32),
        scale,
        size,
        renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra).with_caching(std::env::var_os("NOCACHE").is_none()),
        pixels: vec![[0; 4]; size.0 * size.1],
        upstream: compare.then(|| {
            (
                upstream::EguiSoftwareRender::new(upstream::ColorFieldOrder::Bgra),
                vec![[0; 4]; size.0 * size.1],
            )
        }),
        pool: rayon::ThreadPoolBuilder::new()
            .start_handler(move |_| favor())
            .num_threads(helpers + 1)
            .build()
            .unwrap(),
        banded,
        raster_pool: RasterPool::new(helpers, move |_| favor()),
        paced: std::env::var_os("PACED").is_some(),
        start: Instant::now(),
        clock: Instant::now(),
        tick: Duration::from_micros(jumps.unwrap_or(16_667)),
        jumps: jumps.map(|_| (vec![[0; 4]; size.0 * size.1], Vec::new())),
        ui_ms: Vec::new(),
        raster_ms: Vec::new(),
        upstream_ms: Vec::new(),
        max_diff: 0,
        sum_diff: 0,
        compared: 0,
    };

    // Settle the opening animation and warm the caches.
    for _ in 0..12 {
        bench.frame(false);
    }
    let steps: usize = std::env::var("STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(6);
    for _ in 0..steps {
        bench.gui.select_next_item();
        while bench.gui.needs_repaint() || bench.gui.is_animating() {
            bench.frame(true);
        }
    }

    let mut total: Vec<f64> = bench.ui_ms.iter().zip(&bench.raster_ms).map(|(a, b)| a + b).collect();
    println!(
        "{} frames  ui med {:.1}  raster med {:.1} p95 {:.1}  total med {:.1} p95 {:.1} max {:.1}",
        total.len(),
        percentile(&mut bench.ui_ms, 0.5),
        percentile(&mut bench.raster_ms, 0.5),
        percentile(&mut bench.raster_ms, 0.95),
        percentile(&mut total, 0.5),
        percentile(&mut total, 0.95),
        percentile(&mut total, 1.0)
    );
    if let Some((_, jumps)) = &mut bench.jumps {
        println!(
            "change per frame: med {:.3} p95 {:.3} max {:.3}",
            percentile(jumps, 0.5),
            percentile(jumps, 0.95),
            percentile(jumps, 1.0)
        );
    }
    if compare {
        println!(
            "upstream raster med {:.1} p95 {:.1}",
            percentile(&mut bench.upstream_ms, 0.5),
            percentile(&mut bench.upstream_ms, 0.95)
        );
        println!(
            "vs upstream over {} frames: max channel diff {}, mean {:.4}",
            bench.compared,
            bench.max_diff,
            bench.sum_diff as f64 / (bench.compared.max(1) * (size.0 * size.1 * 4) as u64) as f64
        );
    }
    if let Some(path) = args.get(4) {
        let mut rgba = Vec::with_capacity(size.0 * size.1 * 4);
        for p in &bench.pixels {
            rgba.extend([p[2], p[1], p[0], p[3]]);
        }
        image::save_buffer(path, &rgba, size.0 as u32, size.1 as u32, image::ColorType::Rgba8).unwrap();
    }
}
