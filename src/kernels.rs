//! The loops that are also written in C, with the AVX2 instructions of newer processors: every
//! declaration of them and all of their `unsafe`. The C is in `../c`.
//!
//! Both languages' loops make the same results, so whether the processor has AVX2 is not to be seen in
//! any image. Callers ask `has_avx2` first and use Rust's loops if it says no.
//!
//! What keeps it sound: each function here checks the lengths that its C function relies on.

#![allow(unsafe_code)]

use std::sync::atomic::{AtomicU8, Ordering};

unsafe extern "C" {
    fn rattle_image_has_avx2() -> i32;
    fn rattle_image_resize_columns(
        src: *const u8,
        length: usize,
        weights: *const i16,
        count: usize,
        precision: i32,
        out: *mut u8,
    );
    fn rattle_image_resize_rows(
        src: *const u8,
        available: usize,
        length: usize,
        count: usize,
        channels: usize,
        starts: *const u32,
        groups: *const u32,
        weights: *const i16,
        width: usize,
        precision: i32,
        out: *mut u8,
    );
    fn rattle_image_times_alpha(src: *const u8, pixels: usize, out: *mut u8);
    fn rattle_image_divide_alpha(image: *mut u8, pixels: usize);
    fn rattle_image_crc32_fold(bytes: *const u8, length: usize, crc: u32, out: *mut u8);
    fn rattle_image_jpeg_blocks(
        coefficients: *const i32,
        kinds: *const u8,
        places: *const usize,
        count: usize,
        out: *mut i16,
        stride: usize,
    );
    fn rattle_image_jpeg_block_row(
        coefficients: *const i16,
        table: *const i32,
        count: usize,
        out: *mut i16,
        stride: usize,
    );
    fn rattle_image_jpeg_between(near: *const i16, far: *const i16, length: usize, out: *mut i16);
    fn rattle_image_jpeg_widen(line: *const i16, length: usize, out: *mut i16);
    fn rattle_image_jpeg_to_rgb(y: *const i16, cb: *const i16, cr: *const i16, count: usize, out: *mut u8);
}

const UNKNOWN: u8 = 0;
const NO: u8 = 1;
const YES: u8 = 2;

/// Whether the processor has AVX2, once that was asked.
static AVX2: AtomicU8 = AtomicU8::new(UNKNOWN);

pub(crate) fn has_avx2() -> bool {
    match AVX2.load(Ordering::Relaxed) {
        UNKNOWN => {
            // SAFETY: it takes nothing and only looks at the processor.
            let found = if unsafe { rattle_image_has_avx2() } != 0 { YES } else { NO };
            AVX2.store(found, Ordering::Relaxed);
            found == YES
        }
        known => known == YES,
    }
}

/// Uses Rust's loops from now on, so that tests can check them on any processor.
pub fn forget_avx2() {
    AVX2.store(NO, Ordering::Relaxed);
}

/// Makes a row of samples, each the sum of those below each other in `src` times their row's weight.
/// The rows are as long as `out`.
pub(crate) fn resize_columns(src: &[u8], weights: &[i16], precision: u32, out: &mut [u8]) {
    assert!(src.len() >= out.len() * weights.len() && (1..31).contains(&precision));
    let (length, count) = (out.len(), weights.len());
    // SAFETY: C reads `count` rows of `length` samples, which `src` was just checked to have, and as
    // many weights, and writes one row. Its callers have seen that there is AVX2.
    unsafe {
        rattle_image_resize_columns(
            src.as_ptr(),
            length,
            weights.as_ptr(),
            count,
            precision as i32,
            out.as_mut_ptr(),
        );
    }
}

/// What the pixels of a new row are made of: pixel `x` of `4 * groups[x]` pixels from `starts[x]` on,
/// whose weights follow each other in `weights`.
pub(crate) struct RowWeights {
    starts: Vec<u32>,
    groups: Vec<u32>,
    weights: Vec<i16>,
    /// How many pixels a row has to have.
    pixels: usize,
}

impl RowWeights {
    pub(crate) fn new(pixels: usize) -> RowWeights {
        RowWeights { starts: Vec::new(), groups: Vec::new(), weights: Vec::new(), pixels }
    }

    /// Adds a pixel. Its weights are filled up to a multiple of 4 with zeros, for which there have to be
    /// pixels too. False means that the row is too short for that.
    pub(crate) fn push(&mut self, start: usize, weights: &[i16]) -> bool {
        let groups = weights.len().div_ceil(4);
        let Some(last_start) = self.pixels.checked_sub(groups * 4) else {
            return false;
        };
        let moved_start = start.min(last_start);
        let end = self.weights.len() + groups * 4;
        self.weights.resize(self.weights.len() + (start - moved_start), 0);
        self.weights.extend_from_slice(weights);
        self.weights.resize(end, 0);
        self.starts.push(moved_start as u32);
        self.groups.push(groups as u32);
        true
    }
}

/// Resizes up to 4 rows, which `src` starts with. It can go on after them.
pub(crate) fn resize_rows(
    src: &[u8],
    count: usize,
    channels: usize,
    weights: &RowWeights,
    precision: u32,
    out: &mut [u8],
) {
    let (length, width) = (weights.pixels * channels, weights.starts.len());
    assert!((1..=4).contains(&count) && (1..=4).contains(&channels));
    assert!(src.len() >= count * length && out.len() == count * width * channels);
    assert!((1..31).contains(&precision));
    // SAFETY: C reads the pixels that `weights` names, and `push` made sure that they are in the row. It
    // may read more, but not past the end of `src`. It writes `width` pixels for each row, and the
    // vectors have what `push` put there. Its callers have seen that there is AVX2.
    unsafe {
        rattle_image_resize_rows(
            src.as_ptr(),
            src.len(),
            length,
            count,
            channels,
            weights.starts.as_ptr(),
            weights.groups.as_ptr(),
            weights.weights.as_ptr(),
            width,
            precision as i32,
            out.as_mut_ptr(),
        );
    }
}

/// Multiplies the colours of RGBA pixels with their alpha.
pub(crate) fn times_alpha(src: &[u8], out: &mut [u8]) {
    let pixels = src.len() / 4;
    assert!(out.len() / 4 >= pixels);
    // SAFETY: both have that many pixels. The callers have seen that there is AVX2, as they have for all
    // functions here.
    unsafe { rattle_image_times_alpha(src.as_ptr(), pixels, out.as_mut_ptr()) }
}

/// Undoes it, as far as that is possible.
pub(crate) fn divide_alpha(image: &mut [u8]) {
    // SAFETY: these are all whole pixels that there are.
    unsafe { rattle_image_divide_alpha(image.as_mut_ptr(), image.len() / 4) }
}

/// Finds 16 bytes with the same CRC-32, started at 0, that `bytes` have when it is started at `crc`. The
/// length has to be a multiple of 16.
pub(crate) fn crc32_fold(bytes: &[u8], crc: u32) -> [u8; 16] {
    assert!(bytes.len() >= 64 && bytes.len() % 16 == 0);
    let mut out = [0u8; 16];
    // SAFETY: the length is what C needs, and it writes 16 bytes.
    unsafe { rattle_image_crc32_fold(bytes.as_ptr(), bytes.len(), crc, out.as_mut_ptr()) }
    out
}

/// Whether 8 lines of 8 samples that are `stride` apart are all there from `place` on.
fn has_block(len: usize, place: usize, stride: usize) -> bool {
    place <= len && stride <= len && len - place >= stride * 7 + 8
}

/// Turns blocks of 64 coefficients into samples, each at its place in `out`. What the kinds are is said
/// in `jpeg::idct`.
pub(crate) fn jpeg_blocks(
    coefficients: &[i32],
    kinds: &[u8],
    places: &[usize],
    out: &mut [i16],
    stride: usize,
) {
    let count = kinds.len();
    assert!(coefficients.len() / 64 >= count && places.len() == count);
    assert!(places.iter().all(|place| has_block(out.len(), *place, stride)));
    // SAFETY: the lengths and all places have just been checked. The callers have seen that there is
    // AVX2, as they have for the functions below.
    unsafe {
        rattle_image_jpeg_blocks(
            coefficients.as_ptr(),
            kinds.as_ptr(),
            places.as_ptr(),
            count,
            out.as_mut_ptr(),
            stride,
        );
    }
}

/// The same for blocks that are next to each other, and whose coefficients are to be multiplied with
/// those of `table` first.
pub(crate) fn jpeg_block_row(
    coefficients: &[i16],
    table: &[i32; 64],
    out: &mut [i16],
    stride: usize,
) {
    let count = coefficients.len() / 64;
    if count == 0 {
        return;
    }
    assert!(count * 8 <= stride && has_block(out.len(), (count - 1) * 8, stride));
    // SAFETY: the last block is in `out`, and so are those before it.
    unsafe {
        rattle_image_jpeg_block_row(coefficients.as_ptr(), table.as_ptr(), count, out.as_mut_ptr(), stride);
    }
}

pub(crate) fn jpeg_between(near: &[i16], far: &[i16], out: &mut [i16]) {
    let length = near.len().min(far.len()).min(out.len());
    // SAFETY: all three have as many samples.
    unsafe { rattle_image_jpeg_between(near.as_ptr(), far.as_ptr(), length, out.as_mut_ptr()) }
}

pub(crate) fn jpeg_widen(line: &[i16], out: &mut [i16]) {
    assert!(!line.is_empty() && out.len() / 2 >= line.len());
    // SAFETY: `out` has twice as many samples, and there is one.
    unsafe { rattle_image_jpeg_widen(line.as_ptr(), line.len(), out.as_mut_ptr()) }
}

pub(crate) fn jpeg_to_rgb(y: &[i16], cb: &[i16], cr: &[i16], out: &mut [u8]) {
    let count = y.len().min(cb.len()).min(cr.len()).min(out.len() / 3);
    // SAFETY: all of them have that many samples, or pixels.
    unsafe { rattle_image_jpeg_to_rgb(y.as_ptr(), cb.as_ptr(), cr.as_ptr(), count, out.as_mut_ptr()) }
}

/// Against what each function is said to do, written as simply as possible.
#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(count: usize, seed: u32) -> Vec<u32> {
        let mut state = seed;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            out.push(state >> 8);
        }
        out
    }

    fn sum(samples: &[u8], weights: &[i16], step: usize, precision: u32) -> u8 {
        let mut sum = 1i32 << (precision - 1);
        for (i, weight) in weights.iter().enumerate() {
            sum = sum.wrapping_add(i32::from(samples[i * step]) * i32::from(*weight));
        }
        (sum >> precision).clamp(0, 255) as u8
    }

    #[test]
    fn resizing() {
        if !has_avx2() {
            return;
        }
        for case in 0..400usize {
            let length = 1 + case * 7 % 130;
            let count = 1 + case % 11;
            let src: Vec<u8> = numbers(length * count, 1).iter().map(|n| *n as u8).collect();
            let weights: Vec<i16> =
                numbers(count, 2 + case as u32).iter().map(|n| *n as i16).collect();
            let mut out = vec![0u8; length];
            resize_columns(&src, &weights, 15, &mut out);
            for (x, made) in out.iter().enumerate() {
                assert_eq!(*made, sum(&src[x..], &weights, length, 15));
            }

            let (channels, rows, pixels) = (1 + case % 4, 1 + case / 4 % 4, 1 + case % 37);
            let src: Vec<u8> =
                numbers(channels * pixels * rows, 3).iter().map(|n| *n as u8).collect();
            let mut windows: Vec<(usize, Vec<i16>)> = Vec::new();
            let mut table = RowWeights::new(pixels);
            let mut fits = true;
            for n in numbers(23, case as u32) {
                let start = n as usize % pixels;
                let len = 1 + (n >> 8) as usize % (pixels - start).min(13);
                let weights: Vec<i16> = numbers(len, n).iter().map(|n| *n as i16).collect();
                fits &= table.push(start, &weights);
                windows.push((start, weights));
            }
            if !fits {
                assert!(pixels < 16);
                continue;
            }
            let mut out = vec![0u8; rows * windows.len() * channels];
            resize_rows(&src, rows, channels, &table, 14, &mut out);
            for (at, made) in out.iter().enumerate() {
                let (row, x) = (at / channels / windows.len(), at / channels % windows.len());
                let (start, weights) = &windows[x];
                let first = (row * pixels + start) * channels + at % channels;
                assert_eq!(*made, sum(&src[first..], weights, channels, 14));
            }
        }
    }

    #[test]
    fn alpha() {
        if !has_avx2() {
            return;
        }
        let mut src: Vec<u8> = Vec::new();
        for i in 0..65_539u32 {
            src.extend_from_slice(&[i as u8, !i as u8, (i / 3) as u8, (i >> 8) as u8]);
        }
        let mut out = vec![0u8; src.len()];
        times_alpha(&src, &mut out);
        for (from, to) in src.chunks_exact(4).zip(out.chunks_exact(4)) {
            let part = |color: u8| (u32::from(color) * u32::from(from[3]) * 2 + 255) / 510;
            let wanted = [part(from[0]), part(from[1]), part(from[2]), u32::from(from[3])];
            assert_eq!(wanted, [0, 1, 2, 3usize].map(|i| u32::from(to[i])));
        }

        let mut out = src.clone();
        divide_alpha(&mut out);
        for (from, to) in src.chunks_exact_mut(4).zip(out.chunks_exact(4)) {
            <u8 as crate::resize::Resample>::divide_alpha(from);
            assert_eq!(from, to);
        }
    }

    #[test]
    fn jpeg_lines() {
        if !has_avx2() {
            return;
        }
        let blend = |near: i16, far: i16| (near * 3 + far + 2) >> 2;
        for length in 1..100usize {
            let line = |seed: u32| -> Vec<i16> {
                numbers(length, seed).iter().map(|n| (n & 255) as i16).collect()
            };
            let (a, b, c) = (line(1), line(2), line(3));
            let mut out = vec![0i16; length];
            jpeg_between(&a, &b, &mut out);
            for i in 0..length {
                assert_eq!(out[i], blend(a[i], b[i]));
            }
            let mut out = vec![0i16; length * 2];
            jpeg_widen(&a, &mut out);
            for i in 0..length {
                assert_eq!(out[2 * i], if i == 0 { a[0] } else { blend(a[i], a[i - 1]) });
                let next = if i + 1 == length { a[i] } else { blend(a[i], a[i + 1]) };
                assert_eq!(out[2 * i + 1], next);
            }
            let mut out = vec![0u8; length * 3];
            jpeg_to_rgb(&a, &b, &c, &mut out);
            for i in 0..length {
                let (y, u, v) = (i32::from(a[i]), i32::from(b[i]) - 128, i32::from(c[i]) - 128);
                let shift = |sum: i32| ((sum + 8191) >> 14).clamp(0, 255) as u8;
                assert_eq!(out[i * 3], shift(y * 16384 + v * 22970));
                assert_eq!(out[i * 3 + 1], shift(y * 16384 - v * 11700 - u * 5638));
                assert_eq!(out[i * 3 + 2], shift(y * 16384 + u * 29032));
            }
        }
    }
}
