use constify::constify;
use egui::Vec2;

use crate::{
    BufferMutRef,
    color::{SelectedImpl, vec4_to_u8x4},
    egui_texture::{EguiTexture, bilinear_texels, lerp_u8x4, mul_u8x4},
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

    let mut vert_uv_stepper = if vert_uvs_vary {
        stepper.attr(&draw.uv, sp_inv_area)
    } else {
        Default::default()
    };

    let max_cols = ss_max.x - ss_min.x;

    // Textured rows take their start and step straight from the exact edge weights, so error does not
    // build up from row to row. Along a span the fixed-point step drifts by at most 0.5/65536 texel per pixel.
    let uv_plane = UvPlane::new(&stepper, &draw.uv, sp_inv_area);

    for ss_y in ss_min.y..ss_max.y {
        stepper.row_start();
        if vert_col_vary {
            vert_col_stepper.row_start();
        }
        if vert_uvs_vary {
            vert_uv_stepper.row_start();
        }

        if let Some((start, end)) = calc_row_span(&stepper, max_cols, &step_rcp) {
            if vert_col_vary {
                vert_col_stepper.attr += vert_col_stepper.step_x * start as f32;
            }
            if vert_uvs_vary {
                vert_uv_stepper.attr += vert_uv_stepper.step_x * start as f32;
            }
            let ss_start = (ss_min.x + start) as usize;
            let ss_end = (ss_min.x + end) as usize;

            if vert_uvs_vary && !vert_col_vary {
                draw_textured_span(
                    buffer,
                    texture,
                    draw,
                    uv_plane.at(&stepper, start),
                    uv_plane.step_x,
                    ss_start..ss_end,
                    ss_y as usize,
                    alpha_blend,
                );
            } else if alpha_blend && !vert_uvs_vary {
                let dst = buffer.get_mut_span(ss_start, ss_end, ss_y as usize);
                if vert_col_vary {
                    simd_impl.egui_blend_u8_slice_one_src_tinted_fn(
                        draw.const_tex_color_u8x4,
                        || {
                            let v = vec4_to_u8x4(&vert_col_stepper.attr);
                            vert_col_stepper.col_step();
                            v
                        },
                        dst,
                    )
                } else {
                    simd_impl.egui_blend_u8_slice_one_src(draw.const_tri_color_u8x4, dst)
                }
            } else {
                for ss_x in ss_start..ss_end {
                    let src = if vert_uvs_vary || vert_col_vary {
                        let tex_color = if vert_uvs_vary {
                            texture.sample_bilinear(vert_uv_stepper.attr)
                        } else {
                            draw.const_tex_color_u8x4
                        };
                        let vert_color = if vert_col_vary {
                            vec4_to_u8x4(&vert_col_stepper.attr)
                        } else {
                            draw.const_vert_color_u8x4
                        };
                        crate::color::GenericImpl.unorm_mult4x4(vert_color, tex_color)
                        //^ `simd_impl.unorm_mult4x4` is slower at least in avx2 and sse4.1
                    } else {
                        draw.const_tri_color_u8x4
                    };
                    let pixel = buffer.get_mut(ss_x, ss_y as usize);
                    *pixel = if alpha_blend {
                        simd_impl.egui_blend_u8(src, *pixel)
                    } else {
                        src
                    };
                    if vert_col_vary {
                        vert_col_stepper.col_step();
                    }
                    if vert_uvs_vary {
                        vert_uv_stepper.col_step();
                    }
                }
            }
        };

        stepper.row_step();
        if vert_col_vary {
            vert_col_stepper.row_step();
        }
        if vert_uvs_vary {
            vert_uv_stepper.row_step();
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

/// One row of a textured triangle with a constant tint: bilinear samples of `texture`, stepped in 16.16
/// fixed point from `uv` by `uv_step` per pixel. Matches `EguiTexture::sample_bilinear` for clamped textures.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
pub(crate) fn draw_textured_span(
    buffer: &mut BufferMutRef,
    texture: &EguiTexture,
    draw: &DrawInfo,
    uv: Vec2,
    uv_step: Vec2,
    xs: core::ops::Range<usize>,
    y: usize,
    alpha_blend: bool,
) {
    let tint = draw.const_vert_color_u8x4;
    let white = tint == [255; 4];
    let tint32 = u32::from_ne_bytes(tint);
    // A fully opaque source replaces the destination.
    let blend = alpha_blend && !(texture.opaque && tint[3] == 255);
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
            let src = texture.sample_bilinear(uv);
            let src = if white {
                src
            } else {
                mul_u8x4(tint32, u32::from_ne_bytes(src)).to_ne_bytes()
            };
            *pixel = if blend { blend_over(src, *pixel) } else { src };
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
        for pixel in dst.iter_mut() {
            let index = (fy >> 16) as usize * width + (fx >> 16) as usize;
            // SAFETY: the row's coordinate range was checked against the texture above.
            let mut src =
                unsafe { bilinear_texels(data, index, width, ((fx >> 8) & 0xFF) as u32, ((fy >> 8) & 0xFF) as u32) };
            if !white {
                src = mul_u8x4(tint32, src);
            }
            let src = src.to_ne_bytes();
            *pixel = if blend { blend_over(src, *pixel) } else { src };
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
        let mut src = lerp_u8x4(top, bottom, wy);
        if !white {
            src = mul_u8x4(tint32, src);
        }
        let src = src.to_ne_bytes();
        *pixel = if blend { blend_over(src, *pixel) } else { src };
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

/// Premultiplied source over destination, matching `SelectedImpl::egui_blend_u8`.
#[inline(always)]
fn blend_over(src: [u8; 4], dst: [u8; 4]) -> [u8; 4] {
    crate::color::GenericImpl.egui_blend_u8(src, dst)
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
