//! VP8L, the lossless half of WebP, which also compresses alpha channels.

use super::huffman::Code;
use super::transform_lossless::{self as transform, Transform};
use super::{WebpError, corrupt, error};

/// The order in which the lengths of the codes for lengths are written.
const LENGTH_ORDER: [usize; 19] =
    [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// The steps to the left and up of the 120 closest pixels, which have short distances.
#[rustfmt::skip]
const NEARBY: [(i8, i8); 120] = [
    (0, 1),  (1, 0),  (1, 1),  (-1, 1), (0, 2),  (2, 0),  (1, 2),  (-1, 2),
    (2, 1),  (-2, 1), (2, 2),  (-2, 2), (0, 3),  (3, 0),  (1, 3),  (-1, 3),
    (3, 1),  (-3, 1), (2, 3),  (-2, 3), (3, 2),  (-3, 2), (0, 4),  (4, 0),
    (1, 4),  (-1, 4), (4, 1),  (-4, 1), (3, 3),  (-3, 3), (2, 4),  (-2, 4),
    (4, 2),  (-4, 2), (0, 5),  (3, 4),  (-3, 4), (4, 3),  (-4, 3), (5, 0),
    (1, 5),  (-1, 5), (5, 1),  (-5, 1), (2, 5),  (-2, 5), (5, 2),  (-5, 2),
    (4, 4),  (-4, 4), (3, 5),  (-3, 5), (5, 3),  (-5, 3), (0, 6),  (6, 0),
    (1, 6),  (-1, 6), (6, 1),  (-6, 1), (2, 6),  (-2, 6), (6, 2),  (-6, 2),
    (4, 5),  (-4, 5), (5, 4),  (-5, 4), (3, 6),  (-3, 6), (6, 3),  (-6, 3),
    (0, 7),  (7, 0),  (1, 7),  (-1, 7), (5, 5),  (-5, 5), (7, 1),  (-7, 1),
    (4, 6),  (-4, 6), (6, 4),  (-6, 4), (2, 7),  (-2, 7), (7, 2),  (-7, 2),
    (3, 7),  (-3, 7), (7, 3),  (-7, 3), (5, 6),  (-5, 6), (6, 5),  (-6, 5),
    (8, 0),  (4, 7),  (-4, 7), (7, 4),  (-7, 4), (8, 1),  (8, 2),  (6, 6),
    (-6, 6), (8, 3),  (5, 7),  (-5, 7), (7, 5),  (-7, 5), (8, 4),  (6, 7),
    (-6, 7), (7, 6),  (-7, 6), (8, 5),  (7, 7),  (-7, 7), (8, 6),  (8, 7)
];

/// Each group has 5 codes, for green, red, blue, alpha and distances.
const GROUP: usize = 5;
const ALPHABETS: [u16; GROUP] = [256 + 24, 256, 256, 256, 40];

pub(super) struct BitReader<'a> {
    rest: &'a [u8],
    /// May have more than `len` bits, but all those it has are right.
    buffer: u64,
    len: u32,
}

impl<'a> BitReader<'a> {
    pub(super) fn new(data: &'a [u8]) -> BitReader<'a> {
        BitReader { rest: data, buffer: 0, len: 0 }
    }

    /// Makes sure that there are at least 56 bits, if the data goes on for so long.
    #[inline]
    fn fill(&mut self) {
        if self.rest.len() >= 8 {
            let r = self.rest;
            let next = u64::from_le_bytes([r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]]);
            self.buffer |= next << self.len;
            self.rest = &r[((63 - self.len) / 8) as usize..];
            self.len |= 56;
        } else {
            while self.len < 56 && !self.rest.is_empty() {
                self.buffer |= u64::from(self.rest[0]) << self.len;
                self.len += 8;
                self.rest = &self.rest[1..];
            }
        }
    }

    pub(super) fn next_bits(&self) -> u64 {
        self.buffer
    }

    pub(super) fn skip(&mut self, len: u32) -> Result<(), WebpError> {
        if self.len < len {
            return corrupt();
        }
        self.buffer >>= len;
        self.len -= len;
        Ok(())
    }

    /// Reads bits that have to be there already.
    fn take(&mut self, len: u32) -> Result<usize, WebpError> {
        let value = self.buffer & ((1 << len) - 1);
        self.skip(len)?;
        Ok(value as usize)
    }

    fn read(&mut self, len: u32) -> Result<usize, WebpError> {
        if self.len < len {
            self.fill();
        }
        self.take(len)
    }

    /// Reads a length or a distance, of which there is a symbol for its size.
    fn read_distance(&mut self, symbol: u16) -> Result<usize, WebpError> {
        let symbol = usize::from(symbol);
        if symbol < 4 {
            return Ok(symbol + 1);
        }
        let extra = (symbol as u32 - 2) >> 1;
        Ok(((2 + (symbol & 1)) << extra) + self.take(extra)? + 1)
    }
}

/// Recently used colours.
struct ColorCache {
    bits: u32,
    colors: Vec<[u8; 4]>,
}

impl ColorCache {
    fn insert(&mut self, color: [u8; 4]) {
        let [r, g, b, a] = color;
        let index = 0x1e35_a7bdu32.wrapping_mul(u32::from_be_bytes([a, r, g, b]));
        self.colors[(index >> (32 - self.bits)) as usize] = color;
    }
}

/// The codes of an image and what tells which of them are for which pixels.
struct Codes {
    codes: Vec<Code>,
    /// Which group a square of the image has. Empty if there is one for all.
    groups: Vec<u16>,
    bits: u32,
    columns: usize,
}

/// How many squares of this size it takes.
pub(super) fn squares(size: usize, bits: u32) -> usize {
    (size + (1 << bits) - 1) >> bits
}

pub(super) fn color(data: &[u8], index: usize) -> [u8; 4] {
    let pixel = &data[index * 4..][..4];
    [pixel[0], pixel[1], pixel[2], pixel[3]]
}

fn set_color(data: &mut [u8], index: usize, color: [u8; 4]) {
    data[index * 4..][..4].copy_from_slice(&color);
}

/// Decodes a picture of RGBA into `out`.
pub(super) fn decode(
    data: &[u8],
    width: u32,
    height: u32,
    has_header: bool,
    out: &mut [u8],
) -> Result<(), WebpError> {
    let mut bits = BitReader::new(data);
    if has_header {
        let signature = bits.read(8)?;
        if signature != 0x2f {
            return error(format!("Invalid lossless signature: {:x}", signature).as_str());
        }
        let size = (bits.read(14)? as u32 + 1, bits.read(14)? as u32 + 1);
        if size != (width, height) {
            return error("Inconsistent image sizes");
        }
        // Whether alpha is used, which the container says too.
        bits.read(1)?;
        let version = bits.read(3)?;
        if version != 0 {
            return error(format!("Invalid lossless version number: {}", version).as_str());
        }
    }
    let (width, height) = (width as usize, height as usize);
    let mut transforms: Vec<Transform> = Vec::new();
    let mut packed_width = width;
    while bits.read(1)? == 1 {
        let kind = bits.read(2)?;
        if transforms.iter().any(|transform| transform.kind() == kind) {
            return error("Invalid transform");
        }
        let transform = match kind {
            0 | 1 => {
                let square = bits.read(3)? as u32 + 2;
                let columns = squares(packed_width, square);
                let rows = squares(height, square);
                let mut data = vec![0u8; columns * rows * 4];
                decode_image(&mut bits, columns, rows, false, data.as_mut_slice())?;
                if kind == 0 {
                    Transform::Predictor { bits: square, modes: data }
                } else {
                    Transform::Color { bits: square, factors: data }
                }
            }
            2 => Transform::SubtractGreen,
            _ => {
                let count = bits.read(8)? + 1;
                let mut colors = vec![0u8; count * 4];
                decode_image(&mut bits, count, 1, false, colors.as_mut_slice())?;
                for i in 4..colors.len() {
                    colors[i] = colors[i].wrapping_add(colors[i - 4]);
                }
                let bits = match count {
                    0..=2 => 3,
                    3..=4 => 2,
                    5..=16 => 1,
                    _ => 0,
                };
                packed_width = squares(packed_width, bits);
                Transform::Indexed { bits, colors }
            }
        };
        transforms.push(transform);
    }

    let packed_len = packed_width * height * 4;
    decode_image(&mut bits, packed_width, height, true, &mut out[..packed_len])?;
    let mut columns = packed_width;
    for transform in transforms.iter().rev() {
        let pixels = &mut out[..columns * height * 4];
        match transform {
            Transform::Predictor { bits, modes } => {
                transform::predict(pixels, columns, height, *bits, modes.as_slice());
            }
            Transform::Color { bits, factors } => {
                transform::restore_colors(pixels, columns, *bits, factors.as_slice());
            }
            Transform::SubtractGreen => transform::add_green(pixels),
            Transform::Indexed { bits, colors } => {
                columns = width;
                let pixels = &mut out[..width * height * 4];
                transform::look_up(pixels, width, height, *bits, colors.as_slice());
            }
        }
    }
    Ok(())
}

fn decode_image(
    bits: &mut BitReader,
    width: usize,
    height: usize,
    is_main: bool,
    out: &mut [u8],
) -> Result<(), WebpError> {
    let mut cache = None;
    if bits.read(1)? == 1 {
        let cache_bits = bits.read(4)? as u32;
        if !(1..=11).contains(&cache_bits) {
            return error(format!("Invalid color cache bits: {}", cache_bits).as_str());
        }
        cache = Some(ColorCache { bits: cache_bits, colors: vec![[0u8; 4]; 1 << cache_bits] });
    }
    let cache_len = cache.as_ref().map_or(0, |cache| cache.colors.len() as u16);
    let codes = read_codes(bits, width, height, is_main, cache_len)?;
    read_pixels(bits, width, height, &codes, cache, out)
}

fn read_codes(
    bits: &mut BitReader,
    width: usize,
    height: usize,
    is_main: bool,
    cache_len: u16,
) -> Result<Codes, WebpError> {
    let mut result = Codes { codes: Vec::new(), groups: Vec::new(), bits: 0, columns: 1 };
    let mut group_count = 1usize;
    if is_main && bits.read(1)? == 1 {
        result.bits = bits.read(3)? as u32 + 2;
        result.columns = squares(width, result.bits);
        let rows = squares(height, result.bits);
        let mut data = vec![0u8; result.columns * rows * 4];
        decode_image(bits, result.columns, rows, false, data.as_mut_slice())?;
        result.groups =
            data.chunks_exact(4).map(|pixel| u16::from_be_bytes([pixel[0], pixel[1]])).collect();
        let last = result.groups.iter().copied().max().unwrap_or(0);
        group_count = usize::from(last) + 1;
    }
    for _ in 0..group_count {
        for (i, len) in ALPHABETS.iter().enumerate() {
            let len = if i == 0 { *len + cache_len } else { *len };
            result.codes.push(read_code(bits, len)?);
        }
    }
    Ok(result)
}

/// Reads a code for this many symbols.
fn read_code(bits: &mut BitReader, symbol_count: u16) -> Result<Code, WebpError> {
    let is_simple = bits.read(1)? == 1;
    if is_simple {
        let has_two = bits.read(1)? == 1;
        let is_long = bits.read(1)? == 1;
        let zero = bits.read(if is_long { 8 } else { 1 })? as u16;
        if zero >= symbol_count {
            return corrupt();
        }
        if !has_two {
            return Ok(Code::Single(zero));
        }
        let one = bits.read(8)? as u16;
        if one >= symbol_count {
            return corrupt();
        }
        return Ok(Code::of_two(zero, one));
    }

    let mut lengths = [0u8; 19];
    let count = 4 + bits.read(4)?;
    for i in &LENGTH_ORDER[..count] {
        lengths[*i] = bits.read(3)? as u8;
    }
    let code = Code::from_lengths(&lengths)?;

    let symbol_count = usize::from(symbol_count);
    let mut left = symbol_count;
    if bits.read(1)? == 1 {
        let len = 2 + 2 * bits.read(3)? as u32;
        left = bits.read(len)? + 2;
        if left > symbol_count {
            return corrupt();
        }
    }
    let mut lengths: Vec<u8> = Vec::with_capacity(symbol_count);
    let mut previous = 8u8;
    while lengths.len() < symbol_count && left > 0 {
        left -= 1;
        bits.fill();
        let len = code.read(bits)?;
        let (value, repeat) = match len {
            0..=15 => {
                lengths.push(len as u8);
                if len != 0 {
                    previous = len as u8;
                }
                continue;
            }
            16 => (previous, bits.read(2)? + 3),
            17 => (0, bits.read(3)? + 3),
            _ => (0, bits.read(7)? + 11),
        };
        if lengths.len() + repeat > symbol_count {
            return corrupt();
        }
        lengths.resize(lengths.len() + repeat, value);
    }
    lengths.resize(symbol_count, 0);
    Code::from_lengths(lengths.as_slice())
}

fn read_pixels(
    bits: &mut BitReader,
    width: usize,
    height: usize,
    codes: &Codes,
    mut cache: Option<ColorCache>,
    out: &mut [u8],
) -> Result<(), WebpError> {
    let count = width * height;
    let mask = if codes.bits == 0 { usize::MAX } else { (1 << codes.bits) - 1 };
    let mut group = &codes.codes[..GROUP];
    let mut index = 0usize;
    // Where the next square starts, in the row of the current pixel.
    let mut square_end = 0usize;
    while index < count {
        bits.fill();
        if index >= square_end {
            let (x, y) = (index % width, index / width);
            square_end = (x | mask).min(width - 1) + y * width + 1;
            if codes.bits > 0 {
                let square = (y >> codes.bits) * codes.columns + (x >> codes.bits);
                group = &codes.codes[usize::from(codes.groups[square]) * GROUP..][..GROUP];
            }
            // If none of the codes takes any bits, then all pixels of the square are the same.
            if group[..4].iter().all(|code| code.is_single()) {
                let green = group[0].read(bits)?;
                if green < 256 {
                    let red = group[1].read(bits)? as u8;
                    let blue = group[2].read(bits)? as u8;
                    let color = [red, green as u8, blue, group[3].read(bits)? as u8];
                    let end = if codes.bits == 0 { count } else { square_end };
                    for i in index..end {
                        set_color(out, i, color);
                    }
                    if let Some(cache) = cache.as_mut() {
                        cache.insert(color);
                    }
                    index = end;
                    continue;
                }
            }
        }

        let symbol = group[0].read(bits)?;
        if symbol < 256 {
            let red = group[1].read(bits)? as u8;
            let blue = group[2].read(bits)? as u8;
            if bits.len < 15 {
                bits.fill();
            }
            let color = [red, symbol as u8, blue, group[3].read(bits)? as u8];
            set_color(out, index, color);
            if let Some(cache) = cache.as_mut() {
                cache.insert(color);
            }
            index += 1;
        } else if symbol < 256 + 24 {
            // Pixels that there were before.
            let len = bits.read_distance(symbol - 256)?;
            let distance_symbol = group[4].read(bits)?;
            let distance = to_distance(width, bits.read_distance(distance_symbol)?);
            if index < distance || count - index < len {
                return corrupt();
            }
            if distance >= len {
                let start = (index - distance) * 4;
                out.copy_within(start..start + len * 4, index * 4);
            } else {
                for i in index..index + len {
                    let color = color(out, i - distance);
                    set_color(out, i, color);
                }
            }
            // Like image-webp, this does not count repeating the pixel before as using it.
            if distance != 1 {
                if let Some(cache) = cache.as_mut() {
                    for i in index..index + len {
                        cache.insert(color(out, i));
                    }
                }
            }
            index += len;
        } else {
            let Some(cache) = cache.as_ref() else {
                return corrupt();
            };
            set_color(out, index, cache.colors[usize::from(symbol) - 280]);
            index += 1;
            if index < square_end {
                if let Some((len, symbol)) = group[0].peek(bits) {
                    if symbol >= 280 {
                        bits.skip(len)?;
                        set_color(out, index, cache.colors[usize::from(symbol) - 280]);
                        index += 1;
                    }
                }
            }
        }
    }
    Ok(())
}

/// How far back a pixel is.
fn to_distance(width: usize, code: usize) -> usize {
    if code > 120 {
        return code - 120;
    }
    let (left, up) = NEARBY[code - 1];
    let distance = i64::from(left) + i64::from(up) * width as i64;
    distance.max(1) as usize
}
