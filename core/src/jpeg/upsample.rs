//! Making the subsampled components as large as the image.
//!
//! Each new sample is three parts its nearest neighbour and one part the next nearest. Where a sum is right
//! between two numbers, it is rounded down and up in turn.

use super::components::{Component, SampleRatio};
use super::error::JpegError;
#[cfg(feature = "rattle")]
use super::vectors::{blend_lines, widen_inner};

/// Under cargo the loops below do all of a line, since rustc makes vectors of them.
#[cfg(not(feature = "rattle"))]
#[inline(always)]
fn blend_lines(_: &[i16], _: &[i16], _: &mut [i16], _: i16, _: i16) -> usize {
    0
}

#[cfg(not(feature = "rattle"))]
#[inline(always)]
fn widen_inner(_: &[i16], _: &mut [i16], _: [i16; 2], _: i16) -> usize {
    0
}

/// Three parts `near` and one part `far`. Samples are at most 255, so nothing wraps, also if it is done twice.
/// Not looking for that lets the loops use vectors.
#[inline(always)]
fn blend(near: i16, far: i16, bias: i16, shift: i32) -> i16 {
    near.wrapping_mul(3).wrapping_add(far).wrapping_add(bias) >> shift
}

/// Doubles the length of a line, which has at least two samples. The biases are those for the first and
/// the second of each two new samples.
#[inline(always)]
fn widen(line: &[i16], out: &mut [i16], biases: [i16; 2], shift: i32) {
    let len = line.len();
    let end = out.len() - 1;
    out[0] = blend(line[0], line[0], biases[0], shift);
    out[1] = blend(line[0], line[1], biases[1], shift);
    let done = widen_inner(line, out, biases, shift as i16);
    let neighbours = line[done..].iter().zip(&line[done + 2..]);
    let inner = line[done + 1..len - 1].iter().zip(neighbours).zip(out[done * 2 + 2..].chunks_exact_mut(2));
    for ((near, (before, after)), out) in inner {
        out[0] = blend(*near, *before, biases[0], shift);
        out[1] = blend(*near, *after, biases[1], shift);
    }
    out[end - 1] = blend(line[len - 1], line[len - 2], biases[0], shift);
    out[end] = blend(line[len - 1], line[len - 1], biases[1], shift);
}

fn widen_samples(line: &[i16], out: &mut [i16]) {
    widen(line, out, [1, 2], 2);
}

/// For sums that `between` has not divided yet.
fn widen_sums(line: &[i16], out: &mut [i16]) {
    widen(line, out, [8, 7], 4);
}

/// Makes the line that lies between two, near the first.
fn between(near: &[i16], far: &[i16], out: &mut [i16], bias: i16) {
    blend_all(near, far, out, bias, 2);
}

fn sums_between(near: &[i16], far: &[i16], out: &mut [i16]) {
    blend_all(near, far, out, 0, 0);
}

#[inline(always)]
fn blend_all(near: &[i16], far: &[i16], out: &mut [i16], bias: i16, shift: i32) {
    let done = blend_lines(near, far, out, bias, shift as i16);
    for ((near, far), out) in near[done..].iter().zip(&far[done..]).zip(&mut out[done..]) {
        *out = blend(*near, *far, bias, shift);
    }
}

/// Makes two lines of one and the lines above and below it, and doubles their length if `is_wide`.
fn heighten(line: &[i16], above: &[i16], below: &[i16], out: &mut [i16], is_wide: bool) {
    let (top, bottom) = out.split_at_mut(out.len() / 2);
    if is_wide {
        let mut sums = vec![0i16; line.len()];
        sums_between(line, above, &mut sums);
        widen_sums(&sums, top);
        sums_between(line, below, &mut sums);
        widen_sums(&sums, bottom);
    } else {
        between(line, above, top, 1);
        between(line, below, bottom, 2);
    }
}

/// Keeps the last upsampled lines, because another component is a line behind.
fn hold_last_lines(component: &mut Component) -> Result<(), JpegError> {
    let held = component.first_row_upsample_dest.len();
    let Some(from) = component.upsample_dest.len().checked_sub(held) else {
        return Err(JpegError::FormatStatic("Generic upsample destination is too small"));
    };
    component.first_row_upsample_dest.copy_from_slice(&component.upsample_dest[from..]);
    Ok(())
}

/// Fills `first_row_upsample_dest` if there is no row after the last one.
pub(super) fn upsample_held_line(component: &mut Component) -> Result<(), JpegError> {
    match component.sample_ratio {
        SampleRatio::V | SampleRatio::HV => {
            let (line, above) = (&component.row, &component.row_up);
            let is_wide = component.sample_ratio == SampleRatio::HV;
            heighten(line, above, line, &mut component.first_row_upsample_dest, is_wide);
            Ok(())
        }
        SampleRatio::H | SampleRatio::Generic(..) => hold_last_lines(component),
        SampleRatio::None => Ok(()),
    }
}

/// Fills `upsample_dest` from `raw_coeff`, which has row `row` of the MCUs.
///
/// A component that is half as high needs the first line of the next row for the last line of this
/// one. That line is then left out, and goes to `first_row_upsample_dest` one row later.
pub(super) fn upsample(
    component: &mut Component,
    row: usize,
    mcu_height: usize,
    has_vertical_sample: bool,
) -> Result<(), JpegError> {
    let stride = component.width_stride;
    match component.sample_ratio {
        SampleRatio::V | SampleRatio::HV => {
            if component.vertical_sample != 1 {
                return Err(JpegError::FormatStatic("Invalid component dimensions, would panic"));
            }
            heighten_row(component, row == 0, row + 1 == mcu_height);
        }
        SampleRatio::H => {
            component.upsample_dest.resize(component.raw_coeff.len() * 2, 0);
            if has_vertical_sample {
                hold_last_lines(component)?;
            }
            for (line, dest) in component
                .raw_coeff
                .chunks_exact(stride)
                .zip(component.upsample_dest.chunks_exact_mut(stride * 2))
            {
                widen_samples(line, dest);
            }
        }
        SampleRatio::Generic(across, down) => {
            if has_vertical_sample {
                hold_last_lines(component)?;
            }
            for (line, dest) in component
                .raw_coeff
                .chunks_exact(stride)
                .zip(component.upsample_dest.chunks_exact_mut(stride * across * down))
            {
                for dest in dest.chunks_exact_mut(stride * across) {
                    for (sample, dest) in line.iter().zip(dest.chunks_exact_mut(across)) {
                        dest.fill(*sample);
                    }
                }
            }
        }
        SampleRatio::None => {}
    }
    Ok(())
}

fn heighten_row(component: &mut Component, is_first: bool, is_last: bool) {
    let is_wide = component.sample_ratio == SampleRatio::HV;
    let stride = component.width_stride;
    let lines: Vec<&[i16]> = component.raw_coeff.chunks_exact(stride).collect();
    if !is_first {
        let held = &mut component.first_row_upsample_dest;
        heighten(&component.row, &component.row_up, lines[0], held, is_wide);
    }
    let bottom = lines.len() - 1;
    let dest_len = stride * component.sample_ratio.sample();
    for (at, dest) in component.upsample_dest.chunks_exact_mut(dest_len).enumerate() {
        if at > bottom || (at == bottom && !is_last) {
            break;
        }
        let above = match at {
            0 if is_first => lines[0],
            0 => component.row.as_slice(),
            _ => lines[at - 1],
        };
        heighten(lines[at], above, lines[bottom.min(at + 1)], dest, is_wide);
    }
    if !is_last {
        component.row_up.copy_from_slice(lines[bottom - 1]);
        component.row.copy_from_slice(lines[bottom]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_any_length() {
        for len in 2..70usize {
            let line = |step: usize| -> Vec<i16> {
                (0..len).map(|i: usize| (i * step % 256) as i16).collect()
            };
            let (a, b) = (line(77), line(41));
            let mut wide = vec![0i16; len * 2];
            widen_samples(&a, &mut wide);
            for i in 0..len {
                let (before, after) = (a[i.saturating_sub(1)], a[(i + 1).min(len - 1)]);
                assert_eq!(wide[i * 2], (a[i] * 3 + before + 1) >> 2);
                assert_eq!(wide[i * 2 + 1], (a[i] * 3 + after + 2) >> 2);
            }
            let mut two = vec![0i16; len * 2];
            heighten(&a, &b, &a, &mut two, false);
            let mut four = vec![0i16; len * 4];
            heighten(&a, &b, &a, &mut four, true);
            for i in 0..len {
                assert_eq!(two[i], (a[i] * 3 + b[i] + 1) >> 2);
                assert_eq!(two[len + i], (a[i] * 4 + 2) >> 2);
                let sum = |i: usize| a[i] * 3 + b[i];
                let (before, after) = (sum(i.saturating_sub(1)), sum((i + 1).min(len - 1)));
                assert_eq!(four[i * 2], (sum(i) * 3 + before + 8) >> 4);
                assert_eq!(four[i * 2 + 1], (sum(i) * 3 + after + 7) >> 4);
            }
        }
    }
}
