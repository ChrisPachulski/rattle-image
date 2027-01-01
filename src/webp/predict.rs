//! Guesses blocks of VP8 from the pixels above and to the left of them.
//!
//! The functions work on a block that has a border of one pixel at the top and one at the left.

pub(super) const DC: u8 = 0;
pub(super) const VERTICAL: u8 = 1;
pub(super) const HORIZONTAL: u8 = 2;
/// Each subblock has its own mode, one of those below.
pub(super) const SUBBLOCKS: u8 = 4;

pub(super) const SUB_DC: u8 = 0;
pub(super) const SUB_TRUE_MOTION: u8 = 1;
pub(super) const SUB_VERTICAL: u8 = 2;
pub(super) const SUB_HORIZONTAL: u8 = 3;
const SUB_LEFT_DOWN: u8 = 4;
const SUB_RIGHT_DOWN: u8 = 5;
const SUB_VERTICAL_RIGHT: u8 = 6;
const SUB_VERTICAL_LEFT: u8 = 7;
const SUB_HORIZONTAL_DOWN: u8 = 8;

fn clamp(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

/// `SIZE` is 16 or 8. `above` and `left` say whether there are pixels outside of the block.
pub(super) fn whole<const SIZE: usize, const STRIDE: usize>(
    a: &mut [u8],
    mode: u8,
    above: bool,
    left: bool,
) {
    match mode {
        DC => {
            let mut sum = 0u32;
            let mut shift = if SIZE == 8 { 2u32 } else { 3 };
            if left {
                sum += (1..=SIZE).map(|y| u32::from(a[y * STRIDE])).sum::<u32>();
                shift += 1;
            }
            if above {
                sum += a[1..=SIZE].iter().map(|pixel| u32::from(*pixel)).sum::<u32>();
                shift += 1;
            }
            let average = if left || above { (sum + (1 << (shift - 1))) >> shift } else { 128 };
            for y in 1..=SIZE {
                a[y * STRIDE + 1..][..SIZE].fill(average as u8);
            }
        }
        VERTICAL => {
            for y in 1..=SIZE {
                a.copy_within(1..=SIZE, y * STRIDE + 1);
            }
        }
        HORIZONTAL => {
            for y in 1..=SIZE {
                let pixel = a[y * STRIDE];
                a[y * STRIDE + 1..][..SIZE].fill(pixel);
            }
        }
        _ => {
            let corner = i32::from(a[0]);
            for y in 1..=SIZE {
                let change = i32::from(a[y * STRIDE]) - corner;
                for x in 1..=SIZE {
                    a[y * STRIDE + x] = clamp(change + i32::from(a[x]));
                }
            }
        }
    }
}

/// Guesses the 4x4 pixels at `position`. Some modes need 4 pixels to the right of those above.
pub(super) fn subblock(a: &mut [u8], position: usize, stride: usize, mode: u8) {
    // From the pixel at the bottom left, up to the corner and then to the right.
    let mut e = [0u8; 13];
    for y in 0..4usize {
        e[3 - y] = a[position + y * stride - 1];
    }
    e[4..].copy_from_slice(&a[position - stride - 1..][..9]);
    let two = |i: usize| ((u16::from(e[i]) + u16::from(e[i + 1]) + 1) >> 1) as u8;
    let weigh =
        |a: u8, b: u8, c: u8| ((u16::from(a) + 2 * u16::from(b) + u16::from(c) + 2) >> 2) as u8;
    let three = |i: usize| weigh(e[i], e[i + 1], e[i + 2]);
    // The last pixels of the left side and of the top, as if they went on.
    let (low, far) = (weigh(e[1], e[0], e[0]), weigh(e[11], e[12], e[12]));
    let block: [[u8; 4]; 4] = match mode {
        SUB_DC => {
            let left: u32 = e[..4].iter().map(|pixel| u32::from(*pixel)).sum();
            let above: u32 = e[5..9].iter().map(|pixel| u32::from(*pixel)).sum();
            [[((left + above + 4) >> 3) as u8; 4]; 4]
        }
        SUB_TRUE_MOTION => {
            let mut block = [[0u8; 4]; 4];
            for (y, row) in block.iter_mut().enumerate() {
                let change = i32::from(e[3 - y]) - i32::from(e[4]);
                for (x, pixel) in row.iter_mut().enumerate() {
                    *pixel = clamp(change + i32::from(e[5 + x]));
                }
            }
            block
        }
        SUB_VERTICAL => [[three(4), three(5), three(6), three(7)]; 4],
        SUB_HORIZONTAL => [[three(2); 4], [three(1); 4], [three(0); 4], [low; 4]],
        SUB_LEFT_DOWN => [
            [three(5), three(6), three(7), three(8)],
            [three(6), three(7), three(8), three(9)],
            [three(7), three(8), three(9), three(10)],
            [three(8), three(9), three(10), far],
        ],
        SUB_RIGHT_DOWN => [
            [three(3), three(4), three(5), three(6)],
            [three(2), three(3), three(4), three(5)],
            [three(1), three(2), three(3), three(4)],
            [three(0), three(1), three(2), three(3)],
        ],
        SUB_VERTICAL_RIGHT => [
            [two(4), two(5), two(6), two(7)],
            [three(3), three(4), three(5), three(6)],
            [three(2), two(4), two(5), two(6)],
            [three(1), three(3), three(4), three(5)],
        ],
        SUB_VERTICAL_LEFT => [
            [two(5), two(6), two(7), two(8)],
            [three(5), three(6), three(7), three(8)],
            [two(6), two(7), two(8), three(9)],
            [three(6), three(7), three(8), three(10)],
        ],
        SUB_HORIZONTAL_DOWN => [
            [two(3), three(3), three(4), three(5)],
            [two(2), three(2), two(3), three(3)],
            [two(1), three(1), two(2), three(2)],
            [two(0), three(0), two(1), three(1)],
        ],
        _ => [
            [two(2), three(1), two(1), three(0)],
            [two(1), three(0), two(0), low],
            [two(0), low, e[0], e[0]],
            [e[0]; 4],
        ],
    };
    for (y, row) in block.iter().enumerate() {
        a[position + y * stride..][..4].copy_from_slice(row);
    }
}

/// Adds what the guess is wrong by.
pub(super) fn add_residue(a: &mut [u8], position: usize, stride: usize, residue: &[i32]) {
    for (y, row) in residue.chunks_exact(4).enumerate() {
        for (pixel, change) in a[position + y * stride..][..4].iter_mut().zip(row) {
            *pixel = clamp(*change + i32::from(*pixel));
        }
    }
}
