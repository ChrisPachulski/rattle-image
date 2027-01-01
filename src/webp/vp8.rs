//! VP8, the lossy half of WebP, of which only key frames are used.

use super::bits::{BoolDecoder, State};
use super::filter::{self, Strength};
use super::predict;
use super::tables::{
    AC_STEPS, DC_STEPS, SUBBLOCK_MODE_PROBABILITIES, TOKEN_PROBABILITIES,
    TOKEN_UPDATE_PROBABILITIES, TokenProbabilities,
};
use super::transform::{inverse_cosine, inverse_walsh_hadamard};
use super::yuv::{Picture, Rows};
use super::{Input, WebpError, error, hex, wrong_size};

// Trees as `BoolDecoder::tree` wants them.
const SEGMENT_TREE: [i8; 6] = [2, 4, 0, -1, -2, -3];
const LUMA_TREE: [i8; 8] = [-4, 2, 4, 6, 0, -1, -2, -3];
const LUMA_PROBABILITIES: [u8; 4] = [145, 156, 163, 128];
const CHROMA_TREE: [i8; 6] = [0, 2, -1, 4, -2, -3];
const CHROMA_PROBABILITIES: [u8; 3] = [142, 114, 183];
const SUBBLOCK_TREE: [i8; 18] = [0, 2, -1, 4, -2, 6, 8, 12, -3, 10, -5, -6, -4, 14, -7, 16, -8, -9];

/// The lowest value of each range, and the probabilities of the bits that say which one it is.
const RANGES: [(i32, &[u8]); 6] = [
    (5, &[159]),
    (7, &[165, 145]),
    (11, &[173, 148, 140]),
    (19, &[176, 155, 140, 135]),
    (35, &[180, 157, 141, 134, 130]),
    (67, &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129]),
];

const BANDS: [usize; 16] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7];
const ZIGZAG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

/// By what the first coefficient of a block, and the others, are multiplied.
#[derive(Clone, Copy, Default)]
struct Steps {
    dc: i32,
    ac: i32,
}

/// What a part of the macroblocks has in common.
#[derive(Clone, Copy, Default)]
struct Segment {
    /// Whether the two levels are added to those of the picture.
    is_relative: bool,
    quantizer: i32,
    filter_level: i32,
    y: Steps,
    y2: Steps,
    uv: Steps,
}

/// What the next macroblocks have to know of one.
#[derive(Clone, Copy, Default)]
struct Neighbour {
    /// The modes of its 4 outer subblocks.
    modes: [u8; 4],
    /// Whether its outer blocks have coefficients: that of the averages, 4 of brightness, and 2 for
    /// each colour.
    has_coefficients: [u8; 9],
}

struct Macroblock {
    segment: usize,
    is_skipped: bool,
    luma_mode: u8,
    modes: [u8; 16],
    chroma_mode: u8,
}

struct Header {
    has_segments: bool,
    updates_segments: bool,
    segments: [Segment; 4],
    segment_probabilities: [u8; 3],
    is_simple_filter: bool,
    filter_level: i32,
    sharpness: u8,
    adjusts_filter: bool,
    /// What is added to the filter level of all macroblocks, and of those with modes by subblock.
    filter_change: i32,
    subblock_filter_change: i32,
    token_probabilities: TokenProbabilities,
    skip_probability: Option<u8>,
}

fn step(steps: &[i16; 128], index: i32) -> i32 {
    i32::from(steps[index.clamp(0, 127) as usize])
}

impl Header {
    fn read_segments(&mut self, bits: &mut BoolDecoder) -> Result<(), WebpError> {
        self.updates_segments = bits.flag();
        let updates_levels = bits.flag();
        if updates_levels {
            let is_absolute = bits.flag();
            for segment in &mut self.segments {
                segment.is_relative = !is_absolute;
            }
            for segment in &mut self.segments {
                segment.quantizer = bits.optional_signed(7);
            }
            for segment in &mut self.segments {
                segment.filter_level = bits.optional_signed(6);
            }
        }
        if self.updates_segments {
            for probability in &mut self.segment_probabilities {
                *probability = if bits.flag() { bits.literal(8) } else { 255 };
            }
        }
        bits.check()
    }

    fn read_filter_changes(&mut self, bits: &mut BoolDecoder) -> Result<(), WebpError> {
        if bits.flag() {
            let mut changes = [0i32; 8];
            for change in &mut changes {
                *change = bits.optional_signed(6);
            }
            // The others are for frames that build on another one.
            self.filter_change = changes[0];
            self.subblock_filter_change = changes[4];
        }
        bits.check()
    }

    fn read_steps(&mut self, bits: &mut BoolDecoder) -> Result<(), WebpError> {
        let level = i32::from(bits.literal(7));
        let y_dc = bits.optional_signed(4);
        let y2_dc = bits.optional_signed(4);
        let y2_ac = bits.optional_signed(4);
        let uv_dc = bits.optional_signed(4);
        let uv_ac = bits.optional_signed(4);
        for segment in &mut self.segments {
            let base = match (self.has_segments, segment.is_relative) {
                (false, _) => level,
                (true, true) => level + segment.quantizer,
                (true, false) => segment.quantizer,
            };
            segment.y = Steps { dc: step(&DC_STEPS, base + y_dc), ac: step(&AC_STEPS, base) };
            segment.y2 = Steps {
                dc: step(&DC_STEPS, base + y2_dc) * 2,
                ac: (step(&AC_STEPS, base + y2_ac) * 155 / 100).max(8),
            };
            segment.uv = Steps {
                dc: step(&DC_STEPS, base + uv_dc).min(132),
                ac: step(&AC_STEPS, base + uv_ac),
            };
        }
        bits.check()
    }

    fn read_token_probabilities(&mut self, bits: &mut BoolDecoder) -> Result<(), WebpError> {
        for (kinds, updates) in
            self.token_probabilities.iter_mut().zip(TOKEN_UPDATE_PROBABILITIES.iter())
        {
            for (bands, updates) in kinds.iter_mut().zip(updates.iter()) {
                for (counts, updates) in bands.iter_mut().zip(updates.iter()) {
                    for (probability, update) in counts.iter_mut().zip(updates.iter()) {
                        if bits.bit(*update) {
                            *probability = bits.literal(8);
                        }
                    }
                }
            }
        }
        bits.check()
    }

    fn strength(&self, block: &Macroblock, has_coefficients: bool) -> Strength {
        let mut level = self.filter_level;
        let by_subblock = block.luma_mode == predict::SUBBLOCKS;
        if level > 0 {
            if self.has_segments {
                let segment = &self.segments[block.segment];
                level = segment.filter_level + if segment.is_relative { level } else { 0 };
            }
            level = level.clamp(0, 63);
            if self.adjusts_filter {
                level += self.filter_change;
                if by_subblock {
                    level += self.subblock_filter_change;
                }
            }
        }
        let level = level.clamp(0, 63) as u8;
        let mut interior_limit = level;
        if self.sharpness > 0 {
            interior_limit >>= if self.sharpness > 4 { 2u32 } else { 1 };
            interior_limit = interior_limit.min(9 - self.sharpness);
        }
        Strength {
            level,
            interior_limit: interior_limit.max(1),
            variance_threshold: if level >= 40 { 2 } else { u8::from(level >= 15) },
            subblocks: by_subblock || has_coefficients,
        }
    }
}

/// Reads a value of 2 or more. From 5 on it is one of 6 ranges, and bits that say which one of it.
fn read_large(bits: &mut BoolDecoder, state: &mut State, p: &[u8; 11]) -> i32 {
    if !bits.bit_of(state, p[3]) {
        if !bits.bit_of(state, p[4]) {
            return 2;
        }
        return 3 + i32::from(bits.bit_of(state, p[5]));
    }
    let range = if !bits.bit_of(state, p[6]) {
        usize::from(bits.bit_of(state, p[7]))
    } else if !bits.bit_of(state, p[8]) {
        2 + usize::from(bits.bit_of(state, p[9]))
    } else {
        4 + usize::from(bits.bit_of(state, p[10]))
    };
    let (lowest, extra) = RANGES[range];
    lowest + extra.iter().fold(0i32, |sum, p| 2 * sum + i32::from(bits.bit_of(state, *p)))
}

/// Reads the coefficients of a block from `first` on. `context` is how many of its two neighbours
/// have some. Returns whether this one has.
fn read_block(
    bits: &mut BoolDecoder,
    probabilities: &[[[u8; 11]; 3]; 8],
    context: u8,
    first: usize,
    steps: Steps,
    block: &mut [i32],
) -> Result<bool, WebpError> {
    let mut context = usize::from(context);
    let mut has_coefficients = false;
    let mut state = bits.state();
    // There is no end after a zero.
    let mut can_end = true;
    for i in first..16 {
        let p = &probabilities[BANDS[i]][context];
        if can_end && !bits.bit_of(&mut state, p[0]) {
            break;
        }
        has_coefficients = true;
        if !bits.bit_of(&mut state, p[1]) {
            can_end = false;
            context = 0;
            continue;
        }
        can_end = true;
        let mut value = 1i32;
        context = 1;
        if bits.bit_of(&mut state, p[2]) {
            value = read_large(bits, &mut state, p);
            context = 2;
        }
        if bits.bit_of(&mut state, 128) {
            value = -value;
        }
        block[ZIGZAG[i]] = value * if i == 0 { steps.dc } else { steps.ac };
    }
    bits.set_state(state);
    bits.check()?;
    Ok(has_coefficients)
}

/// Puts the border around a block of `SIZE` pixels, whose rows are `STRIDE` apart.
fn set_border<const SIZE: usize, const STRIDE: usize>(
    block: &mut [u8],
    above: Option<&[u8]>,
    left: Option<&[u8]>,
) {
    match above {
        Some(pixels) => block[1..=SIZE].copy_from_slice(&pixels[..SIZE]),
        None => block[1..STRIDE].fill(127),
    }
    for y in 0..SIZE {
        block[(y + 1) * STRIDE] = left.map_or(129, |pixels| pixels[y + 1]);
    }
    block[0] = match (above, left) {
        (None, _) => 127,
        (_, None) => 129,
        (_, Some(pixels)) => pixels[0],
    };
}

/// One of the three planes while it is decoded. Only the last two rows of macroblocks are kept: smoothing
/// an edge changes pixels above it, and after that the upper one is not needed any more.
///
/// A macroblock has `SIZE` pixels, 16 or 8. That is a constant so that nothing divides by it at run time.
struct Plane<const SIZE: usize> {
    stride: usize,
    pixels: Vec<u8>,
    /// The last row of the macroblocks above, before edges are smoothed.
    above: Vec<u8>,
    /// The last column of the macroblock to the left, after the pixel above it.
    left: [u8; 17],
}

impl<const SIZE: usize> Plane<SIZE> {
    fn new(columns: usize) -> Plane<SIZE> {
        let stride = SIZE * columns;
        Plane {
            stride,
            pixels: vec![0u8; stride * SIZE * 2],
            above: vec![0u8; stride],
            left: [0u8; 17],
        }
    }

    /// Makes room for another row of macroblocks.
    fn advance(&mut self) {
        self.pixels.copy_within(self.stride * SIZE.., 0);
    }

    /// `len` pixels of row `y` of the picture, while row `row` of the macroblocks is the last one.
    fn line(&self, row: usize, y: usize, len: usize) -> &[u8] {
        &self.pixels[(y + SIZE - row * SIZE) * self.stride..][..len]
    }

    fn set_border<const STRIDE: usize>(&self, block: &mut [u8], column: usize, row: usize) {
        let above = &self.above[column * SIZE..];
        let above = if row > 0 { Some(above) } else { None };
        let left = if column > 0 { Some(self.left.as_slice()) } else { None };
        set_border::<SIZE, STRIDE>(block, above, left);
    }

    /// Takes a finished block with its border.
    fn store<const STRIDE: usize>(&mut self, block: &[u8], column: usize) {
        for y in 0..=SIZE {
            self.left[y] = block[y * STRIDE + SIZE];
        }
        self.above[column * SIZE..][..SIZE].copy_from_slice(&block[SIZE * STRIDE + 1..][..SIZE]);
        for y in 0..SIZE {
            let start = (SIZE + y) * self.stride + column * SIZE;
            self.pixels[start..][..SIZE].copy_from_slice(&block[(y + 1) * STRIDE + 1..][..SIZE]);
        }
    }

    /// Takes 8 rows of the macroblock's width.
    fn take_rows(&self, first: usize, lanes: &mut filter::Lanes) {
        for (y, lanes) in lanes.iter_mut().enumerate() {
            lanes[..SIZE].copy_from_slice(&self.pixels[first + y * self.stride..][..SIZE]);
        }
    }

    /// Puts back those that can have changed, which the first and last can't.
    fn put_rows(&mut self, first: usize, lanes: &filter::Lanes) {
        for (y, lanes) in lanes.iter().enumerate().take(7).skip(1) {
            self.pixels[first + y * self.stride..][..SIZE].copy_from_slice(&lanes[..SIZE]);
        }
    }

    /// The same for 8 columns of its height.
    fn take_columns(&self, first: usize, lanes: &mut filter::Lanes) {
        for half in 0..SIZE / 8 {
            let mut rows = [0u64; 8];
            for (y, row) in rows.iter_mut().enumerate() {
                let pixels = &self.pixels[first + (half * 8 + y) * self.stride..][..8];
                *row = u64::from_le_bytes(pixels.try_into().expect("has 8"));
            }
            for (lanes, column) in lanes.iter_mut().zip(filter::turn(rows)) {
                lanes[half * 8..][..8].copy_from_slice(&column.to_le_bytes());
            }
        }
    }

    fn put_columns(&mut self, first: usize, lanes: &filter::Lanes) {
        for half in 0..SIZE / 8 {
            let mut columns = [0u64; 8];
            for (column, lanes) in columns.iter_mut().zip(lanes) {
                let pixels = &lanes[half * 8..][..8];
                *column = u64::from_le_bytes(pixels.try_into().expect("has 8"));
            }
            for (y, row) in filter::turn(columns).iter().enumerate() {
                let start = first + (half * 8 + y) * self.stride;
                self.pixels[start..][..8].copy_from_slice(&row.to_le_bytes());
            }
        }
    }

    /// Smooths the edges of a macroblock and those inside it.
    fn smooth(&mut self, column: usize, row: usize, is_simple: bool, strength: &Strength) {
        let inner_limit = strength.level * 2 + strength.interior_limit;
        let outer_limit = inner_limit + 4;
        let start = (self.stride + column) * SIZE;
        // First the edges with pixels to their left and right, then those with pixels above and below.
        let directions = [(column, 1, self.stride), (row, self.stride, 1)];
        for (place, across, along) in directions {
            for edge in (0..SIZE).step_by(4) {
                if edge == 0 && place == 0 || edge > 0 && !strength.subblocks {
                    continue;
                }
                let limit = if edge == 0 { outer_limit } else { inner_limit };
                let point = start + edge * across;
                if is_simple {
                    for i in 0..SIZE {
                        filter::simple(&mut self.pixels, point + i * along, across, limit);
                    }
                    continue;
                }
                let first = point - 4 * across;
                let mut lanes = [[0u8; filter::LANES]; 8];
                if across == 1 {
                    self.take_columns(first, &mut lanes);
                } else {
                    self.take_rows(first, &mut lanes);
                }
                if filter::edge(&mut lanes, limit, strength, edge == 0) {
                    if across == 1 {
                        self.put_columns(first, &lanes);
                    } else {
                        self.put_rows(first, &lanes);
                    }
                }
            }
        }
    }
}

/// A row of brightness with its border and 4 more pixels, which some modes look at.
const LUMA_STRIDE: usize = 21;
const CHROMA_STRIDE: usize = 9;

struct Decoder<'a> {
    header: Header,
    bits: BoolDecoder<'a>,
    columns: usize,
    above: Vec<Neighbour>,
    left: Neighbour,
    y: Plane<16>,
    u: Plane<8>,
    v: Plane<8>,
}

impl Decoder<'_> {
    fn read_macroblock(&mut self, column: usize) -> Result<Macroblock, WebpError> {
        let (bits, header) = (&mut self.bits, &self.header);
        let mut segment = 0;
        if header.has_segments && header.updates_segments {
            segment = usize::from(bits.tree(&SEGMENT_TREE, &header.segment_probabilities));
        }
        let is_skipped = match header.skip_probability {
            Some(probability) => bits.bit(probability),
            None => false,
        };
        let luma_mode = bits.tree(&LUMA_TREE, &LUMA_PROBABILITIES);
        let mut modes = [0u8; 16];
        let above = &mut self.above[column];
        if luma_mode == predict::SUBBLOCKS {
            for (i, mode) in modes.iter_mut().enumerate() {
                let (above, left) = (&mut above.modes[i % 4], &mut self.left.modes[i / 4]);
                let probabilities =
                    &SUBBLOCK_MODE_PROBABILITIES[usize::from(*above)][usize::from(*left)];
                *mode = bits.tree(&SUBBLOCK_TREE, probabilities);
                *above = *mode;
                *left = *mode;
            }
        } else {
            let mode = match luma_mode {
                predict::DC => predict::SUB_DC,
                predict::VERTICAL => predict::SUB_VERTICAL,
                predict::HORIZONTAL => predict::SUB_HORIZONTAL,
                _ => predict::SUB_TRUE_MOTION,
            };
            above.modes = [mode; 4];
            self.left.modes = [mode; 4];
        }
        let chroma_mode = bits.tree(&CHROMA_TREE, &CHROMA_PROBABILITIES);
        bits.check()?;
        Ok(Macroblock { segment, is_skipped, luma_mode, modes, chroma_mode })
    }

    /// Reads by how much the guesses are wrong: 16 blocks of brightness and 4 for each colour.
    /// Returns a bit for each block that says whether it is.
    fn read_residue(
        &mut self,
        bits: &mut BoolDecoder,
        column: usize,
        block: &Macroblock,
        blocks: &mut [i32; 384],
    ) -> Result<u32, WebpError> {
        let segment = self.header.segments[block.segment];
        let probabilities = &self.header.token_probabilities;
        let above = &mut self.above[column].has_coefficients;
        let left = &mut self.left.has_coefficients;
        let (kind, first) = if block.luma_mode == predict::SUBBLOCKS {
            (3, 0)
        } else {
            let mut averages = [0i32; 16];
            let context = above[0] + left[0];
            let has_some =
                read_block(bits, &probabilities[1], context, 0, segment.y2, &mut averages)?;
            above[0] = u8::from(has_some);
            left[0] = u8::from(has_some);
            inverse_walsh_hadamard(&mut averages);
            for (block, average) in blocks.chunks_exact_mut(16).zip(averages.iter()) {
                block[0] = *average;
            }
            (0, 1)
        };
        let mut wrong = 0u32;
        // For each plane its first context, how many blocks it has in a row, and its first block.
        let planes = [
            (1, 4, 0, kind, first, segment.y),
            (5, 2, 16, 2, 0, segment.uv),
            (7, 2, 20, 2, 0, segment.uv),
        ];
        for (contexts, size, start, kind, first, steps) in planes {
            // All of these are 2 or 4 in a row.
            for (y, x) in (0..size).flat_map(|y| (0..size).map(move |x| (y, x))) {
                let i = y * size + x;
                let (above, left) = (&mut above[contexts + x], &mut left[contexts + y]);
                let block = &mut blocks[(start + i) * 16..][..16];
                let context = *above + *left;
                let has_some =
                    read_block(bits, &probabilities[kind], context, first, steps, block)?;
                if has_some {
                    wrong |= 1 << (start + i);
                    inverse_cosine(block);
                } else if block[0] != 0 {
                    wrong |= 1 << (start + i);
                    // With only an average, the transform makes this everywhere.
                    let average = ((i64::from(block[0]) + 4) >> 3) as i32;
                    block.fill(average);
                }
                *above = u8::from(has_some);
                *left = u8::from(has_some);
            }
        }
        Ok(wrong)
    }

    /// `wrong` has a bit for each block that says whether there is something in `residue`.
    fn draw_luma(
        &mut self,
        column: usize,
        row: usize,
        block: &Macroblock,
        wrong: u32,
        residue: &[i32],
    ) {
        const STRIDE: usize = LUMA_STRIDE;
        let mut pixels = [0u8; 17 * STRIDE];
        self.y.set_border::<STRIDE>(&mut pixels, column, row);
        if row > 0 {
            let next = (column + 1) * 16;
            if column + 1 < self.columns {
                pixels[17..STRIDE].copy_from_slice(&self.y.above[next..][..4]);
            } else {
                pixels[17..STRIDE].fill(self.y.above[next - 1]);
            }
        }
        // Subblocks further down have those to the right of the macroblock's top too.
        for y in [4, 8, 12] {
            pixels.copy_within(17..STRIDE, y * STRIDE + 17);
        }
        let by_subblock = block.luma_mode == predict::SUBBLOCKS;
        if !by_subblock {
            predict::whole::<16, STRIDE>(&mut pixels, block.luma_mode, row > 0, column > 0);
        }
        for (i, residue) in residue.chunks_exact(16).enumerate() {
            let position = (i / 4 * 4 + 1) * STRIDE + i % 4 * 4 + 1;
            if by_subblock {
                predict::subblock(&mut pixels, position, STRIDE, block.modes[i]);
            }
            if wrong >> i & 1 != 0 {
                predict::add_residue(&mut pixels, position, STRIDE, residue);
            }
        }
        self.y.store::<STRIDE>(&pixels, column);
    }

    /// Smooths the row of macroblocks that was drawn last.
    fn smooth_row(&mut self, row: usize, is_simple: bool, strengths: &[Strength]) {
        for (column, strength) in strengths.iter().enumerate() {
            if strength.level == 0 {
                continue;
            }
            self.y.smooth(column, row, is_simple, strength);
            if !is_simple {
                self.u.smooth(column, row, false, strength);
                self.v.smooth(column, row, false, strength);
            }
        }
    }

    /// What row `y` of the picture is made of, while row `row` of the macroblocks is the last one.
    fn lines(&self, row: usize, y: usize, width: usize, height: usize) -> Rows<'_> {
        let near = y / 2;
        let far = if y % 2 == 0 { near.saturating_sub(1) } else { near + 1 };
        let far = if far * 2 < height { far } else { near };
        let len = width.div_ceil(2);
        Rows {
            y: self.y.line(row, y, width),
            u: [self.u.line(row, near, len), self.u.line(row, far, len)],
            v: [self.v.line(row, near, len), self.v.line(row, far, len)],
        }
    }
}

fn draw_chroma(
    plane: &mut Plane<8>,
    column: usize,
    row: usize,
    mode: u8,
    wrong: u32,
    residue: &[i32],
) {
    const STRIDE: usize = CHROMA_STRIDE;
    let mut pixels = [0u8; 9 * STRIDE];
    plane.set_border::<STRIDE>(&mut pixels, column, row);
    predict::whole::<8, STRIDE>(&mut pixels, mode, row > 0, column > 0);
    for (i, residue) in residue.chunks_exact(16).enumerate() {
        let position = (i / 2 * 4 + 1) * STRIDE + i % 2 * 4 + 1;
        if wrong >> i & 1 != 0 {
            predict::add_residue(&mut pixels, position, STRIDE, residue);
        }
    }
    plane.store::<STRIDE>(&pixels, column);
}

fn unsupported<T>() -> Result<T, WebpError> {
    error("Unsupported feature: Non-keyframe frames")
}

/// The size in the header, before which there are 3 bytes that say what kind of frame it is.
pub(super) fn read_size(input: &mut Input) -> Result<(u32, u32), WebpError> {
    let magic = input.take(3)?;
    if magic != [0x9d, 0x01, 0x2a] {
        return error(format!("Invalid VP8 magic: {}", hex(magic)).as_str());
    }
    let width = input.number(2)? & 0x3fff;
    let height = input.number(2)? & 0x3fff;
    Ok((width, height))
}

/// Like `read_size`, but reads those 3 bytes too.
pub(super) fn read_key_frame_size(input: &mut Input) -> Result<(u32, u32), WebpError> {
    if input.number(3)? & 1 != 0 {
        return unsupported();
    }
    read_size(input)
}

/// Decodes a picture into pixels of 3 bytes, or of 4 with this alpha. If it isn't of the size that it has
/// to be, that is the error unless there is another one.
pub(super) fn decode(
    data: &[u8],
    size: Option<(u32, u32)>,
    pixel_len: usize,
    alpha: u8,
) -> Result<Picture, WebpError> {
    let mut input = Input::new(data);
    let tag = input.number(3)?;
    let is_key_frame = tag & 1 == 0;
    let (width, height) = if is_key_frame { read_size(&mut input)? } else { (0, 0) };
    let mut bits = BoolDecoder::new(input.take((tag >> 5) as usize)?);
    let mut header = Header {
        has_segments: false,
        updates_segments: false,
        segments: [Segment::default(); 4],
        segment_probabilities: [255; 3],
        is_simple_filter: false,
        filter_level: 0,
        sharpness: 0,
        adjusts_filter: false,
        filter_change: 0,
        subblock_filter_change: 0,
        token_probabilities: TOKEN_PROBABILITIES,
        skip_probability: None,
    };
    if is_key_frame {
        let color_space = bits.literal(1);
        // Whether colours can be out of range, which they never are here.
        bits.literal(1);
        if color_space != 0 {
            return error(format!("Invalid VP8 color space: {}", color_space).as_str());
        }
    }
    header.has_segments = bits.flag();
    if header.has_segments {
        header.read_segments(&mut bits)?;
    }
    header.is_simple_filter = bits.flag();
    header.filter_level = i32::from(bits.literal(6));
    header.sharpness = bits.literal(3);
    header.adjusts_filter = bits.flag();
    if header.adjusts_filter {
        header.read_filter_changes(&mut bits)?;
    }
    let partition_count = 1usize << bits.literal(2);
    bits.check()?;

    // The coefficients are in 1 to 8 partitions, which rows of macroblocks take in turn.
    let mut lens = Input::new(input.take(3 * (partition_count - 1))?);
    let mut partitions = Vec::with_capacity(partition_count);
    for _ in 1..partition_count {
        let len = lens.number(3)? as usize;
        partitions.push(BoolDecoder::new(input.take(len)?));
    }
    partitions.push(BoolDecoder::new(input.rest()));

    header.read_steps(&mut bits)?;
    if !is_key_frame {
        return unsupported();
    }
    // Whether the probabilities are kept for the next frame.
    bits.literal(1);
    header.read_token_probabilities(&mut bits)?;
    if bits.flag() {
        header.skip_probability = Some(bits.literal(8));
    }
    bits.check()?;

    let is_wanted = width > 0 && height > 0 && size.is_none_or(|size| size == (width, height));
    let (width, height) = (width as usize, height as usize);
    let mut picture =
        if is_wanted { Some(Picture::new(width, height, pixel_len, alpha)) } else { None };
    let (columns, rows) = (width.div_ceil(16), height.div_ceil(16));
    let mut decoder = Decoder {
        header,
        bits,
        columns,
        above: vec![Neighbour::default(); columns],
        left: Neighbour::default(),
        y: Plane::new(columns),
        u: Plane::new(columns),
        v: Plane::new(columns),
    };
    let is_simple = decoder.header.is_simple_filter;
    let mut strengths = Vec::with_capacity(columns);
    // Zeros between macroblocks.
    let mut residue = [0i32; 384];
    for row in 0..rows {
        let partition = &mut partitions[row % partition_count];
        decoder.left = Neighbour::default();
        decoder.y.advance();
        decoder.u.advance();
        decoder.v.advance();
        strengths.clear();
        for column in 0..columns {
            let block = decoder.read_macroblock(column)?;
            let mut wrong = 0u32;
            if !block.is_skipped {
                wrong = decoder.read_residue(partition, column, &block, &mut residue)?;
            } else {
                // That there are averages stays as it was for a macroblock that cannot have any.
                let kept = if block.luma_mode == predict::SUBBLOCKS { 1 } else { 0 };
                decoder.above[column].has_coefficients[kept..].fill(0);
                decoder.left.has_coefficients[kept..].fill(0);
            }
            decoder.draw_luma(column, row, &block, wrong, &residue[..256]);
            let mode = block.chroma_mode;
            draw_chroma(&mut decoder.u, column, row, mode, wrong >> 16, &residue[256..320]);
            draw_chroma(&mut decoder.v, column, row, mode, wrong >> 20, &residue[320..]);
            if wrong != 0 {
                residue.fill(0);
            }
            strengths.push(decoder.header.strength(&block, wrong != 0));
        }
        decoder.smooth_row(row, is_simple, strengths.as_slice());
        if let Some(picture) = &mut picture {
            // Smoothing the next row still changes the last pixels of this one.
            let end = if row + 1 == rows { height } else { row * 16 + 8 };
            for y in (row * 16).saturating_sub(8)..end {
                picture.add(&decoder.lines(row, y, width, height));
            }
        }
    }
    match picture {
        Some(picture) => Ok(picture),
        None => wrong_size(),
    }
}
