//! From coefficients to samples: the inverse DCT of stb_image, in integers.
//!
//! All arithmetic wraps, since bad data can overflow any of it.

use crate::kernels;

const VERTICAL_BIAS: i32 = 512;
/// Rounding, and the 128 that all samples are lowered by.
const HORIZONTAL_BIAS: i32 = 512 + 65536 + (128 << 17);

/// One pass over eight numbers, not yet shifted down.
#[inline]
fn pass(s: [i32; 8], bias: i32) -> [i32; 8] {
    let add = |a: i32, b: i32| a.wrapping_add(b);
    let sub = |a: i32, b: i32| a.wrapping_sub(b);
    let mul = |a: i32, b: i32| a.wrapping_mul(b);

    let p1 = mul(add(s[2], s[6]), 2217);
    let t2 = add(p1, mul(s[6], -7567));
    let t3 = add(p1, mul(s[2], 3135));
    let t0 = add(s[0], s[4]) << 12;
    let t1 = sub(s[0], s[4]) << 12;
    let x0 = add(add(t0, t3), bias);
    let x3 = add(sub(t0, t3), bias);
    let x1 = add(add(t1, t2), bias);
    let x2 = add(sub(t1, t2), bias);

    let p3 = add(s[7], s[3]);
    let p4 = add(s[5], s[1]);
    let p5 = mul(add(p3, p4), 4816);
    let p1 = add(p5, mul(add(s[7], s[1]), -3685));
    let p2 = add(p5, mul(add(s[5], s[3]), -10497));
    let p3 = mul(p3, -8034);
    let p4 = mul(p4, -1597);
    let t3 = add(mul(s[1], 6149), add(p1, p4));
    let t2 = add(mul(s[3], 12586), add(p2, p3));
    let t1 = add(mul(s[5], 8410), add(p2, p4));
    let t0 = add(mul(s[7], 1223), add(p1, p3));

    [
        add(x0, t3),
        add(x1, t2),
        add(x2, t1),
        add(x3, t0),
        sub(x3, t0),
        sub(x2, t1),
        sub(x1, t2),
        sub(x0, t3),
    ]
}

/// The same for numbers of which the last four are zero.
#[inline]
fn pass_of_4(s: [i32; 4], bias: i32) -> [i32; 8] {
    let add = |a: i32, b: i32| a.wrapping_add(b);
    let sub = |a: i32, b: i32| a.wrapping_sub(b);
    let mul = |a: i32, b: i32| a.wrapping_mul(b);

    let start = add(s[0] << 12, bias);
    let p1 = mul(s[2], 2217);
    let p3 = mul(s[2], 5352);
    let x0 = add(start, p3);
    let x1 = add(start, p1);
    let x2 = sub(start, p1);
    let x3 = sub(start, p3);

    let p5 = mul(add(s[3], s[1]), 4816);
    let p1 = add(p5, mul(s[1], -3685));
    let p2 = add(p5, mul(s[3], -10497));
    let t3 = add(p5, mul(s[1], 867));
    let t2 = add(p5, mul(s[3], -5945));
    let t1 = add(p2, mul(s[1], -1597));
    let t0 = add(p1, mul(s[3], -8034));

    [
        add(x0, t3),
        add(x1, t2),
        add(x2, t1),
        add(x3, t0),
        sub(x3, t0),
        sub(x2, t1),
        sub(x1, t2),
        sub(x0, t3),
    ]
}

fn store(line: [i32; 8], out: &mut [i16]) {
    for (out, value) in out.iter_mut().zip(line) {
        *out = (value >> 17).clamp(0, 255) as i16;
    }
}

/// A whole block, written as eight lines that are `stride` apart.
pub(super) fn idct(block: &mut [i32; 64], out: &mut [i16], stride: usize) {
    if block[1..].iter().all(|coefficient| *coefficient == 0) {
        return idct_1x1(block, out, stride);
    }
    for column in 0..8 {
        let mut s = [0i32; 8];
        for row in 0..8 {
            s[row] = block[column + row * 8];
        }
        let s = pass(s, VERTICAL_BIAS);
        for row in 0..8 {
            block[column + row * 8] = s[row] >> 10;
        }
    }
    for (row, s) in block.chunks_exact(8).enumerate() {
        let line = pass([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]], HORIZONTAL_BIAS);
        store(line, &mut out[row * stride..row * stride + 8]);
    }
}

/// A block with coefficients only in its first four rows and columns.
fn idct_4x4(block: &[i32; 64], out: &mut [i16], stride: usize) {
    let mut middle = [[0i32; 4]; 8];
    for column in 0..4 {
        let s = [block[column], block[column + 8], block[column + 16], block[column + 24]];
        for (row, value) in pass_of_4(s, VERTICAL_BIAS).iter().enumerate() {
            middle[row][column] = value >> 10;
        }
    }
    for (row, s) in middle.iter().enumerate() {
        store(pass_of_4(*s, HORIZONTAL_BIAS), &mut out[row * stride..row * stride + 8]);
    }
}

/// A block with nothing but its first coefficient.
fn idct_1x1(block: &[i32; 64], out: &mut [i16], stride: usize) {
    let sample = (block[0].wrapping_add(4 + 1024) >> 3).clamp(0, 255) as i16;
    for row in 0..8 {
        out[row * stride..row * stride + 8].fill(sample);
    }
}

/// Only the first coefficient counts.
const FLAT: u8 = 0;
/// There are others, or they are zero because of a zero in the quantization table.
const SMALL: u8 = 1;
/// The whole block counts, and may still be flat.
const WHOLE: u8 = 2;

/// Blocks that wait to be turned into samples together.
#[derive(Default)]
pub(super) struct Blocks {
    /// 64 for each block. There can be more, of blocks before.
    coefficients: Vec<i32>,
    kinds: Vec<u8>,
    /// Where the samples of each one start.
    places: Vec<usize>,
}

impl Blocks {
    /// Room for the coefficients of another block, all zero. It only counts once it is added.
    pub(super) fn next(&mut self) -> &mut [i32; 64] {
        let start = self.kinds.len() * 64;
        if self.coefficients.len() < start + 64 {
            self.coefficients.resize(start + 64, 0);
        }
        let block = &mut self.coefficients[start..start + 64];
        block.fill(0);
        block.try_into().expect("has 64")
    }

    /// Adds the block that was filled in, of which the first `len` coefficients in zigzag order count.
    pub(super) fn add(&mut self, len: usize, place: usize) {
        self.kinds.push(match len {
            0..=1 => FLAT,
            2..=10 => SMALL,
            _ => WHOLE,
        });
        self.places.push(place);
    }

    /// Writes the samples of all blocks, which are then forgotten. There has to be room for each.
    pub(super) fn finish(&mut self, out: &mut [i16], stride: usize) {
        if kernels::has_avx2() {
            kernels::jpeg_blocks(&self.coefficients, &self.kinds, &self.places, out, stride);
        } else {
            self.write_each(out, stride);
        }
        self.kinds.clear();
        self.places.clear();
    }

    fn write_each(&mut self, out: &mut [i16], stride: usize) {
        let blocks = self.coefficients.chunks_exact_mut(64);
        for ((block, kind), place) in blocks.zip(&self.kinds).zip(&self.places) {
            let block: &mut [i32; 64] = block.try_into().expect("has 64");
            let out = &mut out[*place..];
            match *kind {
                FLAT => idct_1x1(block, out, stride),
                SMALL => idct_4x4(block, out, stride),
                _ => idct(block, out, stride),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Also for numbers that only damaged files have.
    #[test]
    fn kernel_makes_the_same_samples() {
        if !kernels::has_avx2() {
            return;
        }
        let mut state = 3u64;
        let mut random = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u32
        };
        for _ in 0..200 {
            let mut blocks = Blocks::default();
            for n in 0..16usize {
                let len = (random() % 65) as usize;
                let shift = random() % 31;
                let block = blocks.next();
                for (i, coefficient) in block.iter_mut().enumerate() {
                    let is_there = match len {
                        0..=1 => i == 0,
                        2..=10 => i % 8 < 4 && i < 32,
                        _ => random() % 64 < len as u32,
                    };
                    if is_there {
                        *coefficient = random().wrapping_mul(2) as i32 >> shift;
                    }
                }
                if random() % 4 == 0 {
                    block[1..].fill(0);
                }
                blocks.add(len, n / 4 * 256 + n % 4 * 8);
            }
            let (mut ours, mut theirs) = (vec![0i16; 1024], vec![0i16; 1024]);
            kernels::jpeg_blocks(
                &blocks.coefficients,
                &blocks.kinds,
                &blocks.places,
                &mut theirs,
                32,
            );
            blocks.write_each(&mut ours, 32);
            assert_eq!(ours, theirs);
        }
    }

    #[test]
    fn small_blocks_agree_with_whole_ones() {
        let mut state = 7u32;
        for _ in 0..500 {
            let mut block = [0i32; 64];
            for row in 0..4 {
                for column in 0..4 {
                    state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    block[row * 8 + column] = (state >> 20) as i32 % 700 - 350;
                }
            }
            let again = block;
            let mut whole = [0i16; 64];
            let mut small = [0i16; 64];
            idct(&mut block, &mut whole, 8);
            idct_4x4(&again, &mut small, 8);
            assert_eq!(whole, small);
        }
    }

    #[test]
    fn flat_blocks() {
        for (coefficient, sample) in [(0, 128), (8, 129), (-1024, 0), (5000, 255)] {
            let mut block = [0i32; 64];
            block[0] = coefficient;
            let mut out = [0i16; 64];
            idct(&mut block, &mut out, 8);
            assert_eq!(out, [sample; 64]);
        }
    }
}
