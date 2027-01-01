//! Smooths the edges between the blocks of VP8.
//!
//! An edge is between the pixels at `point - step` and `point`.

/// How strongly to smooth a macroblock.
#[derive(Clone, Copy)]
pub(super) struct Strength {
    /// Zero for not at all.
    pub(super) level: u8,
    pub(super) interior_limit: u8,
    pub(super) variance_threshold: u8,
    /// Whether the edges between its subblocks need it too.
    pub(super) subblocks: bool,
}

fn clamp(value: i32) -> i32 {
    value.clamp(-128, 127)
}

fn signed(pixel: u8) -> i32 {
    i32::from(pixel) - 128
}

fn pixel(value: i32) -> u8 {
    (clamp(value) + 128) as u8
}

/// Changes the two pixels next to the edge.
fn adjust(pixels: &mut [u8], point: usize, step: usize) {
    let p1 = signed(pixels[point - 2 * step]);
    let p0 = signed(pixels[point - step]);
    let q0 = signed(pixels[point]);
    let q1 = signed(pixels[point + step]);
    let a = clamp(clamp(p1 - q1) + 3 * (q0 - p0));
    let b = clamp(a + 3) >> 3;
    let a = clamp(a + 4) >> 3;
    pixels[point] = pixel(q0 - a);
    pixels[point - step] = pixel(p0 + b);
}

fn is_flat(pixels: &[u8], point: usize, step: usize, limit: u8) -> bool {
    let inner = i32::from(pixels[point - step].abs_diff(pixels[point]));
    let outer = i32::from(pixels[point - 2 * step].abs_diff(pixels[point + step]));
    inner * 2 + outer / 2 <= i32::from(limit)
}

pub(super) fn simple(pixels: &mut [u8], point: usize, step: usize, limit: u8) {
    if is_flat(pixels, point, step, limit) {
        adjust(pixels, point, step);
    }
}

/// How many pixels of an edge are done at once.
pub(super) const LANES: usize = 16;

/// The 4 pixels before an edge and the 4 after it, for each place along the edge.
pub(super) type Lanes = [[u8; LANES]; 8];

fn difference(a: i16, b: i16) -> i16 {
    a.wrapping_sub(b).max(b.wrapping_sub(a))
}

/// All ones if the value is above the limit, and zero if not.
fn is_above(value: i16, limit: i16) -> i16 {
    limit.wrapping_sub(value) >> 15
}

fn clamp16(value: i16) -> i16 {
    value.clamp(-128, 127)
}

/// Smooths up to 16 pixels of an edge between macroblocks, or between subblocks if not `is_outer`.
/// False means that nothing changes.
///
/// It is a few loops without branches, which compilers make vectors of. They are as long as Rattle does
/// that for. In shorter ones the results wait in memory for the next, which costs more than the arithmetic.
///
/// No pixel, times 27 at most, comes near to what 16 bits can hold.
#[inline(never)]
pub(super) fn edge(p: &mut Lanes, limit: u8, strength: &Strength, is_outer: bool) -> bool {
    let limit = i16::from(limit);
    let interior = i16::from(strength.interior_limit);
    let threshold = i16::from(strength.variance_threshold);
    let [p3, p2, p1, p0, q0, q1, q2, q3] = p;

    // All ones for pixels that change, and for those where there is variance.
    let (mut smoothed, mut varies) = ([0i16; LANES], [0i16; LANES]);
    let mut any = 0i16;
    for i in 0..LANES {
        let (a2, b2) = (i16::from(p2[i]), i16::from(q2[i]));
        let (a1, b1) = (i16::from(p1[i]), i16::from(q1[i]));
        let (a0, b0) = (i16::from(p0[i]), i16::from(q0[i]));
        let steep = difference(a0, b0).wrapping_mul(2).wrapping_add(difference(a1, b1) >> 1);
        let middle = difference(a1, a0).max(difference(b1, b0));
        let before = difference(i16::from(p3[i]), a2).max(difference(a2, a1));
        let after = difference(i16::from(q3[i]), b2).max(difference(b2, b1));
        let most = before.max(after).max(middle);
        let changes = !(is_above(steep, limit) | is_above(most, interior));
        smoothed[i] = changes;
        varies[i] = is_above(middle, threshold);
        any |= changes;
    }
    if any == 0 {
        return false;
    }

    // Moves pixels towards or away from white, as far as they go.
    let pixel = |value: i16| value.clamp(0, 255) as u8;
    if !is_outer {
        for i in 0..LANES {
            let (a1, b1) = (i16::from(p1[i]), i16::from(q1[i]));
            let (a0, b0) = (i16::from(p0[i]), i16::from(q0[i]));
            let outer = clamp16(a1.wrapping_sub(b1)) & varies[i];
            let w = clamp16(outer.wrapping_add(b0.wrapping_sub(a0).wrapping_mul(3))) & smoothed[i];
            let a = clamp16(w.wrapping_add(4)) >> 3;
            let half = (a.wrapping_add(1) >> 1) & !varies[i];
            p1[i] = pixel(a1.wrapping_add(half));
            p0[i] = pixel(a0.wrapping_add(clamp16(w.wrapping_add(3)) >> 3));
            q0[i] = pixel(b0.wrapping_sub(a));
            q1[i] = pixel(b1.wrapping_sub(half));
        }
        return true;
    }
    // By how much pixels without variance change, before a weight.
    let mut wide = [0i16; LANES];
    let part = |w: i16, weight: i16| clamp16(w.wrapping_mul(weight).wrapping_add(63) >> 7);
    for i in 0..LANES {
        let (a0, b0) = (i16::from(p0[i]), i16::from(q0[i]));
        let outer = clamp16(i16::from(p1[i]).wrapping_sub(i16::from(q1[i])));
        let w = clamp16(outer.wrapping_add(b0.wrapping_sub(a0).wrapping_mul(3))) & smoothed[i];
        let near = part(w, 27) & !varies[i];
        let a = (clamp16(w.wrapping_add(4)) >> 3) & varies[i];
        let b = (clamp16(w.wrapping_add(3)) >> 3) & varies[i];
        p0[i] = pixel(a0.wrapping_add(b | near));
        q0[i] = pixel(b0.wrapping_sub(a | near));
        wide[i] = w & !varies[i];
    }
    for i in 0..LANES {
        let (next, last) = (part(wide[i], 18), part(wide[i], 9));
        p2[i] = pixel(i16::from(p2[i]).wrapping_add(last));
        p1[i] = pixel(i16::from(p1[i]).wrapping_add(next));
        q1[i] = pixel(i16::from(q1[i]).wrapping_sub(next));
        q2[i] = pixel(i16::from(q2[i]).wrapping_sub(last));
    }
    true
}

/// Swaps the upper bytes of `a` that `mask` leaves out with the lower ones of `b` that it has.
#[inline(always)]
fn swap(a: u64, b: u64, shift: u32, mask: u64) -> (u64, u64) {
    (a & mask | (b & mask) << shift, a >> shift & mask | b & !mask)
}

/// Swaps rows and columns of 8 rows of 8 bytes, the first one of each being the lowest.
pub(super) fn turn([a, b, c, d, e, f, g, h]: [u64; 8]) -> [u64; 8] {
    const HALF: u64 = 0x0000_0000_ffff_ffff;
    const QUARTER: u64 = 0x0000_ffff_0000_ffff;
    const EIGHTH: u64 = 0x00ff_00ff_00ff_00ff;
    let ((a, e), (b, f)) = (swap(a, e, 32, HALF), swap(b, f, 32, HALF));
    let ((c, g), (d, h)) = (swap(c, g, 32, HALF), swap(d, h, 32, HALF));
    let ((a, c), (b, d)) = (swap(a, c, 16, QUARTER), swap(b, d, 16, QUARTER));
    let ((e, g), (f, h)) = (swap(e, g, 16, QUARTER), swap(f, h, 16, QUARTER));
    let ((a, b), (c, d)) = (swap(a, b, 8, EIGHTH), swap(c, d, 8, EIGHTH));
    let ((e, f), (g, h)) = (swap(e, f, 8, EIGHTH), swap(g, h, 8, EIGHTH));
    [a, b, c, d, e, f, g, h]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_rows_into_columns() {
        let number = |y: usize, x: usize| (y * 8 + x) as u8;
        let rows = [0, 1, 2, 3, 4, 5, 6, 7usize]
            .map(|y| u64::from_le_bytes([0, 1, 2, 3, 4, 5, 6, 7usize].map(|x| number(y, x))));
        for (x, column) in turn(rows).iter().enumerate() {
            assert_eq!(column.to_le_bytes(), [0, 1, 2, 3, 4, 5, 6, 7usize].map(|y| number(y, x)));
        }
    }
}
