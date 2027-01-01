//! What was done to pixels to make them compress better, and has to be undone.

pub(super) enum Transform {
    /// Pixels are differences from a guess, which is made in another way in each square.
    Predictor {
        bits: u32,
        modes: Vec<u8>,
    },
    /// Red and blue are differences from a part of the other colours.
    Color {
        bits: u32,
        factors: Vec<u8>,
    },
    SubtractGreen,
    /// The green ones are places in a table, up to `1 << bits` of them in one pixel.
    Indexed {
        bits: u32,
        colors: Vec<u8>,
    },
}

impl Transform {
    pub(super) fn kind(&self) -> usize {
        match self {
            Transform::Predictor { .. } => 0,
            Transform::Color { .. } => 1,
            Transform::SubtractGreen => 2,
            Transform::Indexed { .. } => 3,
        }
    }
}

fn average(a: u8, b: u8) -> u8 {
    ((u16::from(a) + u16::from(b)) / 2) as u8
}

fn clamp(value: i16) -> u8 {
    value.clamp(0, 255) as u8
}

/// Adds to each byte what `guess` makes of those of the pixels to the left, above, above and to the
/// left, and above and to the right.
#[inline]
fn add_guesses<F>(data: &mut [u8], start: usize, end: usize, row_len: usize, guess: F)
where
    F: Fn(u8, u8, u8, u8) -> u8,
{
    for i in start..end {
        let above = i - row_len;
        let guess = guess(data[i - 4], data[above], data[above - 4], data[above + 4]);
        data[i] = data[i].wrapping_add(guess);
    }
}

/// Adds the left or the upper pixel, whichever is further from the one between them.
fn add_selected(data: &mut [u8], start: usize, end: usize, row_len: usize) {
    for i in (start..end).step_by(4) {
        let (mut by_left, mut by_above) = (0i16, 0i16);
        for c in i..i + 4 {
            let corner = i16::from(data[c - row_len - 4]);
            by_left += (i16::from(data[c - row_len]) - corner).abs();
            by_above += (i16::from(data[c - 4]) - corner).abs();
        }
        let back = if by_left < by_above { 4 } else { row_len };
        for c in i..i + 4 {
            data[c] = data[c].wrapping_add(data[c - back]);
        }
    }
}

pub(super) fn predict(data: &mut [u8], width: usize, height: usize, bits: u32, modes: &[u8]) {
    let row_len = width * 4;
    let columns = super::lossless::squares(width, bits);
    // The first row and column do not have all of those pixels and use the one that there is.
    data[3] = data[3].wrapping_add(255);
    for i in 4..row_len {
        data[i] = data[i].wrapping_add(data[i - 4]);
    }
    for y in 1..height {
        for i in y * row_len..y * row_len + 4 {
            data[i] = data[i].wrapping_add(data[i - row_len]);
        }
        for column in 0..columns {
            let mode = modes[((y >> bits) * columns + column) * 4 + 1];
            let start = y * row_len + (column << bits).max(1) * 4;
            let end = y * row_len + ((column + 1) << bits).min(width) * 4;
            match mode {
                0 => {
                    for alpha in data[start.min(end)..end].iter_mut().skip(3).step_by(4) {
                        *alpha = alpha.wrapping_add(255);
                    }
                }
                1 => add_guesses(data, start, end, row_len, |left, _, _, _| left),
                2 => add_guesses(data, start, end, row_len, |_, above, _, _| above),
                3 => add_guesses(data, start, end, row_len, |_, _, _, right| right),
                4 => add_guesses(data, start, end, row_len, |_, _, corner, _| corner),
                5 => add_guesses(data, start, end, row_len, |left, above, _, right| {
                    average(average(left, right), above)
                }),
                6 => add_guesses(data, start, end, row_len, |left, _, corner, _| {
                    average(left, corner)
                }),
                7 => {
                    add_guesses(data, start, end, row_len, |left, above, _, _| average(left, above))
                }
                8 => add_guesses(data, start, end, row_len, |_, above, corner, _| {
                    average(corner, above)
                }),
                9 => add_guesses(data, start, end, row_len, |_, above, _, right| {
                    average(above, right)
                }),
                10 => add_guesses(data, start, end, row_len, |left, above, corner, right| {
                    average(average(left, corner), average(above, right))
                }),
                11 => add_selected(data, start, end, row_len),
                12 => add_guesses(data, start, end, row_len, |left, above, corner, _| {
                    clamp(i16::from(left) + i16::from(above) - i16::from(corner))
                }),
                13 => add_guesses(data, start, end, row_len, |left, above, corner, _| {
                    let middle = i16::from(average(left, above));
                    clamp(middle + (middle - i16::from(corner)) / 2)
                }),
                _ => {}
            }
        }
    }
}

fn part(factor: u8, color: u8) -> u8 {
    (i32::from(factor as i8) * i32::from(color as i8) >> 5) as u8
}

pub(super) fn restore_colors(data: &mut [u8], width: usize, bits: u32, factors: &[u8]) {
    let columns = super::lossless::squares(width, bits);
    for (y, row) in data.chunks_exact_mut(width * 4).enumerate() {
        let factors = &factors[(y >> bits) * columns * 4..];
        for (pixels, factors) in row.chunks_mut(4 << bits).zip(factors.chunks_exact(4)) {
            for pixel in pixels.chunks_exact_mut(4) {
                pixel[0] = pixel[0].wrapping_add(part(factors[2], pixel[1]));
                pixel[2] = pixel[2]
                    .wrapping_add(part(factors[1], pixel[1]))
                    .wrapping_add(part(factors[0], pixel[0]));
            }
        }
    }
}

pub(super) fn add_green(data: &mut [u8]) {
    for pixel in data.chunks_exact_mut(4) {
        pixel[0] = pixel[0].wrapping_add(pixel[1]);
        pixel[2] = pixel[2].wrapping_add(pixel[1]);
    }
}

/// Replaces places in the table by their colours. Those after the end of the table are transparent.
pub(super) fn look_up(data: &mut [u8], width: usize, height: usize, bits: u32, colors: &[u8]) {
    let mut table = [[0u8; 4]; 256];
    for (entry, color) in table.iter_mut().zip(colors.chunks_exact(4)) {
        entry.copy_from_slice(color);
    }
    let packed_width = super::lossless::squares(width, bits);
    let place_bits = 8 >> bits;
    let mask = (1usize << place_bits) - 1;
    // Rows get longer where they are, so the last one has to be first.
    let mut places = vec![0u8; packed_width];
    for y in (0..height).rev() {
        let packed = data[y * packed_width * 4..].chunks_exact(4);
        for (place, pixel) in places.iter_mut().zip(packed) {
            *place = pixel[1];
        }
        for (x, pixel) in data[y * width * 4..][..width * 4].chunks_exact_mut(4).enumerate() {
            let place = usize::from(places[x >> bits]) >> ((x & ((1 << bits) - 1)) * place_bits);
            pixel.copy_from_slice(&table[place & mask]);
        }
    }
}
