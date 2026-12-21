use alloc::vec::Vec;
use egui::{Color32, TextureFilter, TextureOptions, Vec2, vec2};

use crate::{
    ColorFieldOrder,
    color::{swizzle_rgba_bgra, u8x4_to_vec4, unorm_mult, vec4_to_u8x4},
};

pub struct EguiTexture {
    pub data: Vec<[u8; 4]>,
    // Common case: The default egui texture has the top-left corner pixel fully white.
    // https://github.com/emilk/egui/blob/c97c065a575ec6e657bb42872890a00d0fb391c1/crates/epaint/src/lib.rs#L92
    pub uv_zero_val: [u8; 4],
    /// width - 1
    pub width_extent: i32,
    /// height - 1
    pub height_extent: i32,
    pub width: usize,
    #[allow(dead_code)]
    pub height: usize,
    pub fsize: Vec2,
    pub options: TextureOptions,
    /// Every texel has alpha 255.
    pub opaque: bool,
}

impl EguiTexture {
    pub fn new(
        field_order: ColorFieldOrder,
        options: TextureOptions,
        size: [usize; 2],
        pixels: &[Color32],
    ) -> EguiTexture {
        let data = pixels
            .iter()
            .map(|p| match field_order {
                ColorFieldOrder::Rgba => p.to_array(),
                ColorFieldOrder::Bgra => swizzle_rgba_bgra(p.to_array()),
            })
            .collect::<Vec<_>>();
        let uv_zero_val = data[0];
        let opaque = data.iter().all(|p| p[3] == 255);
        EguiTexture {
            data,
            width_extent: size[0] as i32 - 1,
            height_extent: size[1] as i32 - 1,
            width: size[0],
            height: size[1],
            fsize: vec2(size[0] as f32, size[1] as f32),
            options,
            uv_zero_val,
            opaque,
        }
    }

    #[allow(dead_code)]
    pub fn sample_nearest(&self, uv: Vec2) -> [u8; 4] {
        let ss_x = ((uv.x * self.fsize.x) as i32).max(0).min(self.width_extent);
        let ss_y = ((uv.y * self.fsize.y) as i32).max(0).min(self.height_extent);
        self.data[ss_x as usize + ss_y as usize * self.width]
    }

    /// Bilinear sample at `uv`. Clamped textures take an all-integer path; the other wrap modes take
    /// `sample_bilinear_general`.
    #[inline(always)]
    pub fn sample_bilinear(&self, uv: Vec2) -> [u8; 4] {
        if uv == Vec2::ZERO {
            return self.uv_zero_val;
        }
        if !matches!(self.options.wrap_mode, egui::TextureWrapMode::ClampToEdge) {
            return self.sample_bilinear_general(uv);
        }

        let sx = uv.x * self.fsize.x - 0.5;
        let sy = uv.y * self.fsize.y - 0.5;
        let x0 = floor_i32(sx);
        let y0 = floor_i32(sy);
        // 8-bit weights; 0 selects the first pixel exactly.
        let fx = ((sx - x0 as f32) * 256.0) as u32;
        let fy = ((sy - y0 as f32) * 256.0) as u32;

        let x0c = x0.clamp(0, self.width_extent) as usize;
        let y0c = y0.clamp(0, self.height_extent) as usize;
        let c00 = self.data[x0c + y0c * self.width];
        if self.options.magnification == TextureFilter::Nearest || (fx == 0 && fy == 0) {
            return c00;
        }
        let x1c = (x0 + 1).clamp(0, self.width_extent) as usize;
        let y1c = (y0 + 1).clamp(0, self.height_extent) as usize;
        let c10 = self.data[x1c + y0c * self.width];
        let c01 = self.data[x0c + y1c * self.width];
        let c11 = self.data[x1c + y1c * self.width];

        let top = lerp_u8x4(u32::from_ne_bytes(c00), u32::from_ne_bytes(c10), fx);
        let bottom = lerp_u8x4(u32::from_ne_bytes(c01), u32::from_ne_bytes(c11), fx);
        lerp_u8x4(top, bottom, fy).to_ne_bytes()
    }

    pub fn sample_bilinear_general(&self, uv: Vec2) -> [u8; 4] {
        if uv == Vec2::ZERO {
            return self.uv_zero_val;
        }

        let w = self.fsize.x;
        let h = self.fsize.y;

        #[inline(always)]
        fn mirror(v: f32) -> f32 {
            ((v * 0.5 + 0.5).fract() - 0.5) * 2.0
        }

        let uv = match self.options.wrap_mode {
            egui::TextureWrapMode::ClampToEdge => uv,
            egui::TextureWrapMode::Repeat => vec2(uv.x.fract(), uv.y.fract()),
            egui::TextureWrapMode::MirroredRepeat => vec2(mirror(uv.x), mirror(uv.y)),
        };

        let sx = uv.x * w - 0.5;
        let sy = uv.y * h - 0.5;

        let x0 = sx.floor() as i32;
        let y0 = sy.floor() as i32;
        let x1 = x0 + 1;
        let y1 = y0 + 1;

        let fx = sx - x0 as f32;
        let fy = sy - y0 as f32;

        let x0c = x0.max(0).min(self.width_extent);
        let y0c = y0.max(0).min(self.height_extent);
        let x1c = x1.max(0).min(self.width_extent);
        let y1c = y1.max(0).min(self.height_extent);

        let c00 = self.data[(x0c as usize) + (y0c as usize) * self.width];

        if self.options.magnification == TextureFilter::Nearest || (fx == 0.0 && fy == 0.0) {
            // if these are 0 the px at 0,0 will have full influence. Equivalent to nearest sampling.
            return c00;
        }

        let c10 = self.data[(x1c as usize) + (y0c as usize) * self.width];
        let c01 = self.data[(x0c as usize) + (y1c as usize) * self.width];
        let c11 = self.data[(x1c as usize) + (y1c as usize) * self.width];

        let v00 = u8x4_to_vec4(&c00);
        let v10 = u8x4_to_vec4(&c10);
        let v01 = u8x4_to_vec4(&c01);
        let v11 = u8x4_to_vec4(&c11);

        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;

        vec4_to_u8x4(&(v00 * w00 + v01 * w01 + v10 * w10 + v11 * w11))
    }
}

/// `floor` as an integer without a libm call. Exact for |v| below 2^23.
#[inline(always)]
pub(crate) fn floor_i32(v: f32) -> i32 {
    let t = v as i32;
    t - (v < t as f32) as i32
}

/// Per-channel `a + (b - a) * w / 256` for four packed 8-bit channels, `w` in 0..256.
/// Even and odd channels sit in separate 16-bit lanes so the products cannot spill.
#[inline(always)]
pub(crate) fn lerp_u8x4(a: u32, b: u32, w: u32) -> u32 {
    const EVEN: u32 = 0x00FF_00FF;
    let inv = 256 - w;
    const HALF: u32 = 0x0080_0080;
    let even = ((a & EVEN) * inv + (b & EVEN) * w + HALF) >> 8;
    let odd = ((a >> 8) & EVEN) * inv + ((b >> 8) & EVEN) * w + HALF;
    (even & EVEN) | (odd & !EVEN)
}

/// Each channel of `a` times `s / 255`, rounded like `unorm_mult`. The scalar `s` is the only multiplier a
/// packed product keeps apart per channel.
#[inline(always)]
fn scale_u8x4(a: u32, s: u32) -> u32 {
    const EVEN: u32 = 0x00FF_00FF;
    const HALF: u32 = 0x0080_0080;
    let mut even = (a & EVEN) * s + HALF;
    even += (even >> 8) & EVEN;
    let mut odd = ((a >> 8) & EVEN) * s + HALF;
    odd += (odd >> 8) & EVEN;
    ((even >> 8) & EVEN) | (odd & !EVEN)
}

/// Per-channel `a * b / 255` (rounded) for two packed RGBA values, equal to `unorm_mult` on each channel.
/// `b` with equal color channels takes the packed route.
#[inline(always)]
pub(crate) fn mul_u8x4(a: u32, b: u32) -> u32 {
    let [b0, b1, b2, b3] = b.to_ne_bytes().map(u32::from);
    if b0 == b1 && b1 == b2 {
        let scaled = scale_u8x4(a, b0);
        let alpha = unorm_mult(a >> 24, b3) << 24;
        return (scaled & 0x00FF_FFFF) | alpha;
    }
    let ch = |shift: u32, m: u32| unorm_mult((a >> shift) & 0xFF, m) << shift;
    ch(0, b0) | ch(8, b1) | ch(16, b2) | ch(24, b3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channels(v: u32) -> [u32; 4] {
        v.to_ne_bytes().map(u32::from)
    }

    /// Spread of values covering edges and mid-range, packed into four channels each.
    fn samples() -> Vec<u32> {
        let vals = [0u32, 1, 2, 63, 64, 127, 128, 129, 200, 253, 254, 255];
        let mut out = Vec::new();
        for &a in &vals {
            for &b in &vals {
                out.push(u32::from_ne_bytes([
                    a as u8,
                    b as u8,
                    (a ^ b) as u8,
                    (a + b) as u8 & 0xFF,
                ]));
            }
        }
        out
    }

    #[test]
    fn packed_multiply_matches_per_channel_unorm_mult() {
        for &a in &samples() {
            for &b in &samples() {
                let got = channels(mul_u8x4(a, b));
                let want = [0, 1, 2, 3].map(|i| unorm_mult(channels(a)[i], channels(b)[i]));
                assert_eq!(got, want, "a={a:08x} b={b:08x}");
            }
        }
    }

    #[test]
    fn packed_lerp_is_exact_at_the_ends_and_within_one_of_the_ideal_between() {
        for &a in &samples() {
            for &b in &samples() {
                assert_eq!(lerp_u8x4(a, b, 0), a);
                for w in [1u32, 64, 128, 200, 255] {
                    let got = channels(lerp_u8x4(a, b, w));
                    for c in 0..4 {
                        let ideal = (channels(a)[c] * (256 - w) + channels(b)[c] * w) as f32 / 256.0;
                        assert!(
                            (got[c] as f32 - ideal).abs() <= 0.5 + 1e-3,
                            "c{c} a={a:08x} b={b:08x} w={w}"
                        );
                    }
                }
            }
        }
    }
}
