//! Times the software renderer without a compositor: `swbench WIDTH SCALE STYLE [PNG]`
//! lays out 12 synthetic windows for a monitor WIDTH points wide, steps the selection
//! six times and prints per-frame times in milliseconds.
use std::time::{Duration, Instant};

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use egui_software_backend_upstream as upstream;
use faro::{config_worker::Config, gui::Gui, ipc::Style};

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

fn main() {
    let args: Vec<String> = std::env::args().collect();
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
    let mut sw = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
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
        let t0 = Instant::now();
        let (delta, prims) = gui.get_output(w as f32, h as f32, scale);
        let t1 = Instant::now();
        pixels.fill([0; 4]);
        let mut buf = BufferMutRef::new(pixels, pw, ph);
        sw.render(&mut buf, &prims, &delta, scale);
        let t2 = Instant::now();
        if compare {
            ref_pixels.fill([0; 4]);
            let mut rbuf = upstream::BufferMutRef::new(&mut ref_pixels, pw, ph);
            let r0 = Instant::now();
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
        (t1 - t0, t2 - t1)
    };
    // Settle the opening animation and warm the caches.
    for _ in 0..30 {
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
