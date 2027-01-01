//! The loops over samples for Rattle, which makes vectors only of what is written as such. The files beside this
//! one have the same functions as loops over numbers, for cargo.

use std::simd::cmp::SimdOrd;
use std::simd::{ToBytes, i16x8, i16x16, i32x8, simd_swizzle, u64x4};

use super::idct::{HORIZONTAL_BIAS, HORIZONTAL_SHIFT, VERTICAL_BIAS, VERTICAL_SHIFT};

/// One pass of the inverse DCT over eight lines of eight numbers.
#[inline(always)]
fn pass(s: [i32x8; 8], bias: i32, shift: i32) -> [i32x8; 8] {
    let times = |lanes: i32x8, factor: i32| lanes * i32x8::splat(factor);
    let bias = i32x8::splat(bias);

    let p1 = times(s[2] + s[6], 4433);
    let t2 = p1 + times(s[6], -15137);
    let t3 = p1 + times(s[2], 6270);
    let t0 = ((s[0] + s[4]) << 13) + bias;
    let t1 = ((s[0] - s[4]) << 13) + bias;
    let (x0, x1, x2, x3) = (t0 + t3, t1 + t2, t1 - t2, t0 - t3);

    let (p3, p4) = (s[7] + s[3], s[5] + s[1]);
    let p5 = times(p3 + p4, 9633);
    let p1 = p5 + times(s[7] + s[1], -7373);
    let p2 = p5 + times(s[5] + s[3], -20995);
    let (p3, p4) = (times(p3, -16069), times(p4, -3196));
    let t0 = times(s[1], 12299) + p1 + p4;
    let t1 = times(s[3], 25172) + p2 + p3;
    let t2 = times(s[5], 16819) + p2 + p4;
    let t3 = times(s[7], 2446) + p1 + p3;

    [
        (x0 + t0) >> shift,
        (x1 + t1) >> shift,
        (x2 + t2) >> shift,
        (x3 + t3) >> shift,
        (x3 - t3) >> shift,
        (x2 - t2) >> shift,
        (x1 - t1) >> shift,
        (x0 - t0) >> shift,
    ]
}

/// Makes columns of the lines.
#[inline(always)]
fn turned(lines: [i32x8; 8]) -> [i32x8; 8] {
    let [a, b, c, d] = turned_halves([lines[0], lines[1], lines[2], lines[3]]);
    let [e, f, g, h] = turned_halves([lines[4], lines[5], lines[6], lines[7]]);
    let low = |above: i32x8, below: i32x8| -> i32x8 {
        simd_swizzle!(above, below, [0, 1, 2, 3, 8, 9, 10, 11])
    };
    let high = |above: i32x8, below: i32x8| -> i32x8 {
        simd_swizzle!(above, below, [4, 5, 6, 7, 12, 13, 14, 15])
    };
    [low(a, e), low(b, f), low(c, g), low(d, h), high(a, e), high(b, f), high(c, g), high(d, h)]
}

/// Makes columns of the first and of the last four numbers of four lines. Each of the results has one of the
/// first columns and one of the last, since moving numbers between the halves of a vector is slower.
#[inline(always)]
fn turned_halves(lines: [i32x8; 4]) -> [i32x8; 4] {
    let [a, b, c, d] = lines;
    let ab = simd_swizzle!(a, b, [0, 8, 1, 9, 4, 12, 5, 13]);
    let cd = simd_swizzle!(c, d, [0, 8, 1, 9, 4, 12, 5, 13]);
    let ab_after = simd_swizzle!(a, b, [2, 10, 3, 11, 6, 14, 7, 15]);
    let cd_after = simd_swizzle!(c, d, [2, 10, 3, 11, 6, 14, 7, 15]);
    [
        simd_swizzle!(ab, cd, [0, 1, 8, 9, 4, 5, 12, 13]),
        simd_swizzle!(ab, cd, [2, 3, 10, 11, 6, 7, 14, 15]),
        simd_swizzle!(ab_after, cd_after, [0, 1, 8, 9, 4, 5, 12, 13]),
        simd_swizzle!(ab_after, cd_after, [2, 3, 10, 11, 6, 7, 14, 15]),
    ]
}

/// The second pass, and its results as lines of samples.
#[inline(always)]
fn finished(middle: [i32x8; 8]) -> [i16; 64] {
    let columns = pass(middle, HORIZONTAL_BIAS, HORIZONTAL_SHIFT);
    let mut lines = columns.map(|column: i32x8| -> i16x8 {
        column.simd_max(i32x8::splat(0)).simd_min(i32x8::splat(255)).cast::<i16>()
    });
    for _ in 0..3 {
        let (a, b) = lines[0].interleave(lines[4]);
        let (c, d) = lines[1].interleave(lines[5]);
        let (e, f) = lines[2].interleave(lines[6]);
        let (g, h) = lines[3].interleave(lines[7]);
        lines = [a, b, c, d, e, f, g, h];
    }
    let mut out = [0i16; 64];
    for (out, line) in out.chunks_exact_mut(8).zip(lines) {
        line.copy_to_slice(out);
    }
    out
}

/// The samples of a block. It stays a function of its own, because in a larger one the compiler runs out of
/// registers and does more of it in halves.
#[inline(never)]
pub(super) fn samples(block: &[i32; 64]) -> [i16; 64] {
    let mut lines = [i32x8::splat(0); 8];
    for (line, block) in lines.iter_mut().zip(block.chunks_exact(8)) {
        *line = i32x8::from_slice(block);
    }
    finished(turned(pass(lines, VERTICAL_BIAS, VERTICAL_SHIFT)))
}

/// The same for a block with coefficients only in its first four lines and columns. The compiler leaves out
/// what the zeroes make needless.
#[inline(never)]
pub(super) fn samples_of_4x4(block: &[i32; 64]) -> [i16; 64] {
    let zero = i32x8::splat(0);
    let mut lines = [zero; 8];
    for (line, block) in lines.iter_mut().zip(block.chunks_exact(8)).take(4) {
        *line = i32x8::from_slice(block);
    }
    let [a, b, c, d, _, _, _, _] = turned(pass(lines, VERTICAL_BIAS, VERTICAL_SHIFT));
    finished([a, b, c, d, zero, zero, zero, zero])
}

/// The inverse of BT.601 with the full range, for brightness, blueness and redness of eight pixels.
#[inline(always)]
fn eight_to_rgb(y: &[i16], cb: &[i16], cr: &[i16], out: &mut [u8]) {
    let samples = |samples: &[i16]| -> i32x8 {
        i16x8::from_slice(samples).cast::<i32>() & i32x8::splat(255)
    };
    let y = (samples(y) << 16) + i32x8::splat(32768);
    let cb = samples(cb) - i32x8::splat(128);
    let cr = samples(cr) - i32x8::splat(128);
    let times = |lanes: i32x8, factor: i32| lanes * i32x8::splat(factor);
    let byte = |sum: i32x8| -> i32x8 {
        (sum >> 16).simd_max(i32x8::splat(0)).simd_min(i32x8::splat(255))
    };
    let red = byte(y + times(cr, 91881));
    let green = byte(y - times(cb, 22554) - times(cr, 46802));
    let blue = byte(y + times(cb, 116130));
    let pixels = red | (green << 8) | (blue << 16);

    // Two pixels are 48 bits, and four times that are three numbers of 64 bits.
    let pairs = u64x4::from_le_bytes(pixels.to_le_bytes());
    let pairs = (pairs & u64x4::splat(0xff_ffff)) | ((pairs >> 8) & u64x4::splat(0xffff_ff00_0000));
    let [a, b, c, d] = pairs.to_array();
    let words = [a | (b << 48), (b >> 16) | (c << 32), (c >> 32) | (d << 16)];
    let (first, rest) = out.split_at_mut(8);
    let (second, third) = rest.split_at_mut(8);
    first.copy_from_slice(&words[0].to_le_bytes());
    second.copy_from_slice(&words[1].to_le_bytes());
    third.copy_from_slice(&words[2].to_le_bytes());
}

/// Converts as many pixels as it can in groups of eight, and says how many that were.
pub(super) fn groups_to_rgb(y: &[i16], cb: &[i16], cr: &[i16], out: &mut [u8]) -> usize {
    let samples = y.chunks_exact(8).zip(cb.chunks_exact(8)).zip(cr.chunks_exact(8));
    let mut done = 0;
    for (((y, cb), cr), out) in samples.zip(out.chunks_exact_mut(24)) {
        eight_to_rgb(y, cb, cr, out);
        done += 8;
    }
    done
}

/// Three parts `near` and one part `far`.
#[inline(always)]
fn blend(near: i16x16, far: i16x16, bias: i16, shift: i16) -> i16x16 {
    (near * i16x16::splat(3) + far + i16x16::splat(bias)) >> shift
}

/// Blends two lines, and says how many samples it did. Less than sixteen are left.
pub(super) fn blend_lines(near: &[i16], far: &[i16], out: &mut [i16], bias: i16, shift: i16) -> usize {
    let mut done = 0;
    for ((near, far), out) in near.chunks_exact(16).zip(far.chunks_exact(16)).zip(out.chunks_exact_mut(16)) {
        blend(i16x16::from_slice(near), i16x16::from_slice(far), bias, shift).copy_to_slice(out);
        done += 16;
    }
    done
}

/// Makes two samples of each sample of a line but the first and some at the end, and says how many it did.
pub(super) fn widen_inner(line: &[i16], out: &mut [i16], biases: [i16; 2], shift: i16) -> usize {
    let mut done = 0;
    let (Some(near), Some(after), Some(out)) = (line.get(1..), line.get(2..), out.get_mut(2..)) else {
        return 0;
    };
    let neighbours = line.chunks_exact(16).zip(after.chunks_exact(16));
    for ((near, (before, after)), out) in near.chunks_exact(16).zip(neighbours).zip(out.chunks_exact_mut(32)) {
        let near = i16x16::from_slice(near);
        let first = blend(near, i16x16::from_slice(before), biases[0], shift);
        let second = blend(near, i16x16::from_slice(after), biases[1], shift);
        let (low, high) = first.interleave(second);
        low.copy_to_slice(&mut out[..16]);
        high.copy_to_slice(&mut out[16..]);
        done += 16;
    }
    done
}
