// Made by twin/make.py from dsp_yuv/src/alpha_processing.rt, which is the one to edit. Nothing is proved of this copy.
//! `src/dsp/alpha_processing.c`: utilities for processing the transparent channel.
//!
//! Ported: `DispatchAlpha_C`, which `EmitAlphaRGB` of `io_dec.c` calls as `WebPDispatchAlpha`.
//! Nothing else of this file is reached by the `MODE_RGBA` output or by `anim_decode.c`.
//!
//! Not ported: `DispatchAlphaToGreen_C` and `ExtractAlpha_C` (encoder), `ExtractGreen_C` (the
//! alpha decoder; the crate `dec_vp8l` has it), premultiplication (`WebPMultARGBRow_C`,
//! `WebPMultRow_C`, `WebPMultARGBRows`, `WebPMultRows`, `ApplyAlphaMultiply_C`,
//! `ApplyAlphaMultiply4444_C`). `MODE_RGBA` is not a premultiplied mode
//! (`WebPIsPremultipliedMode`), so `EmitAlphaRGB` never calls `WebPApplyAlphaMultiply`, and
//! `WebPAnimDecoder` blends with its own functions. Also not ported: `HasAlpha8b_C`,
//! `HasAlpha32b_C`, `AlphaReplace_C`, `PackRGB_C` (encoder).

/// `DispatchAlpha_C`: copies `width` x `height` alpha values to every fourth byte of `dst`.
/// Returns true if some alpha value is not 0xff. The C's `dst` is `dst[dst_pos..]` here.
pub fn dispatch_alpha(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u8],
    dst_pos: usize,
    dst_stride: usize,
) -> bool {
    let mut alpha_mask: u32 = 0xff;
    let mut a = 0;
    let mut d = dst_pos;
    let mut j = 0;
    'rows: while j < height {
        let mut i = 0;
        'row: while i < width {
            let alpha_value = alpha[a + i] as u32;
            dst[d + 4 * i] = alpha_value as u8;
            alpha_mask &= alpha_value;
            i += 1;
        }
        a += alpha_stride;
        d += dst_stride;
        j += 1;
    }
    alpha_mask != 0xff
}
