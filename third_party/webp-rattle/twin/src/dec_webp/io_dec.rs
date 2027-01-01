// Made by twin/make.py from dec_webp/src/io_dec.rt, which is the one to edit. Nothing is proved of this copy.
//! `src/dec/io_dec.c`: functions for sample output, for `MODE_RGBA`.
//!
//! The C plugs `CustomSetup`, `CustomPut` and `CustomTeardown` into a `VP8Io` as function
//! pointers, with the `WebPDecParams` as `io->opaque` (`WebPInitCustomIo`). Here they are the
//! implementation of `crate::dec_common::VP8IoHooks` for `WebPDecParams`, and the lossy decoder takes
//! the `WebPDecParams` as its hooks.
//!
//! What differs from the C:
//! - The rows that `put` gets (`io->y`, `io->u`, `io->v`, `io->a`) are arguments, since
//!   `crate::dec_common::VP8Io` holds no pointers.
//! - `io->a` here is a slice that starts at the first alpha row of the call, so
//!   `emit_alpha_rgb` cannot step back one row in the alpha plane as `GetAlphaSourceRow` of the
//!   C does. It keeps that row from the call before in `WebPDecParams::tmp_a`.
//! - `p->emit` and `p->emit_alpha` are enums, called by a `match`.
//! - A pointer into the output buffer is an offset in `p.output.rgba`.
//!
//! Not ported: `EmitYUV`, `EmitAlphaYUV`, `EmitAlphaRGBA4444`, and everything about rescaling
//! (`Rescale`, `EmitRescaledYUV`, `EmitRescaledAlphaYUV`, `InitYUVRescaler`, `ExportRGB`,
//! `EmitRescaledRGB`, `ExportAlpha`, `ExportAlphaRGBA4444`, `EmitRescaledAlphaRGB`,
//! `InitRGBRescaler`). `EmitSampledRGB` is ported, but no decoder reaches it: `CustomSetup`
//! chooses it only if `io->fancy_upsampling` is off, and `webp_io_init_from_options` turns it
//! on. (The test program reaches it: `webp_cli yuv2rgba .. nofancy`.)

use crate::dec_webp::webp_dec::WebPDecParams;
use crate::dec_common::{webp_io_init_from_options, VP8Io, VP8IoHooks, VP8StatusCode};
use crate::dsp_yuv::alpha_processing::dispatch_alpha;
use crate::dsp_yuv::upsampling::upsample_rgba_line_pair;
use crate::dsp_yuv::yuv::webp_sampler_process_plane;

/// `OutputFunc` of webpi_dec.h, the type of `p->emit`: a pointer to `EmitSampledRGB` or to
/// `EmitFancyRGB`, or NULL.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OutputFunc {
    Null,
    EmitSampledRgb,
    EmitFancyRgb,
}

/// `OutputAlphaFunc` of webpi_dec.h, the type of `p->emit_alpha`: a pointer to `EmitAlphaRGB`,
/// or NULL.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OutputAlphaFunc {
    Null,
    EmitAlphaRgb,
}

//------------------------------------------------------------------------------
// Main YUV<->RGB conversion functions

/// `EmitSampledRGB`: point-sampling U/V sampler. `WebPSamplers[output->colorspace]` is
/// `YuvToRgbaRow`.
pub fn emit_sampled_rgb(io: &VP8Io, p: &mut WebPDecParams, y: &[u8], u: &[u8], v: &[u8]) -> usize {
    let stride = p.output.stride;
    let dst = io.mb_y * stride;
    webp_sampler_process_plane(y, io.y_stride, u, v, io.uv_stride, &mut p.output.rgba, dst, stride, io.mb_w, io.mb_h);
    io.mb_h
}

//------------------------------------------------------------------------------
// Fancy upsampling

/// `EmitFancyRGB`. `WebPUpsamplers[p->output->colorspace]` is `UpsampleRgbaLinePair_C`.
/// The C's pointers `cur_y`, `cur_u` and `cur_v` into the rows of the call are offsets in `y`,
/// `u` and `v`; `top_u` and `top_v`, which point first to `p->tmp_u` and `p->tmp_v` and then
/// into the rows, are offsets in `u` and `v` once the loop sets them; `dst` is an offset in the
/// output.
pub fn emit_fancy_rgb(io: &VP8Io, p: &mut WebPDecParams, y: &[u8], u: &[u8], v: &[u8]) -> usize {
    let mut num_lines_out = io.mb_h; // a priori guess
    let stride = p.output.stride;
    let mut dst = io.mb_y * stride;
    let mut cur_y: usize = 0;
    let mut cur_u: usize = 0;
    let mut cur_v: usize = 0;
    let mut top_u: usize;
    let mut top_v: usize;
    let mut yy = io.mb_y;
    let y_end = io.mb_y + io.mb_h;
    let mb_w = io.mb_w;
    let uv_w = (mb_w + 1) / 2;

    if yy == 0 {
        // First line is special cased. We mirror the u/v samples at boundary.
        upsample_rgba_line_pair(
            &y[cur_y..],
            None,
            &u[cur_u..],
            &v[cur_v..],
            &u[cur_u..],
            &v[cur_v..],
            &mut p.output.rgba,
            dst,
            0,
            mb_w,
        );
    } else {
        // We can finish the left-over line from previous call.
        upsample_rgba_line_pair(
            &p.tmp_y,
            Some(&y[cur_y..]),
            &p.tmp_u,
            &p.tmp_v,
            &u[cur_u..],
            &v[cur_v..],
            &mut p.output.rgba,
            dst - stride,
            dst,
            mb_w,
        );
        num_lines_out += 1;
    }
    // Loop over each output pairs of row.
    'pairs: while yy + 2 < y_end {
        top_u = cur_u;
        top_v = cur_v;
        cur_u += io.uv_stride;
        cur_v += io.uv_stride;
        dst += 2 * stride;
        cur_y += 2 * io.y_stride;
        ;
        upsample_rgba_line_pair(
            &y[cur_y - io.y_stride..],
            Some(&y[cur_y..]),
            &u[top_u..],
            &v[top_v..],
            &u[cur_u..],
            &v[cur_v..],
            &mut p.output.rgba,
            dst - stride,
            dst,
            mb_w,
        );
        yy += 2;
    }
    // move to last row
    cur_y += io.y_stride;
    if io.crop_top + y_end < io.crop_bottom {
        // Save the unfinished samples for next call (as we're not done yet).
        let mut i = 0;
        'keep_y: while i < mb_w {
            p.tmp_y[i] = y[cur_y + i];
            i += 1;
        }
        i = 0;
        'keep_u: while i < uv_w {
            p.tmp_u[i] = u[cur_u + i];
            i += 1;
        }
        i = 0;
        'keep_v: while i < uv_w {
            p.tmp_v[i] = v[cur_v + i];
            i += 1;
        }
        // The fancy upsampler leaves a row unfinished behind
        // (except for the very last row)
        num_lines_out -= 1;
    } else {
        // Process the very last row of even-sized picture
        if (y_end & 1) == 0 {
            ;
            upsample_rgba_line_pair(
                &y[cur_y..],
                None,
                &u[cur_u..],
                &v[cur_v..],
                &u[cur_u..],
                &v[cur_v..],
                &mut p.output.rgba,
                dst + stride,
                0,
                mb_w,
            );
        }
    }
    num_lines_out
}

//------------------------------------------------------------------------------

/// `GetAlphaSourceRow`. The C moves `*alpha` back by one row (`*alpha -= io->width`) where this
/// sets `*alpha_back`.
pub fn get_alpha_source_row(io: &VP8Io, alpha_back: &mut bool, num_rows: &mut usize) -> usize {
    let mut start_y = io.mb_y;
    *num_rows = io.mb_h;
    *alpha_back = false;

    // Compensate for the 1-line delay of the fancy upscaler.
    // This is similar to EmitFancyRGB().
    if io.fancy_upsampling {
        if start_y == 0 {
            // We don't process the last row yet. It'll be done during the next call.
            *num_rows -= 1;
        } else {
            start_y -= 1;
            // Fortunately, *alpha data is persistent, so we can go back
            // one row and finish alpha blending, now that the fancy upscaler
            // completed the YUV->RGB interpolation.
            *alpha_back = true;
        }
        if io.crop_top + io.mb_y + io.mb_h == io.crop_bottom {
            // If it's the very last call, we process all the remaining rows!
            *num_rows = io.crop_bottom - io.crop_top - start_y;
        }
    }
    start_y
}

/// `EmitAlphaRGB`. `a` is `io->a`. For `MODE_RGBA`, `alpha_first` is false and the mode is not
/// premultiplied, so `WebPApplyAlphaMultiply` is never called.
///
/// Where the C has moved `alpha` back one row, that row is not in `a`: it is the last row of
/// the call before, kept in `p.tmp_a`, and the rows after it are the first `num_rows - 1` rows
/// of `a`. In the C that row is still in the alpha plane: the plane is a window that slides
/// down the image and always keeps the row before the rows that it gives (`alpha_dec.c`,
/// `WebPGetAlphaWindowRows`), and a row that was given to `put` does not change afterwards
/// (there is no alpha dithering here). So the kept row has the bytes that the C reads.
pub fn emit_alpha_rgb(io: &VP8Io, p: &mut WebPDecParams, a: Option<&[u8]>, _expected_num_lines_out: usize) -> usize {
    if let Some(alpha) = a {
        let mb_w = io.mb_w;
        let stride = p.output.stride;
        let mut num_rows: usize = 0;
        let mut alpha_back = false;
        let start_y = get_alpha_source_row(io, &mut alpha_back, &mut num_rows);
        let base_rgba = start_y * stride;
        let dst = base_rgba + 3;
        let _has_alpha: bool;
        if alpha_back {
            let first = dispatch_alpha(&p.tmp_a, io.width, mb_w, 1, &mut p.output.rgba, dst, stride);
            let rest = dispatch_alpha(alpha, io.width, mb_w, num_rows - 1, &mut p.output.rgba, dst + stride, stride);
            _has_alpha = first | rest;
        } else {
            _has_alpha = dispatch_alpha(alpha, io.width, mb_w, num_rows, &mut p.output.rgba, dst, stride);
        }
        // has_alpha is true if there's non-trivial alpha to premultiply with.
        // (MODE_RGBA is not premultiplied)

        // Not in the C: keep the last alpha row of this call for the next one.
        if io.fancy_upsampling {
            let last = (io.mb_h - 1) * io.width;
            let mut i = 0;
            'keep_a: while i < mb_w {
                p.tmp_a[i] = alpha[last + i];
                i += 1;
            }
        }
    }
    0
}

//------------------------------------------------------------------------------
// Default custom functions

/// `CustomSetup`. For `MODE_RGBA`, `is_rgb` and `is_alpha` are true.
pub fn custom_setup(io: &mut VP8Io, p: &mut WebPDecParams) -> bool {
    p.tmp_y = Vec::new();
    p.tmp_u = Vec::new();
    p.tmp_v = Vec::new();
    p.tmp_a = Vec::new();
    p.status = VP8StatusCode::Ok;
    p.emit = OutputFunc::Null;
    p.emit_alpha = OutputAlphaFunc::Null;
    // Note: WebPIoInitFromOptions() does not distinguish between MODE_YUV and
    // MODE_YUVA, only RGB vs YUV.
    if !webp_io_init_from_options(io) {
        return false;
    }
    // (io->use_scaling: the rescalers are not ported, and webp_io_init_from_options leaves it off)
    {
        {
            p.emit = OutputFunc::EmitSampledRgb; // default
            if io.fancy_upsampling {
                let uv_width = (io.mb_w + 1) >> 1;
                // The C allocates the three rows as one block, which is not initialized.
                p.tmp_y = vec![0u8; io.mb_w];
                p.tmp_u = vec![0u8; uv_width];
                p.tmp_v = vec![0u8; uv_width];
                p.emit = OutputFunc::EmitFancyRgb;
            }
        }
        {
            // need transparency output
            p.emit_alpha = OutputAlphaFunc::EmitAlphaRgb;
            // Not in the C: the row that emit_alpha_rgb keeps.
            p.tmp_a = vec![0u8; io.mb_w];
        }
    }

    true
}

//------------------------------------------------------------------------------

/// `CustomPut`. A NULL `p->emit` cannot be called: `setup` always sets it before any `put`.
pub fn custom_put(io: &VP8Io, p: &mut WebPDecParams, y: &[u8], u: &[u8], v: &[u8], a: Option<&[u8]>) -> bool {
    let mb_w = io.mb_w;
    let mb_h = io.mb_h;

    if mb_w == 0 || mb_h == 0 {
        return false;
    }
    let num_lines_out = match p.emit {
        OutputFunc::EmitSampledRgb => emit_sampled_rgb(io, p, y, u, v),
        OutputFunc::EmitFancyRgb => emit_fancy_rgb(io, p, y, u, v),
        OutputFunc::Null => std::process::abort(), // put before setup
    };
    match p.emit_alpha {
        OutputAlphaFunc::EmitAlphaRgb => {
            emit_alpha_rgb(io, p, a, num_lines_out);
        }
        OutputAlphaFunc::Null => {}
    }
    p.last_y += num_lines_out;
    true
}

//------------------------------------------------------------------------------

/// `CustomTeardown`: frees the scratch memory.
pub fn custom_teardown(_io: &VP8Io, p: &mut WebPDecParams) {
    p.tmp_y = Vec::new();
    p.tmp_u = Vec::new();
    p.tmp_v = Vec::new();
    p.tmp_a = Vec::new();
}

//------------------------------------------------------------------------------
// Main entry point

/// `WebPInitCustomIo`: the three hooks, with the `WebPDecParams` as `io->opaque`.
impl VP8IoHooks for WebPDecParams {

    fn setup(&mut self, io: &mut VP8Io) -> bool {
        custom_setup(io, self)
    }

    fn put(&mut self, io: &VP8Io, y: &[u8], u: &[u8], v: &[u8], a: Option<&[u8]>) -> bool {
        custom_put(io, self, y, u, v, a)
    }

    fn teardown(&mut self, io: &VP8Io) {
        custom_teardown(io, self)
    }
}
