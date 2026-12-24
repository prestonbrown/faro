use constify::constify;
use egui::Vec2;

use crate::{
    BufferMutRef,
    color::{SampleRow, SelectedImpl, Tint, vec4_to_u8x4},
    egui_texture::{EguiTexture, bilinear_texels, lerp_u8x4, mul_u8x4, tint_over},
    math::vec4::Vec4,
    raster::{
        bary::SingleStepper,
        span::{calc_row_span, step_rcp},
    },
    render::DrawInfo,
};

#[constify]
pub fn draw_tri<const SUBPIX_BITS: i32>(
    simd_impl: impl SelectedImpl,
    buffer: &mut BufferMutRef,
    texture: &EguiTexture,
    draw: &DrawInfo,
    #[constify] vert_col_vary: bool,
    #[constify] vert_uvs_vary: bool,
    #[constify] alpha_blend: bool,
) {
    simd_impl.dispatch(|simd_impl| {
        draw_tri_impl::<SUBPIX_BITS, vert_col_vary, vert_uvs_vary, alpha_blend>(simd_impl, buffer, texture, draw)
    })
}

#[inline]
#[allow(non_upper_case_globals)]
fn draw_tri_impl<
    const SUBPIX_BITS: i32,
    const vert_col_vary: bool,
    const vert_uvs_vary: bool,
    const alpha_blend: bool,
>(
    simd_impl: impl SelectedImpl,
    buffer: &mut BufferMutRef,
    texture: &EguiTexture,
    draw: &DrawInfo,
) {
    let Some((ss_min, ss_max, sp_inv_area, mut stepper)) =
        SingleStepper::from_ss_tri_backface_cull::<SUBPIX_BITS>(draw.clip_bounds, &draw.ss_tri)
    else {
        return;
    };

    let step_rcp = step_rcp(&stepper);

    let mut vert_col_stepper = if vert_col_vary {
        stepper.attr(&draw.colors, sp_inv_area)
    } else {
        Default::default()
    };

    let max_cols = ss_max.x - ss_min.x;

    // Textured rows take their start and step straight from the exact edge weights, so error does not
    // build up from row to row. Along a span the fixed-point step drifts by at most 0.5/65536 texel per pixel.
    let uv_plane = UvPlane::new(&stepper, &draw.uv, sp_inv_area);

    for ss_y in ss_min.y..ss_max.y {
        if buffer.is_covered(ss_min.x as usize, ss_max.x as usize, ss_y as usize) {
            stepper.row_step();
            if vert_col_vary {
                vert_col_stepper.row_step();
            }
            continue;
        }
        stepper.row_start();
        if vert_col_vary {
            vert_col_stepper.row_start();
        }

        if let Some((start, end)) = calc_row_span(&stepper, max_cols, &step_rcp) {
            let y = ss_y as usize;
            for (ss_start, ss_end) in buffer.uncovered((ss_min.x + start) as usize, (ss_min.x + end) as usize, y) {
                if ss_start >= ss_end {
                    continue;
                }
                let start = ss_start as i64 - ss_min.x;
                if vert_uvs_vary {
                    let tint = if vert_col_vary {
                        let color = vert_col_stepper.attr + vert_col_stepper.step_x * start as f32;
                        Tint::ramp(color, vert_col_stepper.step_x, ss_end - ss_start)
                    } else {
                        Tint::constant(draw.const_vert_color_u8x4)
                    };
                    draw_textured_span(
                        simd_impl,
                        buffer,
                        texture,
                        tint,
                        uv_plane.at(&stepper, start),
                        uv_plane.step_x,
                        ss_start..ss_end,
                        y,
                        alpha_blend,
                    );
                    continue;
                }
                let color_step = vert_col_stepper.step_x;
                let mut color = vert_col_stepper.attr;
                if vert_col_vary {
                    color += color_step * start as f32;
                }
                let dst = buffer.get_mut_span(ss_start, ss_end, y);
                if vert_col_vary && alpha_blend {
                    simd_impl.egui_blend_u8_slice_one_src_tinted_fn(
                        draw.const_tex_color_u8x4,
                        || {
                            let v = vec4_to_u8x4(&color);
                            color += color_step;
                            v
                        },
                        dst,
                    )
                } else if vert_col_vary {
                    for pixel in dst.iter_mut() {
                        *pixel =
                            crate::color::GenericImpl.unorm_mult4x4(vec4_to_u8x4(&color), draw.const_tex_color_u8x4);
                        color += color_step;
                    }
                } else if alpha_blend {
                    simd_impl.egui_blend_u8_slice_one_src(draw.const_tri_color_u8x4, dst)
                } else {
                    dst.fill(draw.const_tri_color_u8x4);
                }
            }
        };

        stepper.row_step();
        if vert_col_vary {
            vert_col_stepper.row_step();
        }
    }
}

/// A triangle's texture coordinates as a plane over the subpixel edge weights.
struct UvPlane {
    uv2: Vec2,
    d02: Vec2,
    d12: Vec2,
    inv_area: f32,
    step_x: Vec2,
}

impl UvPlane {
    fn new(stepper: &SingleStepper, uv: &[Vec2; 3], inv_area: f32) -> Self {
        let d02 = uv[0] - uv[2];
        let d12 = uv[1] - uv[2];
        let sx = |i: usize| stepper.step[i].step.x as f32 * inv_area;
        Self {
            uv2: uv[2],
            d02,
            d12,
            inv_area,
            step_x: d02 * sx(0) + d12 * sx(1),
        }
    }

    /// The coordinate at the pixel `start` columns into the stepper's current row.
    fn at(&self, stepper: &SingleStepper, start: i64) -> Vec2 {
        let w = |i: usize| (stepper.step[i].row + stepper.step[i].step.x * start) as f32 * self.inv_area;
        self.uv2 + self.d02 * w(0) + self.d12 * w(1)
    }
}

impl Tint {
    pub(crate) fn constant(color: [u8; 4]) -> Self {
        Tint::Constant(u32::from_ne_bytes(color))
    }

    /// Starts at `color` (channels in 0..1) and adds `step` per pixel for `n` pixels.
    fn ramp(color: Vec4, step: Vec4, n: usize) -> Self {
        let last = color + step * (n - 1) as f32;
        let (from, to) = (vec4_to_u8x4(&color), vec4_to_u8x4(&last));
        if from == to {
            return Tint::constant(from);
        }
        let fixed = |v: f32| to_fixed(v.clamp(0.0, 1.0) * 255.0);
        let (first, last) = (<[f32; 4]>::from(color).map(fixed), <[f32; 4]>::from(last).map(fixed));
        // Stepping between two in-range ends keeps every pixel in range; the half rounds to nearest.
        let step = core::array::from_fn(|c| (last[c] - first[c]) / (n - 1).max(1) as i32);
        Tint::Ramp(first.map(|v| v + 0x8000), step)
    }
}

impl Tint {
    /// Draws the sample `src` onto `pixel` and moves on to the next pixel's tint.
    #[inline(always)]
    fn apply(&mut self, src: u32, blend: bool, pixel: &mut [u8; 4]) {
        let tint = match self {
            Tint::Constant(tint) => *tint,
            Tint::Ramp(color, _) => u32::from_ne_bytes(color.map(|v| (v >> 16) as u8)),
        };
        *self = self.after(1);
        *pixel = if blend {
            tint_over(src, tint, u32::from_ne_bytes(*pixel))
        } else {
            mul_u8x4(src, tint)
        }
        .to_ne_bytes();
    }
}

/// One row of a textured triangle: bilinear samples of `texture`, stepped in 16.16
/// fixed point from `uv` by `uv_step` per pixel. Matches `EguiTexture::sample_bilinear` for clamped textures.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
pub(crate) fn draw_textured_span(
    simd_impl: impl SelectedImpl,
    buffer: &mut BufferMutRef,
    texture: &EguiTexture,
    mut tint: Tint,
    uv: Vec2,
    uv_step: Vec2,
    xs: core::ops::Range<usize>,
    y: usize,
    alpha_blend: bool,
) {
    // A fully opaque source replaces the destination.
    let blend = alpha_blend && !(texture.opaque && matches!(tint, Tint::Constant(tint) if tint >> 24 == 255));
    let dst = buffer.get_mut_span(xs.start, xs.end, y);
    let n = dst.len();

    let clamped = matches!(texture.options.wrap_mode, egui::TextureWrapMode::ClampToEdge)
        && texture.options.magnification != egui::TextureFilter::Nearest;
    // Fixed point stays inside i32 while the texture coordinates do.
    let limit = 16384.0;
    let sx = uv.x * texture.fsize.x - 0.5;
    let sy = uv.y * texture.fsize.y - 0.5;
    let dsx = uv_step.x * texture.fsize.x;
    let dsy = uv_step.y * texture.fsize.y;
    let last = (n - 1) as f32;
    let in_range = |v: f32, step: f32| v.abs() < limit && (v + step * last).abs() < limit;
    if !clamped || !in_range(sx, dsx) || !in_range(sy, dsy) {
        let mut uv = uv;
        for pixel in dst.iter_mut() {
            tint.apply(u32::from_ne_bytes(texture.sample_bilinear(uv)), blend, pixel);
            uv += uv_step;
        }
        return;
    }

    let mut fx = to_fixed(sx);
    let mut fy = to_fixed(sy);
    let (dfx, dfy) = (to_fixed(dsx), to_fixed(dsy));
    let (wext, hext) = (texture.width_extent, texture.height_extent);
    let width = texture.width;
    let data = texture.data.as_slice();
    let end = |f: i32, df: i32| f as i64 + df as i64 * (n as i64 - 1);
    let range = |f: i32, df: i32| (f.min(end(f, df) as i32) >> 16, (end(f, df).max(f as i64) >> 16));
    let (min_x, max_x) = range(fx, dfx);
    let (min_y, max_y) = range(fy, dfy);
    if min_x >= 0 && max_x < wext as i64 && min_y >= 0 && max_y < hext as i64 {
        // Every four-texel neighborhood is inside the texture: no clamping.
        let row = SampleRow {
            texels: data,
            width,
            start: [fx, fy],
            step: [dfx, dfy],
        };
        // SAFETY: the row's coordinate range was checked against the texture above.
        let done = unsafe { simd_impl.sample_row(&row, tint, blend, dst) };
        tint = tint.after(done);
        fx += dfx * done as i32;
        fy += dfy * done as i32;
        for pixel in &mut dst[done..] {
            let index = (fy >> 16) as usize * width + (fx >> 16) as usize;
            // SAFETY: the row's coordinate range was checked against the texture above.
            let src =
                unsafe { bilinear_texels(data, index, width, ((fx >> 8) & 0xFF) as u32, ((fy >> 8) & 0xFF) as u32) };
            tint.apply(src, blend, pixel);
            fx += dfx;
            fy += dfy;
        }
        return;
    }
    for pixel in dst.iter_mut() {
        let x0 = fx >> 16;
        let y0 = fy >> 16;
        let wx = ((fx >> 8) & 0xFF) as u32;
        let wy = ((fy >> 8) & 0xFF) as u32;
        let x0c = x0.clamp(0, wext) as usize;
        let x1c = (x0 + 1).clamp(0, wext) as usize;
        let row0 = y0.clamp(0, hext) as usize * width;
        let row1 = (y0 + 1).clamp(0, hext) as usize * width;
        let p = |i: usize| u32::from_ne_bytes(data[i]);
        let top = lerp_u8x4(p(row0 + x0c), p(row0 + x1c), wx);
        let bottom = lerp_u8x4(p(row1 + x0c), p(row1 + x1c), wx);
        let src = lerp_u8x4(top, bottom, wy);
        tint.apply(src, blend, pixel);
        fx += dfx;
        fy += dfy;
    }
}

/// A texel coordinate or step in 16.16 fixed point, rounded to the nearest value so a long span
/// drifts by at most half a unit per pixel in the last place.
#[inline(always)]
fn to_fixed(v: f32) -> i32 {
    (v * 65536.0).round() as i32
}

#[cfg(test)]
mod tests {
    use super::to_fixed;

    #[test]
    fn fixed_point_rounds_to_nearest() {
        // 1.7 and -1.7 units of 1/65536 are 1.7 / 65536 in float form.
        assert_eq!(to_fixed(1.7 / 65536.0), 2);
        assert_eq!(to_fixed(-1.7 / 65536.0), -2);
        assert_eq!(to_fixed(0.4 / 65536.0), 0);
        assert_eq!(to_fixed(1.0), 65536);
    }
}
