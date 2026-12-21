//! Times the software renderer without a compositor: `swbench WIDTH SCALE STYLE [PNG]`
//! lays out 12 synthetic windows for a monitor WIDTH points wide, steps the selection
//! six times and prints per-frame times in milliseconds.
use std::time::Duration;

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use egui_software_backend_upstream as upstream;
use faro::{config_worker::Config, gui::Gui, ipc::Style};

/// CPU time of this thread, so other load on the machine does not count.
#[derive(Clone, Copy)]
struct Cpu(f64);

impl Cpu {
    fn now() -> Self {
        let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        Cpu(ts.tv_sec as f64 + ts.tv_nsec as f64 * 1e-9)
    }

    fn since(self, earlier: Cpu) -> Duration {
        Duration::from_secs_f64(self.0 - earlier.0)
    }

    fn elapsed(self) -> Duration {
        Cpu::now().since(self)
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
            px.extend([v as u8, (v + seed as usize) as u8, (v / 2 + x / 16) as u8]);
        }
    }
    px
}

/// `swbench diff A.png B.png`: largest and mean channel difference.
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
        let mut vis = image::RgbaImage::new(a.width(), a.height());
        for (x, y, p) in a.enumerate_pixels() {
            let q = b.get_pixel(x, y);
            let d = (0..4).map(|c| p[c].abs_diff(q[c])).max().unwrap();
            let v = p[0] / 4;
            vis.put_pixel(
                x,
                y,
                if d > 8 {
                    image::Rgba([255, 0, 0, 255])
                } else {
                    image::Rgba([v, v, v, 255])
                },
            );
        }
        vis.save(out).unwrap();
    }
    println!(
        "max channel diff {max}, mean {:.4}, {over} channels differ by more than 8",
        sum as f64 / a.as_raw().len() as f64
    );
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
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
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
    let (pw, ph) = ((w as f32 * scale).round() as usize, (h as f32 * scale).round() as usize);
    eprintln!("window {w}x{h} points, buffer {pw}x{ph}");
    let mut sw = EguiSoftwareRender::new(ColorFieldOrder::Bgra).with_caching(std::env::var_os("NOCACHE").is_none());
    let mut reference = upstream::EguiSoftwareRender::new(upstream::ColorFieldOrder::Bgra);
    let mut ref_pixels = vec![[0u8; 4]; pw * ph];
    let mut pixels = vec![[0u8; 4]; pw * ph];
    let mut max_diff = 0u8;
    let mut sum_diff = 0u64;
    let mut diff_frames = 0u64;
    let mut ref_times: Vec<f64> = Vec::new();
    let mut times: Vec<(f64, f64)> = Vec::new();
    let compare = std::env::var_os("COMPARE").is_some();
    let mut frame = |gui: &mut Gui,
                     pixels: &mut Vec<[u8; 4]>,
                     max_diff: &mut u8,
                     sum_diff: &mut u64,
                     diff_frames: &mut u64,
                     ref_times: &mut Vec<f64>| {
        let t0 = Cpu::now();
        let (delta, prims) = gui.get_output(w as f32, h as f32, scale);
        let t1 = Cpu::now();
        pixels.fill([0; 4]);
        let mut buf = BufferMutRef::new(pixels, pw, ph);
        sw.render(&mut buf, &prims, &delta, scale);
        let t2 = Cpu::now();
        if compare {
            ref_pixels.fill([0; 4]);
            let mut rbuf = upstream::BufferMutRef::new(&mut ref_pixels, pw, ph);
            let r0 = Cpu::now();
            reference.render(&mut rbuf, &prims, &delta, scale);
            ref_times.push(r0.elapsed().as_secs_f64() * 1e3);
            for (a, b) in pixels.iter().zip(ref_pixels.iter()) {
                for c in 0..4 {
                    let d = a[c].abs_diff(b[c]);
                    *max_diff = (*max_diff).max(d);
                    *sum_diff += d as u64;
                }
            }
            *diff_frames += 1;
        }
        (t1.since(t0), t2.since(t1))
    };
    // Settle the opening animation and warm the caches.
    for _ in 0..10 {
        frame(
            &mut gui,
            &mut pixels,
            &mut max_diff,
            &mut sum_diff,
            &mut diff_frames,
            &mut ref_times,
        );
        std::thread::sleep(Duration::from_millis(16));
    }
    let steps: usize = std::env::var("STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(6);
    for _ in 0..steps {
        gui.select_next_item();
        while gui.needs_repaint() || gui.is_animating() {
            let (a, b) = frame(
                &mut gui,
                &mut pixels,
                &mut max_diff,
                &mut sum_diff,
                &mut diff_frames,
                &mut ref_times,
            );
            times.push((a.as_secs_f64() * 1e3, b.as_secs_f64() * 1e3));
            std::thread::sleep(Duration::from_millis(16));
        }
    }
    let pct = |v: &mut Vec<f64>, p: f64| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[((v.len() as f64 * p) as usize).min(v.len() - 1)]
    };
    let mut ui: Vec<f64> = times.iter().map(|t| t.0).collect();
    let mut rs: Vec<f64> = times.iter().map(|t| t.1).collect();
    let mut tot: Vec<f64> = times.iter().map(|t| t.0 + t.1).collect();
    println!(
        "{} frames  ui med {:.1}  raster med {:.1} p95 {:.1}  total med {:.1} p95 {:.1} max {:.1}",
        times.len(),
        pct(&mut ui, 0.5),
        pct(&mut rs, 0.5),
        pct(&mut rs, 0.95),
        pct(&mut tot, 0.5),
        pct(&mut tot, 0.95),
        pct(&mut tot, 1.0)
    );
    if compare {
        let (mut x0, mut y0, mut x1, mut y1, mut count) = (usize::MAX, usize::MAX, 0, 0, 0);
        for (i, (a, b)) in pixels.iter().zip(ref_pixels.iter()).enumerate() {
            if (0..4).any(|c| a[c].abs_diff(b[c]) > 8) {
                let (x, y) = (i % pw, i / pw);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                count += 1;
            }
        }
        println!("last frame: {count} pixels differ by more than 8, within x {x0}..{x1} y {y0}..{y1}");
        ref_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "upstream raster med {:.1} p95 {:.1}",
            ref_times[ref_times.len() / 2],
            ref_times[ref_times.len() * 95 / 100]
        );
        println!(
            "vs upstream over {} frames: max channel diff {}, mean {:.4}",
            diff_frames,
            max_diff,
            sum_diff as f64 / (diff_frames.max(1) * (pw * ph * 4) as u64) as f64
        );
    }
    if let Some(path) = args.get(4) {
        let mut rgba = Vec::with_capacity(pw * ph * 4);
        for p in pixels.iter() {
            rgba.extend([p[2], p[1], p[0], p[3]]);
        }
        image::save_buffer(path, &rgba, pw as u32, ph as u32, image::ColorType::Rgba8).unwrap();
    }
}
