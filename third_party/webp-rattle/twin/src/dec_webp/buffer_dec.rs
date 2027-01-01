// Made by twin/make.py from dec_webp/src/buffer_dec.rt, which is the one to edit. Nothing is proved of this copy.
//! `src/dec/buffer_dec.c`: everything about `WebPDecBuffer`, for an RGBA buffer.
//!
//! What differs from the C:
//! - `dec_common`'s `WebPDecBuffer` has no `is_external_memory` and no `private_memory`. Whether
//!   the caller supplied the memory is the argument `is_external_memory` here, and the C's
//!   `private_memory == NULL` is `rgba.is_empty()`. The C's `u.RGBA.size` is `rgba.len()`.
//! - `WebPSafeMalloc` gives memory that is not initialized; here the new buffer is zero.
//! - Not ported: the YUVA buffers, `WebPFlipBuffer` and the options (cropping, scaling, flip) of
//!   `WebPAllocateDecBuffer`, `WebPCopyDecBuffer`, `WebPGrabDecBuffer`, `WebPCopyDecBufferPixels`
//!   and `WebPAvoidSlowMemory` (which is false unless the output is a premultiplied mode in
//!   slow external memory).

use crate::dec_webp::utils::{check_size_arguments_overflow, check_stride};
use crate::dec_common::{VP8StatusCode, WebPCspMode, WebPDecBuffer};

/// `kModeBpp[mode]`: number of bytes per pixel for the different color-spaces. Both modes of
/// `WebPCspMode` have 4.
pub fn k_mode_bpp(mode: WebPCspMode) -> usize {
    match mode {
        WebPCspMode::Rgba => 4,
        WebPCspMode::Bgra => 4,
    }
}

/// `MIN_BUFFER_SIZE(WIDTH, HEIGHT, STRIDE)`: strictly speaking, the very last (or first, if
/// flipped) row doesn't require padding. Here `stride` is not negative, and `height` is not 0.
pub fn min_buffer_size(width: u64, height: usize, stride: usize) -> u64 {
    (stride as u64) * ((height - 1) as u64) + width
}

/// `CheckDecBuffer`, the RGB checks. `IsValidColorspace(mode)` holds of every `WebPCspMode`, and
/// `buf->rgba != NULL` holds of every `Vec`.
pub fn check_dec_buffer(buffer: &WebPDecBuffer) -> VP8StatusCode {
    let mut ok = true;
    let mode = buffer.colorspace;
    let width = buffer.width;
    let height = buffer.height;
    {
        // RGB checks
        let size = min_buffer_size((width as u64) * (k_mode_bpp(mode) as u64), height, buffer.stride);
        ok &= size <= (buffer.rgba.len() as u64);
        ok &= check_stride(buffer.stride, k_mode_bpp(mode), width);
    }
    if ok {
        VP8StatusCode::Ok
    } else {
        VP8StatusCode::InvalidParam
    }
}

/// `AllocateBuffer`.
pub fn allocate_buffer(buffer: &mut WebPDecBuffer, is_external_memory: bool) -> VP8StatusCode {
    let w = buffer.width;
    let h = buffer.height;
    let mode = buffer.colorspace;

    if w == 0 || h == 0 {
        return VP8StatusCode::InvalidParam;
    }

    if !is_external_memory {
        // Any previous internal allocation is dropped, so that a reused WebPDecBuffer is always
        // reinitialized for the current dimensions.
        if (w as u64) * (k_mode_bpp(mode) as u64) >= 2147483648 {
            return VP8StatusCode::InvalidParam;
        }
        let stride = w * k_mode_bpp(mode);
        let size = (stride as u64) * (h as u64);
        let total_size = size;

        // output = WebPSafeMalloc(total_size, sizeof(*output))
        if !check_size_arguments_overflow(total_size, 1) {
            return VP8StatusCode::OutOfMemory;
        }
        // RGBA initialization
        buffer.rgba = vec![0u8; total_size as usize];
        buffer.stride = stride;
    }
    check_dec_buffer(buffer)
}

/// `WebPAllocateDecBuffer`, without options: prepares `buffer` with the requested initial
/// dimensions `width` and `height`. If no external storage is supplied, initializes `buffer` by
/// allocating output memory and setting up the stride information. Validates the parameters.
/// Returns an error code in case of problem (no memory, or invalid stride / size / dimension).
pub fn webp_allocate_dec_buffer(
    width: usize,
    height: usize,
    buffer: &mut WebPDecBuffer,
    is_external_memory: bool,
) -> VP8StatusCode {
    if width == 0 || height == 0 {
        return VP8StatusCode::InvalidParam;
    }
    // (the options would apply cropping and scaling to the dimensions here)
    buffer.width = width;
    buffer.height = height;

    // Then, allocate buffer for real.
    // (and the stride trick if a vertical flip was asked for)
    allocate_buffer(buffer, is_external_memory)
}

/// `WebPFreeDecBuffer`: frees the memory of `buffer` unless the caller supplied it. The C leaves
/// the other fields as they are, with `u.RGBA.rgba` dangling.
pub fn webp_free_dec_buffer(buffer: &mut WebPDecBuffer, is_external_memory: bool) {
    if !is_external_memory {
        buffer.rgba = Vec::new();
    }
}
