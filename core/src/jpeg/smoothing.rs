//! Progressive images of which scans are missing: coefficients that are not there yet are guessed from the
//! blocks around, as libjpeg does.

use super::components::Component;

/// The first places in zigzag order.
const PLACES: [usize; 10] = [0, 1, 8, 16, 9, 2, 3, 10, 17, 24];

/// What each of the DC coefficients of five by five blocks counts for a coefficient.
type Weights = [i32; 25];

const NONE: Weights = [0; 25];
/// If nothing but DC coefficients is there.
#[rustfmt::skip]
const FOR_DC_ONLY: [Weights; 10] = [
    [-2, -6, -8, -6, -2, -6, 6, 42, 6, -6, -8, 42, 152, 42, -8, -6, 6, 42, 6, -6, -2, -6, -8, -6, -2],
    [-1, -1, 0, 1, 1, -3, 13, 0, -13, 3, -3, 38, 0, -38, 3, -3, 13, 0, -13, 3, -1, -1, 0, 1, 1],
    [-1, -3, -3, -3, -1, -1, 13, 38, 13, -1, 0, 0, 0, 0, 0, 1, -13, -38, -13, 1, 1, 3, 3, 3, 1],
    [0, 0, 1, 0, 0, 0, 2, 7, 2, 0, 0, -5, -14, -5, 0, 0, 2, 7, 2, 0, 0, 0, 1, 0, 0],
    [-1, 0, 0, 0, 1, 0, 9, 0, -9, 0, 0, 0, 0, 0, 0, 0, -9, 0, 9, 0, 1, 0, 0, 0, -1],
    [0, 0, 0, 0, 0, 0, 2, -5, 2, 0, 1, 7, -14, 7, 1, 0, 2, -5, 2, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 1, 0, -1, 0, 0, 2, 0, -2, 0, 0, 1, 0, -1, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 1, -3, 1, 0, 0, 0, 0, 0, 0, 0, -1, 3, -1, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 1, 0, -1, 0, 0, -3, 0, 3, 0, 0, 1, 0, -1, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 1, 2, 1, 0, 0, 0, 0, 0, 0, 0, -1, -2, -1, 0, 0, 0, 0, 0, 0],
];
#[rustfmt::skip]
const FOR_SOME_AC: [Weights; 10] = [
    NONE,
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -7, 50, 0, -50, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, -7, 0, 0, 0, 0, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, -50, 0, 0, 0, 0, 7, 0, 0],
    [0, 0, -1, 0, 0, 0, 0, 13, 0, 0, 0, 0, -24, 0, 0, 0, 0, 13, 0, 0, 0, 0, -1, 0, 0],
    [0, -1, 0, 1, 0, -1, 10, 0, -10, 1, 0, 0, 0, 0, 0, 1, -10, 0, 10, -1, 0, 1, 0, -1, 0],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -1, 13, -24, 13, -1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    NONE,
    NONE,
    NONE,
    NONE,
];

/// Whether all that is needed for guesses is there, and anything is missing.
pub(super) fn can_smooth(components: &[Component]) -> bool {
    let is_ready = |c: &Component| {
        c.last_bits[0] >= 0 && PLACES.iter().all(|place| c.quantization_table[*place] != 0)
    };
    components.iter().all(is_ready)
        && components.iter().any(|c| c.last_bits[1..10].iter().any(|bits| *bits != 0))
}

/// A component.
pub(super) struct Smoothing<'a> {
    pub(super) blocks: &'a [i16],
    /// How many blocks there are in a line, and how many of them and of the lines are in the image.
    pub(super) stride: usize,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) vertical_sample: usize,
    pub(super) mcu_rows: usize,
    /// The bit of each coefficient that was read last, or -1.
    pub(super) bits: [i8; 10],
    pub(super) steps: &'a [i32; 64],
}

impl Smoothing<'_> {
    /// Fills in coefficients of a dequantized block that are zero because they may be missing.
    pub(super) fn apply(&self, x: usize, y: usize, block: &mut [i32; 64]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let has_only_dc = self.bits[1..].iter().all(|bits| *bits == -1);
        if !has_only_dc && self.bits[1..6].iter().all(|bits| *bits == 0) {
            return;
        }
        let around = self.dc_around(x, y);
        let weights = if has_only_dc { &FOR_DC_ONLY } else { &FOR_SOME_AC };
        for (index, (place, weights)) in PLACES.iter().zip(weights).enumerate() {
            let is_wanted = match index {
                0 => has_only_dc,
                _ => self.bits[index] != 0 && block[*place] == 0 && (has_only_dc || index < 6),
            };
            if !is_wanted {
                continue;
            }
            let sum: i32 = weights.iter().zip(around.iter()).map(|(w, dc)| w * dc).sum();
            let step = i64::from(self.steps[*place]);
            let sum = i64::from(self.steps[0]) * i64::from(sum);
            let mut guess = (sum.abs() + (step << 7)) / (step << 8);
            if index != 0 && self.bits[index] > 0 {
                // It cannot be larger, or the scans until now would have some of it.
                guess = guess.min((1i64 << self.bits[index]) - 1);
            }
            let guess = if sum < 0 { -guess } else { guess };
            block[*place] = i32::from(guess as i16) * self.steps[*place];
        }
    }

    /// The DC coefficients of the block and the two around it in each direction, or the nearest ones.
    fn dc_around(&self, x: usize, y: usize) -> [i32; 25] {
        // In the last row of MCUs, the blocks below the image count as well.
        let mcu_row = y / self.vertical_sample;
        let down = self.vertical_sample.min(self.height - mcu_row * self.vertical_sample);
        let line = mcu_row * down + y % self.vertical_sample;
        let lines = down * self.mcu_rows;
        let above = if line > 0 { y - 1 } else { y };
        let below = if line + 1 < lines { y + 1 } else { y };
        let rows = [
            if line > 1 { y - 2 } else { above },
            above,
            y,
            below,
            if line + 2 < lines { y + 2 } else { below },
        ];
        let last = self.width - 1;
        let columns =
            [x.saturating_sub(2), x.saturating_sub(1), x, (x + 1).min(last), (x + 2).min(last)];
        let mut around = [0i32; 25];
        for (around, row) in around.chunks_exact_mut(5).zip(rows) {
            for (dc, column) in around.iter_mut().zip(columns) {
                *dc = self
                    .blocks
                    .get((row * self.stride + column) * 64)
                    .map_or(0, |dc| i32::from(*dc));
            }
        }
        around
    }
}
