//! From coefficients to samples: the inverse DCT of libjpeg, in integers.
//!
//! All arithmetic wraps, since bad data can overflow any of it.

#[cfg(feature = "rattle")]
use super::vectors::{samples, samples_of_4x4};

/// Rounding of the first pass, which leaves two bits after the point.
pub(super) const VERTICAL_BIAS: i32 = 1 << 10;
pub(super) const VERTICAL_SHIFT: i32 = 11;
/// Rounding, and the 128 that all samples are lowered by.
pub(super) const HORIZONTAL_BIAS: i32 = (1 << 17) + (128 << 18);
pub(super) const HORIZONTAL_SHIFT: i32 = 18;

/// One pass over eight numbers.
#[cfg(not(feature = "rattle"))]
#[inline(always)]
fn pass(s: [i32; 8], bias: i32, shift: i32) -> [i32; 8] {
    let add = |a: i32, b: i32| a.wrapping_add(b);
    let sub = |a: i32, b: i32| a.wrapping_sub(b);
    let mul = |a: i32, b: i32| a.wrapping_mul(b);

    let p1 = mul(add(s[2], s[6]), 4433);
    let t2 = add(p1, mul(s[6], -15137));
    let t3 = add(p1, mul(s[2], 6270));
    let t0 = add(add(s[0], s[4]) << 13, bias);
    let t1 = add(sub(s[0], s[4]) << 13, bias);
    let x0 = add(t0, t3);
    let x1 = add(t1, t2);
    let x2 = sub(t1, t2);
    let x3 = sub(t0, t3);

    let p3 = add(s[7], s[3]);
    let p4 = add(s[5], s[1]);
    let p5 = mul(add(p3, p4), 9633);
    let p1 = add(p5, mul(add(s[7], s[1]), -7373));
    let p2 = add(p5, mul(add(s[5], s[3]), -20995));
    let p3 = mul(p3, -16069);
    let p4 = mul(p4, -3196);
    let t0 = add(mul(s[1], 12299), add(p1, p4));
    let t1 = add(mul(s[3], 25172), add(p2, p3));
    let t2 = add(mul(s[5], 16819), add(p2, p4));
    let t3 = add(mul(s[7], 2446), add(p1, p3));

    [
        add(x0, t0) >> shift,
        add(x1, t1) >> shift,
        add(x2, t2) >> shift,
        add(x3, t3) >> shift,
        sub(x3, t3) >> shift,
        sub(x2, t2) >> shift,
        sub(x1, t1) >> shift,
        sub(x0, t0) >> shift,
    ]
}

/// The samples of a block.
#[cfg(not(feature = "rattle"))]
fn samples(block: &[i32; 64]) -> [i16; 64] {
    let mut middle = [0i32; 64];
    for x in 0..8 {
        let mut s = [0i32; 8];
        for y in 0..8 {
            s[y] = block[y * 8 + x];
        }
        for (y, value) in pass(s, VERTICAL_BIAS, VERTICAL_SHIFT).iter().enumerate() {
            middle[y * 8 + x] = *value;
        }
    }
    let mut out = [0i16; 64];
    for (out, s) in out.chunks_exact_mut(8).zip(middle.chunks_exact(8)) {
        let s = [s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]];
        for (out, value) in out.iter_mut().zip(pass(s, HORIZONTAL_BIAS, HORIZONTAL_SHIFT)) {
            *out = value.clamp(0, 255) as i16;
        }
    }
    out
}

/// The same for a block with coefficients only in its first four lines and columns. The compiler leaves out
/// what the zeroes make needless.
#[cfg(not(feature = "rattle"))]
fn samples_of_4x4(block: &[i32; 64]) -> [i16; 64] {
    let mut middle = [0i32; 64];
    for x in 0..4 {
        let s = [block[x], block[x + 8], block[x + 16], block[x + 24], 0, 0, 0, 0];
        for (y, value) in pass(s, VERTICAL_BIAS, VERTICAL_SHIFT).iter().enumerate() {
            middle[y * 8 + x] = *value;
        }
    }
    let mut out = [0i16; 64];
    for (out, s) in out.chunks_exact_mut(8).zip(middle.chunks_exact(8)) {
        let s = [s[0], s[1], s[2], s[3], 0, 0, 0, 0];
        for (out, value) in out.iter_mut().zip(pass(s, HORIZONTAL_BIAS, HORIZONTAL_SHIFT)) {
            *out = value.clamp(0, 255) as i16;
        }
    }
    out
}

/// The sample that a block is full of if only its first coefficient is not zero.
fn flat_sample(dc: i32) -> i16 {
    (dc.wrapping_add(4 + 1024) >> 3).clamp(0, 255) as i16
}

/// Writes the samples of a block of a baseline image, of which the first `len` coefficients in zigzag order
/// count, in lines that are `stride` apart.
#[inline]
pub(super) fn write_block(block: &[i32; 64], len: usize, out: &mut [i16], stride: usize) {
    let samples = match len {
        0..=1 => {
            let line = [flat_sample(block[0]); 8];
            for out in out.chunks_mut(stride.max(8)).take(8) {
                if let Some(out) = out.get_mut(..8) {
                    out.copy_from_slice(&line);
                }
            }
            return;
        }
        2..=10 => samples_of_4x4(block),
        _ => samples(block),
    };
    for (line, out) in samples.chunks_exact(8).zip(out.chunks_mut(stride.max(8))) {
        if let Some(out) = out.get_mut(..8) {
            out.copy_from_slice(line);
        }
    }
}

/// Writes the samples of a block of which nothing is known.
#[inline]
pub(super) fn write_any_block(block: &[i32; 64], out: &mut [i16], stride: usize) {
    let rest = block[1..].iter().fold(0i32, |all: i32, coefficient: &i32| all | *coefficient);
    write_block(block, if rest == 0 { 1 } else { 64 }, out, stride);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same with each factor written out, as the instructions for 16 bits need them.
    fn line(s: [i32; 8], bias: i32, shift: i32) -> [i32; 8] {
        const ODD: [[i32; 4]; 4] = [
            [11363, 9633, 6437, 2260],
            [9633, -2259, -11362, -6436],
            [6437, -11362, 2261, 9633],
            [2260, -6436, 9633, -11363],
        ];
        let sum = |a: i32, b: i32| a.wrapping_add(b);
        let of_two = |a: i32, f: i32, b: i32, g: i32| sum(a.wrapping_mul(f), b.wrapping_mul(g));
        let even = [of_two(s[2], 10703, s[6], 4433), of_two(s[2], 4433, s[6], -10704)];
        let outer = sum(s[0], s[4]) << 13;
        let inner = s[0].wrapping_sub(s[4]) << 13;
        let even = [
            sum(outer, even[0]),
            sum(inner, even[1]),
            inner.wrapping_sub(even[1]),
            outer.wrapping_sub(even[0]),
        ];
        let mut out = [0i32; 8];
        for (i, f) in ODD.iter().enumerate() {
            let odd = sum(of_two(s[1], f[0], s[3], f[1]), of_two(s[5], f[2], s[7], f[3]));
            out[i] = sum(sum(even[i], odd), bias) >> shift;
            out[7 - i] = sum(even[i].wrapping_sub(odd), bias) >> shift;
        }
        out
    }

    fn by_lines(block: &[i32; 64]) -> [i16; 64] {
        let mut middle = [0i32; 64];
        for x in 0..8 {
            let mut s = [0i32; 8];
            for y in 0..8 {
                s[y] = block[y * 8 + x];
            }
            for (y, value) in line(s, VERTICAL_BIAS, VERTICAL_SHIFT).iter().enumerate() {
                middle[y * 8 + x] = *value;
            }
        }
        let mut out = [0i16; 64];
        for y in 0..8 {
            let mut s = [0i32; 8];
            s.copy_from_slice(&middle[y * 8..y * 8 + 8]);
            for (x, value) in line(s, HORIZONTAL_BIAS, HORIZONTAL_SHIFT).iter().enumerate() {
                out[y * 8 + x] = (*value).clamp(0, 255) as i16;
            }
        }
        out
    }

    /// Also for numbers that only damaged files have.
    #[test]
    fn samples_are_those_of_another_way() {
        let mut state = 3u64;
        let mut random = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u32
        };
        for _ in 0..3000 {
            let is_low = random() % 2 == 0;
            let shift = random() % 31;
            let mut block = [0i32; 64];
            for (i, coefficient) in block.iter_mut().enumerate() {
                if (!is_low || (i % 8 < 4 && i < 32)) && random() % 3 != 0 {
                    *coefficient = random().wrapping_mul(2) as i32 >> shift;
                }
            }
            let expected = by_lines(&block);
            let mut out = [0i16; 8 * 11];
            write_block(&block, if is_low { 10 } else { 64 }, &mut out, 11);
            for y in 0..8 {
                assert_eq!(out[y * 11..y * 11 + 8], expected[y * 8..y * 8 + 8]);
            }
        }
    }

    #[test]
    fn flat_blocks() {
        for (coefficient, sample) in [(0, 128), (8, 129), (-1024, 0), (5000, 255)] {
            let mut block = [0i32; 64];
            block[0] = coefficient;
            let mut out = [0i16; 64];
            write_any_block(&block, &mut out, 8);
            assert_eq!(out, [sample; 64]);
            write_block(&block, 64, &mut out, 8);
            assert_eq!(out, [sample; 64]);
        }
    }
}
