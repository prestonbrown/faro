#![allow(unsafe_code)]

use core::ptr::write_unaligned;
use core::{arch::x86_64::*, ptr::read_unaligned};

use crate::color::sse41::Sse41Impl;
use crate::color::{GenericImpl, SampleRow, SelectedImpl, Tint};

type U8x4x4 = __m128i;
type U16x4x2 = __m128i;
type U16x4x4 = __m256i;

#[derive(Clone, Copy)]
pub(crate) struct Avx2Impl {
    sse41: Sse41Impl,
}

impl Avx2Impl {
    /// `std::arch::is_x86_feature_detected!("avx2")` MUST be true
    /// `std::arch::is_x86_feature_detected!("sse4.1")` MUST be true
    pub(crate) const unsafe fn new() -> Self {
        Self {
            sse41: unsafe { Sse41Impl::new() },
        }
    }
}

impl Avx2Impl {
    #[inline]
    #[target_feature(enable = "avx2")]
    fn dispatch_avx2<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }

    /// Two pixels per step: each 128-bit half of a register holds one pixel's 2x2 texels in 16-bit lanes.
    ///
    /// # Safety
    /// See `SelectedImpl::sample_row`.
    #[target_feature(enable = "avx2")]
    unsafe fn sample_row_avx2<const BLEND: bool>(self, row: &SampleRow, tint: Tint, dst: &mut [[u8; 4]]) -> usize {
        /// The same value in four 16-bit lanes.
        const EACH: i64 = 0x0001_0001_0001_0001;
        let half = _mm256_set1_epi16(128);
        // a * b / 255, rounded.
        let mul = |a: __m256i, b: __m256i| {
            let v = _mm256_add_epi16(_mm256_mullo_epi16(a, b), half);
            _mm256_srli_epi16::<8>(_mm256_add_epi16(v, _mm256_srli_epi16::<8>(v)))
        };
        let (mut color, color_step) = match tint {
            Tint::Constant(tint) => {
                let channels = tint.to_ne_bytes().map(|c| (c as i32) << 16);
                (channels, [0; 4])
            }
            Tint::Ramp(color, step) => (color, step),
        };
        let load4 = |v: &[i32; 4]| unsafe { _mm_loadu_si128(v.as_ptr().cast()) };
        let first = load4(&color);
        for (v, s) in color.iter_mut().zip(color_step) {
            *v += s;
        }
        let mut tints = _mm256_set_m128i(load4(&color), first);
        let one_step = load4(&color_step);
        let tint_step = _mm256_slli_epi32::<1>(_mm256_set_m128i(one_step, one_step));

        let ptr = row.texels.as_ptr();
        let [mut x, mut y] = row.start;
        let [dx, dy] = row.step;
        let pairs = dst.len() / 2;
        for pair in 0..pairs {
            let (x1, y1) = (x + dx, y + dy);
            let texel = |x: i32, y: i32| (y >> 16) as usize * row.width + (x >> 16) as usize;
            let (a, b) = (texel(x, y), texel(x1, y1));
            // SAFETY: the caller guarantees that both 2x2 neighborhoods are inside the texture.
            let texels = |offset: usize| unsafe {
                _mm256_cvtepu8_epi16(_mm_unpacklo_epi64(
                    _mm_loadl_epi64(ptr.add(a + offset).cast()),
                    _mm_loadl_epi64(ptr.add(b + offset).cast()),
                ))
            };
            let weight = |v: i32| ((v >> 8) & 0xFF) as i64;
            let (wxa, wxb) = (weight(x), weight(x1));
            let across = _mm256_set_epi64x(wxb * EACH, (256 - wxb) * EACH, wxa * EACH, (256 - wxa) * EACH);
            let fold = |v: __m256i| {
                let v = _mm256_mullo_epi16(v, across);
                _mm256_srli_epi16::<8>(_mm256_add_epi16(_mm256_add_epi16(v, _mm256_srli_si256::<8>(v)), half))
            };
            let (top, bottom) = (fold(texels(0)), fold(texels(row.width)));
            let (wya, wyb) = (weight(y), weight(y1));
            let down = _mm256_set_epi64x(0, wyb * EACH, 0, wya * EACH);
            let up = _mm256_set_epi64x(0, (256 - wyb) * EACH, 0, (256 - wya) * EACH);
            let mut src = _mm256_srli_epi16::<8>(_mm256_add_epi16(
                _mm256_add_epi16(_mm256_mullo_epi16(top, up), _mm256_mullo_epi16(bottom, down)),
                half,
            ));
            let tint = _mm256_srli_epi32::<16>(tints);
            src = mul(src, _mm256_packus_epi32(tint, tint));
            tints = _mm256_add_epi32(tints, tint_step);

            // SAFETY: `pair` stays below half the length of `dst`.
            let out = unsafe { dst.as_mut_ptr().add(pair * 2) }.cast::<__m128i>();
            if BLEND {
                let alpha = _mm256_shufflelo_epi16::<0b11_11_11_11>(src);
                let under = unsafe { _mm256_cvtepu8_epi16(_mm_loadl_epi64(out)) };
                let under = _mm256_permute4x64_epi64::<0b01_01_00_00>(under);
                src = _mm256_add_epi16(src, mul(under, _mm256_sub_epi16(_mm256_set1_epi16(255), alpha)));
            }
            let bytes = _mm256_packus_epi16(src, src);
            let both = _mm_unpacklo_epi32(_mm256_castsi256_si128(bytes), _mm256_extracti128_si256::<1>(bytes));
            unsafe { _mm_storel_epi64(out, both) };
            x = x1 + dx;
            y = y1 + dy;
        }
        pairs * 2
    }

    // https://www.lgfae.com/posts/2025-09-01-AlphaBlendWithSIMD.html
    /// dst[i] = blend(src[i], dst[i]) // As unorm
    /// blend fn is (ONE, ONE_MINUS_SRC_ALPHA)
    #[target_feature(enable = "avx2")]
    fn egui_blend_u8_slice_avx2(self, src: &[[u8; 4]], dst: &mut [[u8; 4]]) {
        assert_eq!(src.len(), dst.len());

        let n = dst.len();
        if n == 0 {
            return;
        }

        let mut i = 0;
        while i + 3 < n {
            // Load 4 src pixels
            let src_ptr = unsafe { src.as_ptr().add(i) }.cast::<__m128i>();
            let src8: U8x4x4 = unsafe { read_unaligned(src_ptr) };
            let src16: U16x4x4 = x8_zeroextend16(src8);

            // Load 4 dst pixels
            let dst_ptr = unsafe { dst.as_mut_ptr().add(i) }.cast::<__m128i>();
            let dst8: U8x4x4 = unsafe { read_unaligned(dst_ptr) };
            let dst16: U16x4x4 = x8_zeroextend16(dst8);

            let dst8: U8x4x4 = egui_blend_4_u16x4(src8, src16, dst16);

            unsafe { write_unaligned(dst_ptr, dst8) };
            i += 4;
        }

        while i < n {
            dst[i] = self.egui_blend_u8(src[i], dst[i]);
            i += 1;
        }
    }

    // https://www.lgfae.com/posts/2025-09-01-AlphaBlendWithSIMD.html
    /// dst[i] = blend(src[i], dst[i]) // As unorm
    /// blend fn is (ONE, ONE_MINUS_SRC_ALPHA)
    #[target_feature(enable = "avx2")]
    fn egui_blend_u8_slice_one_src_tinted_fn_avx2(
        self,
        src: [u8; 4],
        mut tint_fn: impl FnMut() -> [u8; 4],
        dst: &mut [[u8; 4]],
    ) {
        let n = dst.len();
        if n == 0 {
            return;
        }

        let src8 = _mm_set1_epi32(i32::from_le_bytes(src));
        let src16 = x8_zeroextend16(src8);

        let mut i = 0usize;
        while i + 3 < n {
            // Load 4 tint values
            let tint_a = i32::from_le_bytes(tint_fn());
            let tint_b = i32::from_le_bytes(tint_fn());
            let tint_c = i32::from_le_bytes(tint_fn());
            let tint_d = i32::from_le_bytes(tint_fn());
            let tint8: U8x4x4 = _mm_set_epi32(tint_d, tint_c, tint_b, tint_a);
            let tint16: U16x4x4 = x8_zeroextend16(tint8);

            // Load 4 dst pixels
            let dst_ptr = unsafe { dst.as_mut_ptr().add(i) }.cast::<__m128i>();
            let dst8: U8x4x4 = unsafe { read_unaligned(dst_ptr) };
            let dst16 = x8_zeroextend16(dst8);

            // src_tinted = (src16 * vert16 + 128) * 257 >> 16  (rounded /255)
            let src_tinted16 = x16_div_255_approx(a16_times_b16_plus_128(src16, tint16));
            let src_tinted8 = x16_pack8(src_tinted16);

            let dst8 = egui_blend_4_u16x4(src_tinted8, src_tinted16, dst16);

            unsafe { write_unaligned(dst_ptr, dst8) };
            i += 4;
        }

        // Tail: handle the last pixels (if any) in scalar
        while i < n {
            dst[i] = self.egui_blend_u8(self.unorm_mult4x4(src, tint_fn()), dst[i]);
            i += 1;
        }
    }

    #[target_feature(enable = "avx2")]
    fn egui_blend_u8_slice_tinted_avx2(self, src: &[[u8; 4]], tint: [u8; 4], dst: &mut [[u8; 4]]) {
        assert_eq!(src.len(), dst.len());
        let n = dst.len();
        if n == 0 {
            return;
        }

        let tint8: U8x4x4 = _mm_set1_epi32(i32::from_le_bytes(tint));
        let tint16: U16x4x4 = x8_zeroextend16(tint8);

        let mut i = 0usize;
        while i + 3 < n {
            // Load 4 src pixels
            let src = unsafe { src.as_ptr().add(i) }.cast::<__m128i>();
            let src8 = unsafe { read_unaligned(src) };
            let src16 = x8_zeroextend16(src8);

            // Load 4 dst pixels
            let dst = unsafe { dst.as_mut_ptr().add(i) }.cast::<__m128i>();
            let dst8 = unsafe { read_unaligned(dst) };
            let dst16 = x8_zeroextend16(dst8);

            // src_tinted = (src16 * vert16 + 128) * 257 >> 16  (rounded /255)
            let src_tinted16 = x16_div_255_approx(a16_times_b16_plus_128(src16, tint16));
            let src_tinted8 = x16_pack8(src_tinted16);

            let dst8 = egui_blend_4_u16x4(src_tinted8, src_tinted16, dst16);

            unsafe { write_unaligned(dst, dst8) };
            i += 4;
        }

        // Tail: handle the last pixels (if any) in scalar
        while i < n {
            dst[i] = self.egui_blend_u8(self.unorm_mult4x4(src[i], tint), dst[i]);
            i += 1;
        }
    }

    #[target_feature(enable = "avx2")]
    fn egui_blend_u8_slice_one_src_avx2(self, src: [u8; 4], dst: &mut [[u8; 4]]) {
        let n = dst.len();
        if n == 0 {
            return;
        }

        let a = src[3];

        let alpha = src[3] as i32;
        let alpha_compl = 0xFF ^ alpha;

        // (255 - a) in all u16 lanes
        let alpha_compl16 = _mm256_set1_epi16(alpha_compl as i16);

        let mut i = 0;
        if a == 0 {
            // Only need to saturating_add src to dst. We can do 8 at a time in this case.
            let src8 = _mm256_set1_epi32(i32::from_le_bytes(src));
            while i + 7 < n {
                let dst_ptr = unsafe { dst.as_mut_ptr().add(i) }.cast::<__m256i>();
                let dst8 = unsafe { read_unaligned(dst_ptr) };
                let dst8 = _mm256_adds_epu8(dst8, src8);
                unsafe { write_unaligned(dst_ptr, dst8) };
                i += 8;
            }
        } else {
            let src8 = _mm_set1_epi32(i32::from_le_bytes(src));
            while i + 3 < n {
                // Load 4 dst pixels
                let dst_ptr = unsafe { dst.as_mut_ptr().add(i) }.cast::<__m128i>();
                let dst8: U8x4x4 = unsafe { read_unaligned(dst_ptr) };
                let dst16 = x8_zeroextend16(dst8);

                // dst * alpha_compl + 0x0080008000800080
                let res16 = a16_times_b16_plus_128(dst16, alpha_compl16);
                let res16 = x16_div_255_approx(res16);
                let dst8 = x16_pack8(res16);

                // dst.saturating_add(src)
                let dst8 = a8_saturatingadd_b8(dst8, src8);

                unsafe { write_unaligned(dst_ptr, dst8) };
                i += 4;
            }
        }

        while i < n {
            dst[i] = self.egui_blend_u8(src, dst[i]);
            i += 1;
        }
    }
}

impl SelectedImpl for Avx2Impl {
    #[inline(always)]
    unsafe fn sample_row(self, row: &SampleRow, tint: Tint, blend: bool, dst: &mut [[u8; 4]]) -> usize {
        // SAFETY: an `Avx2Impl` exists only where avx2 does; the positions are the caller's promise.
        unsafe {
            if blend {
                self.sample_row_avx2::<true>(row, tint, dst)
            } else {
                self.sample_row_avx2::<false>(row, tint, dst)
            }
        }
    }

    #[inline]
    fn dispatch<R>(self, f: impl FnOnce(Self) -> R) -> R {
        unsafe { self.dispatch_avx2(f) }
    }

    #[inline]
    fn egui_blend_u8_slice(self, src: &[[u8; 4]], dst: &mut [[u8; 4]]) {
        unsafe { self.egui_blend_u8_slice_avx2(src, dst) }
    }

    #[inline]
    fn egui_blend_u8_slice_one_src_tinted_fn(
        self,
        src: [u8; 4],
        tint_fn: impl FnMut() -> [u8; 4],
        dst: &mut [[u8; 4]],
    ) {
        unsafe { self.egui_blend_u8_slice_one_src_tinted_fn_avx2(src, tint_fn, dst) }
    }

    #[inline]
    fn egui_blend_u8_slice_tinted(self, src: &[[u8; 4]], tint: [u8; 4], dst: &mut [[u8; 4]]) {
        unsafe { self.egui_blend_u8_slice_tinted_avx2(src, tint, dst) }
    }

    #[inline]
    fn egui_blend_u8_slice_one_src(self, src: [u8; 4], dst: &mut [[u8; 4]]) {
        unsafe { self.egui_blend_u8_slice_one_src_avx2(src, dst) }
    }

    #[inline]
    fn egui_blend_u8(self, src: [u8; 4], dst: [u8; 4]) -> [u8; 4] {
        self.sse41.egui_blend_u8(src, dst)
    }

    #[inline]
    fn unorm_mult4x4(self, a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
        GenericImpl.unorm_mult4x4(a, b)
    }
}

/// src_u8x4x4 should have four 8 bit per channel rgba samples stored in the low bits
/// src_u16x4x4 should have four 16 bit per channel rgba samples
/// dst_u16x4x4 should have four 16 bit per channel rgba samples
#[inline]
#[target_feature(enable = "avx2")]
fn egui_blend_4_u16x4(src8: __m128i, src16: __m256i, dst16: __m256i) -> __m128i {
    let ones_u16x4x4 = _mm256_set1_epi16(0x00FF);

    // Broadcast alpha within each pixel's 4 lanes
    let a_broadcast_lo = _mm256_shufflelo_epi16(src16, 0b11111111);
    let a_broadcast = _mm256_shufflehi_epi16(a_broadcast_lo, 0b11111111);

    // simd_alpha_compl = 255 - A for each lane, per pixel
    let simd_alpha_compl = _mm256_xor_si256(ones_u16x4x4, a_broadcast);

    // dst * alpha_compl + 0x0080008000800080
    let res16 = a16_times_b16_plus_128(dst16, simd_alpha_compl);
    let res16 = x16_div_255_approx(res16);
    let dst8 = x16_pack8(res16);

    a8_saturatingadd_b8(dst8, src8)
}

/// a.saturating_add(b)
#[inline]
#[target_feature(enable = "avx2")]
fn a8_saturatingadd_b8(a: U8x4x4, b: U8x4x4) -> U8x4x4 {
    _mm_adds_epu8(a, b)
}

/// x as u16
#[inline]
#[target_feature(enable = "avx2")]
fn x8_zeroextend16(x: U8x4x4) -> U16x4x4 {
    _mm256_cvtepu8_epi16(x)
}

/// a + b + 128
#[inline]
#[target_feature(enable = "avx2")]
fn a16_times_b16_plus_128(a: U16x4x4, b: U16x4x4) -> U16x4x4 {
    let mul = _mm256_mullo_epi16(a, b);
    _mm256_add_epi16(mul, _mm256_set1_epi16(128))
}

/// Fast approximation of x / 255
/// ((x >> 8) + x) >> x
#[inline]
#[target_feature(enable = "avx2")]
fn x16_div_255_approx(x: U16x4x4) -> U16x4x4 {
    // This mulhi is equivalent to the ((x >> 8) + x) >> 8 operation
    //                              1           256     1            257
    // ((x >> 8) + x) >> 8 = (x + x---)/256 = (x--- + x---)/256 = (x-----) = x*257 >> 16
    //                             256          256    256          65536
    _mm256_mulhi_epu16(x, _mm256_set1_epi16(257))
}

// Converts packed 16-bit integers from `x` to packed 8-bit integers using unsigned saturation.
#[inline]
#[target_feature(enable = "avx2")]
fn x16_pack8(x: U16x4x4) -> U8x4x4 {
    let hi: U16x4x2 = _mm256_extracti128_si256(x, 1);
    let lo: U16x4x2 = _mm256_castsi256_si128(x);
    _mm_packus_epi16(lo, hi)
}
