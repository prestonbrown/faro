//! Drawing straight into the output.
//!
//! The primitive cache pays off while little changes. When most of a frame moves it only adds work: each
//! primitive is drawn into its own buffer, then copied to the canvas, then to the output. This path
//! keeps nothing between frames. It splits the output into bands of rows shared between threads and
//! leaves out pixels that something opaque drawn later covers.

use alloc::{vec, vec::Vec};
use core::ops::Range;

use egui::{Vec2, epaint::Primitive, vec2};

use crate::{
    BufferMutRef, EguiSoftwareRender,
    egui_texture::EguiTexture,
    math::i64vec2::i64vec2,
    raster::{
        bary::SingleStepper,
        span::{calc_row_span, step_rcp},
    },
    render::draw_egui_mesh,
};

/// Rows per band. Small enough that a thread the system pauses holds up little of the frame, large
/// enough that the per-band work for each triangle stays small.
const BAND_ROWS: usize = 32;

/// A mesh in output pixels, with where it lands.
struct Prepared {
    mesh: egui::Mesh,
    clip: egui::Rect,
    rows: Range<usize>,
    /// Index into the list of covered-column tables that applies to this mesh.
    covered: usize,
}

impl EguiSoftwareRender {
    /// Clears `buffer` and draws the paint jobs into it without the primitive cache. `share` is given the
    /// drawing work and calls it at least once, on as many threads as it likes, returning when every call
    /// has. The result matches `render` to within rounding.
    pub fn render_banded(
        &mut self,
        buffer: &mut BufferMutRef,
        paint_jobs: &[egui::ClippedPrimitive],
        textures_delta: &egui::TexturesDelta,
        pixels_per_point: f32,
        share: impl FnOnce(&(dyn Fn() + Sync)),
    ) {
        self.set_textures(textures_delta);

        let (width, height) = (buffer.width, buffer.height);
        let mut prepared = self.prepare(paint_jobs, pixels_per_point, width, height);
        let covered = self.find_covered(&mut prepared, width, height);

        let draw_band = |band: usize, data: &mut [[u8; 4]]| {
            data.fill([0; 4]);
            let rows = band * BAND_ROWS..band * BAND_ROWS + data.len() / width;
            for job in &prepared {
                if job.rows.start >= rows.end || job.rows.end <= rows.start {
                    continue;
                }
                let mut target = BufferMutRef {
                    data,
                    width,
                    height,
                    width_extent: width - 1,
                    height_extent: height - 1,
                    first_row: rows.start,
                    covered: &covered[job.covered],
                };
                let mut clip = job.clip;
                clip.min.y = clip.min.y.max(rows.start as f32);
                clip.max.y = clip.max.y.min(rows.end as f32);
                draw_egui_mesh::<8>(
                    self.simd_impl,
                    &self.textures,
                    &mut target,
                    &clip,
                    &job.mesh,
                    Vec2::ZERO,
                    self.allow_raster_opt,
                    self.convert_tris_to_rects,
                    #[cfg(all(feature = "raster_stats", not(feature = "rayon")))]
                    &mut Default::default(),
                );
            }
        };

        let bands = std::sync::Mutex::new(buffer.data.chunks_mut(width * BAND_ROWS).enumerate());
        share(&|| {
            loop {
                let next = bands.lock().unwrap().next();
                let Some((band, data)) = next else { break };
                draw_band(band, data);
            }
        });

        self.free_textures(textures_delta);
    }

    fn prepare(
        &self,
        paint_jobs: &[egui::ClippedPrimitive],
        pixels_per_point: f32,
        width: usize,
        height: usize,
    ) -> Vec<Prepared> {
        let mut prepared = Vec::with_capacity(paint_jobs.len());
        for egui::ClippedPrimitive { clip_rect, primitive } in paint_jobs {
            let Primitive::Mesh(mesh) = primitive else { continue };
            if mesh.indices.is_empty() {
                continue;
            }
            let (mut min, mut max) = (Vec2::splat(f32::MAX), Vec2::splat(-f32::MAX));
            let mesh = self.prepare_px_mesh(pixels_per_point, mesh, &mut min, &mut max);
            let bounds = egui::Rect::from_min_max(
                (clip_rect.min * pixels_per_point)
                    .to_vec2()
                    .max(vec2(0.0, 0.0))
                    .to_pos2(),
                clip_rect.max * pixels_per_point,
            );
            let top = min.y.max(bounds.min.y).clamp(0.0, height as f32) as usize;
            let bottom = (max.y.min(bounds.max.y).clamp(0.0, height as f32) + 1.0) as usize;
            if min.x > width as f32 || max.x < 0.0 {
                continue;
            }
            prepared.push(Prepared {
                mesh,
                clip: bounds,
                rows: top..bottom.min(height),
                covered: 0,
            });
        }
        prepared
    }

    /// Works from the last mesh to the first, collecting per row the columns opaque pictures cover, and
    /// tells every mesh which table was complete when its turn came. Table 0 is empty.
    fn find_covered(&self, prepared: &mut [Prepared], width: usize, height: usize) -> Vec<Vec<[u32; 2]>> {
        let mut tables = vec![vec![[0u32; 2]; height]];
        for job in prepared.iter_mut().rev() {
            job.covered = tables.len() - 1;
            let opaque = self
                .textures
                .get(&job.mesh.texture_id)
                .is_some_and(|t| is_opaque(&job.mesh, t));
            if !opaque {
                continue;
            }
            let mut table = tables[job.covered].clone();
            let mut any = false;
            for (y, span) in covered_rows(job, width, height) {
                any |= add_span(&mut table[y], span);
            }
            if any {
                tables.push(table);
            }
        }
        tables
    }
}

/// Whether every pixel of `mesh` replaces what is under it: one opaque color all over, either times an
/// opaque texture or times a single opaque texel.
fn is_opaque(mesh: &egui::Mesh, texture: &EguiTexture) -> bool {
    let first = mesh.vertices[0];
    first.color.a() == 255
        && mesh.vertices.iter().all(|v| v.color == first.color)
        && (texture.opaque
            || (texture.sample_bilinear(first.uv.to_vec2())[3] == 255
                && mesh.vertices.iter().all(|v| v.uv == first.uv)))
}

/// The columns `mesh` fills without a gap in each row, one pixel short at every edge so that a different
/// rounding of the edge cannot leave a pixel undrawn.
fn covered_rows(job: &Prepared, width: usize, height: usize) -> impl Iterator<Item = (usize, [u32; 2])> {
    let bounds = [
        i64vec2(job.clip.min.x.ceil() as i64, job.clip.min.y.ceil() as i64),
        i64vec2(
            (job.clip.max.x as i64).min(width as i64),
            (job.clip.max.y as i64).min(height as i64),
        ),
    ];
    // Leftmost and rightmost column, and a sum that adds the code of each triangle's right end and subtracts
    // that of its left end. Where triangles join, the codes cancel; only a row filled once from end to end,
    // with neither gap nor overlap, sums up to the codes of its own two ends.
    let mut rows = vec![(i64::MAX, 0i64, 0u64); job.rows.len()];
    for tri in job.mesh.indices.chunks_exact(3) {
        let tri = [0, 1, 2].map(|i| job.mesh.vertices[tri[i] as usize].pos.to_vec2());
        let Some((min, max, _, mut stepper)) = SingleStepper::from_ss_tri_backface_cull::<8>(bounds, &tri) else {
            continue;
        };
        let rcp = step_rcp(&stepper);
        for y in min.y..max.y {
            stepper.row_start();
            if let Some((start, end)) = calc_row_span(&stepper, max.x - min.x, &rcp)
                && let Some(row) = (y as usize).checked_sub(job.rows.start).and_then(|i| rows.get_mut(i))
            {
                row.0 = row.0.min(min.x + start);
                row.1 = row.1.max(min.x + end);
                row.2 = row
                    .2
                    .wrapping_add(column_code(min.x + end))
                    .wrapping_sub(column_code(min.x + start));
            }
            stepper.row_step();
        }
    }
    let first = job.rows.start;
    let last = rows.len().saturating_sub(1);
    rows.into_iter()
        .enumerate()
        .filter(move |&(i, (left, right, filled))| {
            i > 0
                && i < last
                && right - left.min(right) > 2
                && filled == column_code(right).wrapping_sub(column_code(left))
        })
        .map(move |(i, (left, right, _))| (first + i, [left as u32 + 1, right as u32 - 1]))
}

/// A number for a column that no sum of a few others equals by chance (the splitmix64 finalizer).
fn column_code(x: i64) -> u64 {
    let x = (x as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Adds `span` to the covered columns `row`. One stretch is kept per row: two that do not meet leave the
/// longer one. Returns whether `row` changed.
fn add_span(row: &mut [u32; 2], span: [u32; 2]) -> bool {
    let before = *row;
    let meets = span[0] <= row[1] && row[0] <= span[1];
    if row[0] >= row[1] || (!meets && span[1] - span[0] > row[1] - row[0]) {
        *row = span;
    } else if meets {
        *row = [row[0].min(span[0]), row[1].max(span[1])];
    }
    *row != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ColorFieldOrder;
    use egui::{ClippedPrimitive, Color32, ColorImage, Mesh, Pos2, Rect, TextureId, TextureOptions, pos2};

    const SIZE: usize = 200;

    /// A quad with the corners given clockwise from the top left, `colors` at the top and the bottom.
    fn quad(texture: u64, corners: [Pos2; 4], colors: [Color32; 2]) -> ClippedPrimitive {
        let mut mesh = Mesh::with_texture(TextureId::Managed(texture));
        let uvs = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)];
        for (i, (pos, uv)) in corners.into_iter().zip(uvs).enumerate() {
            let color = colors[i / 2];
            mesh.vertices.push(egui::epaint::Vertex { pos, uv, color });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ClippedPrimitive {
            clip_rect: Rect::from_min_max(pos2(5.0, 5.0), pos2(190.0, 170.0)),
            primitive: Primitive::Mesh(mesh),
        }
    }

    fn textures() -> egui::TexturesDelta {
        let picture = |seed: usize, alpha: u8| {
            let pixels = (0..64 * 64).map(|i| {
                let v = (i * 37 + seed * 91) % 251;
                Color32::from_rgba_unmultiplied(v as u8, (v / 2) as u8, (255 - v) as u8, alpha)
            });
            ColorImage::new([64, 64], pixels.collect())
        };
        let mut delta = egui::TexturesDelta::default();
        for (id, alpha) in [(1, 255), (2, 255), (3, 120)] {
            let image = picture(id as usize, alpha);
            delta.set.push((
                TextureId::Managed(id),
                egui::epaint::ImageDelta::full(image, TextureOptions::LINEAR),
            ));
        }
        delta
    }

    /// Slanted cards that overlap: opaque, translucent under and over opaque ones, one with a gradient.
    fn cards() -> Vec<ClippedPrimitive> {
        let white = [Color32::WHITE; 2];
        let dim = [Color32::from_gray(90); 2];
        let fade = [Color32::WHITE.gamma_multiply(0.6), Color32::TRANSPARENT];
        let card = |x: f32, slant: f32| {
            [
                pos2(x, 20.0 + slant),
                pos2(x + 90.0, 20.0 - slant),
                pos2(x + 90.0, 150.0 + slant),
                pos2(x, 150.0 - slant),
            ]
        };
        vec![
            quad(3, card(2.0, 3.0), white),
            quad(1, card(15.0, 9.0), dim),
            quad(2, card(70.0, -7.0), white),
            quad(3, card(40.0, 5.0), fade),
            quad(1, card(50.0, 0.0), white),
            quad(3, card(95.0, 4.0), white),
        ]
    }

    fn drawn_banded(jobs: &[ClippedPrimitive], scale: f32) -> Vec<[u8; 4]> {
        let mut renderer = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
        let mut pixels = vec![[77; 4]; SIZE * SIZE];
        let mut buffer = BufferMutRef::new(&mut pixels, SIZE, SIZE);
        renderer.render_banded(&mut buffer, jobs, &textures(), scale, |work| {
            std::thread::scope(|scope| {
                scope.spawn(work);
                work();
            })
        });
        pixels
    }

    #[test]
    fn a_banded_frame_equals_the_cached_one() {
        for scale in [0.7, 1.0] {
            let mut renderer = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
            let mut expected = vec![[0; 4]; SIZE * SIZE];
            let mut buffer = BufferMutRef::new(&mut expected, SIZE, SIZE);
            renderer.render(&mut buffer, &cards(), &textures(), scale);
            assert!(
                expected.iter().filter(|p| p[3] == 255).count() > 5000,
                "the scene is drawn"
            );
            for (i, (got, want)) in drawn_banded(&cards(), scale).iter().zip(&expected).enumerate() {
                for c in 0..4 {
                    // The cache blends the layers in another order, which rounds differently.
                    let off = got[c].abs_diff(want[c]);
                    assert!(off <= 3, "pixel {},{}: {got:?}, not {want:?}", i % SIZE, i / SIZE);
                }
            }
        }
    }

    #[test]
    fn only_later_opaque_pictures_cover_a_mesh() {
        let mut renderer = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
        renderer.set_textures(&textures());
        let mut prepared = renderer.prepare(&cards(), 1.0, SIZE, SIZE);
        let tables = renderer.find_covered(&mut prepared, SIZE, SIZE);
        let at_row = |job: usize| tables[prepared[job].covered][85];
        // Nothing opaque follows the last two; the straight card at 50..140 is one pixel short per side.
        assert_eq!(at_row(5), [0, 0]);
        assert_eq!(at_row(4), [0, 0]);
        assert_eq!(at_row(3), [51, 139]);
        assert_eq!(at_row(2), [51, 139]);
        assert_eq!(at_row(1), [51, 159]);
        assert_eq!(at_row(0), [16, 159]);
        // The last card starts at row 20; its first row is left out.
        assert_eq!(tables[prepared[3].covered][20], [0, 0]);
        assert_eq!(tables[prepared[3].covered][21], [51, 139]);
    }

    #[test]
    fn a_mesh_that_overlaps_itself_does_not_hide_its_own_gap() {
        let rect = |x: f32, width: f32| {
            let (top, bottom) = (20.0, 150.0);
            [
                pos2(x, top),
                pos2(x + width, top),
                pos2(x + width, bottom),
                pos2(x, bottom),
            ]
        };
        let white = [Color32::WHITE; 2];
        let below = quad(1, rect(10.0, 100.0), white);
        // Columns 20..40 twice, then 60..80: as many filled columns as the whole stretch is wide.
        let mut cover = quad(2, rect(20.0, 20.0), white);
        for x in [20.0, 60.0] {
            let Primitive::Mesh(more) = quad(2, rect(x, 20.0), white).primitive else {
                unreachable!()
            };
            let Primitive::Mesh(mesh) = &mut cover.primitive else {
                unreachable!()
            };
            mesh.append(more);
        }
        let only_below = drawn_banded(std::slice::from_ref(&below), 1.0);
        let both = drawn_banded(&[below, cover], 1.0);
        let gap = 85 * SIZE + 50;
        assert_eq!(only_below[gap][3], 255);
        assert_eq!(both[gap], only_below[gap]);
    }

    #[test]
    fn straight_rects_drawn_in_bands_equal_the_cached_ones() {
        // Two rects per mesh take the renderer's path for rects.
        let rects = |texture: u64, x: f32, color: Color32| {
            let corners = |y: f32| {
                [
                    pos2(x, y),
                    pos2(x + 70.5, y),
                    pos2(x + 70.5, y + 60.0),
                    pos2(x, y + 60.0),
                ]
            };
            let mut job = quad(texture, corners(12.0), [color; 2]);
            let Primitive::Mesh(more) = quad(texture, corners(80.25), [color; 2]).primitive else {
                unreachable!()
            };
            let Primitive::Mesh(mesh) = &mut job.primitive else {
                unreachable!()
            };
            mesh.append(more);
            job
        };
        // The third covers the right part of the first and the left part of the second.
        let jobs = [
            rects(1, 10.0, Color32::WHITE),
            rects(3, 100.0, Color32::from_gray(200)),
            rects(2, 60.0, Color32::from_gray(120)),
            rects(3, 90.0, Color32::WHITE),
        ];
        let mut renderer = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
        let mut expected = vec![[0; 4]; SIZE * SIZE];
        let mut buffer = BufferMutRef::new(&mut expected, SIZE, SIZE);
        renderer.render(&mut buffer, &jobs, &textures(), 1.0);
        for (i, (got, want)) in drawn_banded(&jobs, 1.0).iter().zip(&expected).enumerate() {
            for c in 0..4 {
                let off = got[c].abs_diff(want[c]);
                assert!(off <= 3, "pixel {},{}: {got:?}, not {want:?}", i % SIZE, i / SIZE);
            }
        }
    }

    #[test]
    fn covered_columns_join_when_they_meet_and_otherwise_the_longer_stays() {
        let mut row = [0, 0];
        assert!(add_span(&mut row, [10, 20]));
        assert!(add_span(&mut row, [20, 30]));
        assert_eq!(row, [10, 30]);
        assert!(!add_span(&mut row, [40, 50]));
        assert_eq!(row, [10, 30]);
        assert!(add_span(&mut row, [40, 90]));
        assert_eq!(row, [40, 90]);
        assert!(!add_span(&mut row, [50, 60]));
    }
}
