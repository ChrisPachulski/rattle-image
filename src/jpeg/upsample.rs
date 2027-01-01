//! Making the subsampled components as large as the image.
//!
//! Each new sample is three parts its nearest neighbour and one part the next nearest.

use super::components::{Component, SampleRatio};
use super::error::JpegError;
use super::scan::BROKEN;
use crate::kernels;

/// Samples are at most 255, so nothing wraps. Not looking for that lets the loops use vectors.
fn blend(near: i16, far: i16) -> i16 {
    near.wrapping_mul(3).wrapping_add(far).wrapping_add(2) >> 2
}

/// Doubles the length of a line.
fn horizontal(input: &[i16], output: &mut [i16]) {
    if kernels::has_avx2() {
        kernels::jpeg_widen(input, output);
        return;
    }
    let last = input.len() - 1;
    output[0] = input[0];
    let inner = output[1..].chunks_exact_mut(2);
    for ((left, right), out) in input.iter().zip(&input[1..]).zip(inner) {
        out[0] = blend(*left, *right);
        out[1] = blend(*right, *left);
    }
    output[last * 2 + 1] = input[last];
}

/// Makes the line that lies between two, near the first.
fn between(near: &[i16], far: &[i16], output: &mut [i16]) {
    if kernels::has_avx2() {
        kernels::jpeg_between(near, far, output);
        return;
    }
    for ((near, far), out) in near.iter().zip(far.iter()).zip(output.iter_mut()) {
        *out = blend(*near, *far);
    }
}

/// Makes two lines of one and the lines above and below it, and doubles their length if `wide`.
/// `middle` is room for a line, which is only needed for that.
fn vertical(
    line: &[i16],
    above: &[i16],
    below: &[i16],
    output: &mut [i16],
    wide: bool,
    middle: &mut [i16],
) {
    let (top, bottom) = output.split_at_mut(output.len() / 2);
    if wide {
        between(line, above, middle);
        horizontal(middle, top);
        between(line, below, middle);
        horizontal(middle, bottom);
    } else {
        between(line, above, top);
        between(line, below, bottom);
    }
}

/// Fills `upsample_dest` from `raw_coeff`, which has row `row` of the MCUs.
///
/// A component that is half as high needs the first line of the next row for the last line of this
/// one. That line is then left out, and goes to `first_row_upsample_dest` one row later.
///
/// `scratch` is how much zeroed memory zune-jpeg sets aside for this, and it panics if that is not
/// enough.
pub(super) fn upsample(
    component: &mut Component,
    row: usize,
    mcu_height: usize,
    scratch: usize,
    has_vertical_sample: bool,
) -> Result<(), JpegError> {
    let stride = component.width_stride;
    match component.sample_ratio {
        SampleRatio::V | SampleRatio::HV => {
            let wide = component.sample_ratio == SampleRatio::HV;
            if component.vertical_sample != 1 {
                return Err(JpegError::FormatStatic("Invalid component dimensions, would panic"));
            }
            if component.raw_coeff.len() < stride || (wide && stride * 2 > scratch) {
                return Err(BROKEN);
            }
            let lines: Vec<&[i16]> = component.raw_coeff.chunks_exact(stride).collect();
            let mut middle = vec![0i16; stride];
            if row > 0 {
                vertical(
                    component.row.as_slice(),
                    component.row_up.as_slice(),
                    lines[0],
                    component.first_row_upsample_dest.as_mut_slice(),
                    wide,
                    middle.as_mut_slice(),
                );
            }
            let last = lines.len() - 1;
            let dest_len = stride * component.sample_ratio.sample();
            for (at, dest) in component.upsample_dest.chunks_exact_mut(dest_len).enumerate() {
                if at > last || (at == last && row + 1 != mcu_height) {
                    break;
                }
                let above = match at {
                    0 if row == 0 => lines[0],
                    0 => component.row.as_slice(),
                    _ => lines[at - 1],
                };
                vertical(
                    lines[at],
                    above,
                    lines[last.min(at + 1)],
                    dest,
                    wide,
                    middle.as_mut_slice(),
                );
            }
            if row + 1 != mcu_height {
                component.row_up.copy_from_slice(lines[last - 1]);
                component.row.copy_from_slice(lines[last]);
            }
        }
        SampleRatio::H => {
            component.upsample_dest.resize(component.raw_coeff.len() * 2, 0);
            if has_vertical_sample {
                // Another component is a line behind, so the last lines of this one are kept too.
                let kept = component.first_row_upsample_dest.len();
                let Some(from) = component.upsample_dest.len().checked_sub(kept) else {
                    return Err(BROKEN);
                };
                component.first_row_upsample_dest.copy_from_slice(&component.upsample_dest[from..]);
            }
            for (line, dest) in component
                .raw_coeff
                .chunks_exact(stride)
                .zip(component.upsample_dest.chunks_exact_mut(stride * 2))
            {
                horizontal(line, dest);
            }
        }
        SampleRatio::Generic(h, v) => {
            for (line, dest) in component
                .raw_coeff
                .chunks_exact(stride)
                .zip(component.upsample_dest.chunks_exact_mut(stride * h * v))
            {
                for dest in dest.chunks_exact_mut(stride * h) {
                    for (sample, dest) in line.iter().zip(dest.chunks_exact_mut(h)) {
                        dest.fill(*sample);
                    }
                }
            }
        }
        SampleRatio::None => {}
    }
    Ok(())
}
