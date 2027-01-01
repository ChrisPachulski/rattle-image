//! The decompressor. It can be stopped at any byte of the input or output and go on later.

use super::Adler32;
use super::tables::{CODE_LENGTH_ORDER, DISTANCE_BASE, DISTANCE_EXTRA, LENGTH_BASE, LENGTH_EXTRA};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum InflateError {
    BadZlibHeader,
    InsufficientInput,
    InvalidBlockType,
    InvalidUncompressedBlockLength,
    InvalidHlit,
    InvalidHdist,
    InvalidCodeLengthRepeat,
    BadCodeLengthHuffmanTree,
    BadLiteralLengthHuffmanTree,
    BadDistanceHuffmanTree,
    InvalidLiteralLengthCode,
    InvalidDistanceCode,
    DistanceTooFarBack,
}

// An entry of a primary table says what the next bits stand for. The lowest 8 bits are the length of the
// code. With LITERAL there are 1 or 2 bytes in the top half, and their number is in bits 8 to 11.
// Otherwise the top half is the base of a length or distance, and bits 8 to 11 are how many extra bits
// it has; LITERAL marks distances that are valid.
const LITERAL: u32 = 0x8000;
/// The end of the block, or something that a secondary table has.
const EXCEPTIONAL: u32 = 0x4000;
/// The code is longer than the primary table is wide. The top half is where the secondary table starts,
/// and the lowest 8 bits are a mask for the bits that choose from it.
const SECONDARY: u32 = 0x2000;

const LITERAL_TABLE_SIZE: usize = 4096;
const DISTANCE_TABLE_SIZE: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    ZlibHeader,
    BlockHeader,
    CodeLengthCodes,
    CodeLengths,
    CompressedData,
    UncompressedData,
    Checksum,
    Done,
}

/// The codes of a block.
struct Codes {
    literals: Box<[u32; LITERAL_TABLE_SIZE]>,
    long_literals: Vec<u16>,
    distances: Box<[u32; DISTANCE_TABLE_SIZE]>,
    long_distances: Vec<u16>,
    end_code: u16,
    end_length: u8,
}

pub(crate) struct Decompressor {
    codes: Codes,
    /// Whether `codes` are those of a block that does not bring its own.
    fixed_codes: bool,
    literal_count: usize,
    distance_count: usize,
    length_code_count: usize,
    /// How many of `lengths` have been read.
    lengths_read: usize,
    length_codes: [u32; 128],
    /// First those for literals and lengths, then those for distances.
    lengths: [u8; 320],
    stored_left: u16,
    buffer: u64,
    bits: u8,
    /// A run or copy that did not fit in the output: from how far back and how many bytes. A run has the
    /// byte instead.
    queued_run: Option<(u8, usize)>,
    queued_copy: Option<(usize, usize)>,
    last_block: bool,
    state: State,
    checksum: u32,
}

impl Decompressor {
    pub(crate) fn new() -> Decompressor {
        Decompressor {
            codes: Codes {
                literals: Box::new([0u32; LITERAL_TABLE_SIZE]),
                long_literals: Vec::new(),
                distances: Box::new([0u32; DISTANCE_TABLE_SIZE]),
                long_distances: Vec::new(),
                end_code: 0,
                end_length: 0,
            },
            fixed_codes: false,
            literal_count: 0,
            distance_count: 0,
            length_code_count: 0,
            lengths_read: 0,
            length_codes: [0; 128],
            lengths: [0; 320],
            stored_left: 0,
            buffer: 0,
            bits: 0,
            queued_run: None,
            queued_copy: None,
            last_block: false,
            state: State::ZlibHeader,
            checksum: 0,
        }
    }

    fn fill(&mut self, input: &mut &[u8]) {
        (self.buffer, self.bits, *input) = filled(self.buffer, self.bits, input);
    }

    fn peek(&self, count: u8) -> u64 {
        self.buffer & ((1u64 << count) - 1)
    }

    fn consume(&mut self, count: u8) {
        self.buffer >>= count;
        self.bits -= count;
    }

    fn end_block(&mut self) {
        self.state = if self.last_block { State::Checksum } else { State::BlockHeader };
    }

    fn read_block_header(&mut self, input: &mut &[u8]) -> Result<(), InflateError> {
        loop {
            self.fill(input);
            if self.bits < 10 {
                return Ok(());
            }
            let start = self.peek(3);
            self.last_block = start & 1 != 0;
            match start >> 1 {
                0 => {
                    let padding = (self.bits - 3) % 8;
                    if self.bits < 35 + padding {
                        return Ok(());
                    }
                    let length = (self.peek(padding + 19) >> (padding + 3)) as u16;
                    let inverted = (self.peek(padding + 35) >> (padding + 19)) as u16;
                    if inverted != !length {
                        return Err(InflateError::InvalidUncompressedBlockLength);
                    }
                    self.state = State::UncompressedData;
                    self.stored_left = length;
                    self.consume(padding + 35);
                    return Ok(());
                }
                1 => {
                    self.consume(3);
                    // Flushes can leave blocks that are empty.
                    if self.peek(7) == 0 {
                        self.consume(7);
                        if self.last_block {
                            self.state = State::Checksum;
                            return Ok(());
                        }
                        continue;
                    }
                    if !self.fixed_codes {
                        self.fixed_codes = true;
                        let mut lengths = [8u8; 320];
                        lengths[144..256].fill(9);
                        lengths[256..280].fill(7);
                        lengths[288..].fill(5);
                        self.codes.build(&lengths[..288], &lengths[288..])?;
                    }
                    self.state = State::CompressedData;
                    return Ok(());
                }
                2 => {
                    if self.bits < 17 {
                        return Ok(());
                    }
                    self.literal_count = (self.peek(8) >> 3) as usize + 257;
                    self.distance_count = (self.peek(13) >> 8) as usize + 1;
                    self.length_code_count = (self.peek(17) >> 13) as usize + 4;
                    if self.literal_count > 286 {
                        return Err(InflateError::InvalidHlit);
                    }
                    if self.distance_count > 30 {
                        return Err(InflateError::InvalidHdist);
                    }
                    self.consume(17);
                    self.state = State::CodeLengthCodes;
                    self.fixed_codes = false;
                    return Ok(());
                }
                _ => return Err(InflateError::InvalidBlockType),
            }
        }
    }

    fn read_code_length_codes(&mut self, input: &mut &[u8]) -> Result<(), InflateError> {
        self.fill(input);
        if usize::from(self.bits) + input.len() * 8 < 3 * self.length_code_count {
            return Ok(());
        }
        let mut lengths = [0u8; 19];
        for (i, symbol) in CODE_LENGTH_ORDER.iter().enumerate().take(self.length_code_count) {
            lengths[*symbol] = self.peek(3) as u8;
            self.consume(3);
            // This is as many as fit in the buffer.
            if i == 17 {
                self.fill(input);
            }
        }
        let mut entries = [0u32; 19];
        for (symbol, entry) in entries.iter_mut().enumerate() {
            *entry = (symbol as u32) << 16;
        }
        let (table, long) = (&mut self.length_codes[..], &mut Vec::new());
        if build_table(&lengths, &entries, table, long, false).is_none() {
            return Err(InflateError::BadCodeLengthHuffmanTree);
        }
        self.state = State::CodeLengths;
        self.lengths_read = 0;
        Ok(())
    }

    fn read_code_lengths(&mut self, input: &mut &[u8]) -> Result<(), InflateError> {
        let total = self.literal_count + self.distance_count;
        while self.lengths_read < total {
            self.fill(input);
            if self.bits < 7 {
                return Ok(());
            }
            let entry = self.length_codes[self.peek(7) as usize];
            let length = (entry & 7) as u8;
            let symbol = (entry >> 16) as u8;
            if symbol < 16 {
                self.lengths[self.lengths_read] = symbol;
                self.lengths_read += 1;
                self.consume(length);
                continue;
            }
            let (base, extra) = match symbol {
                16 => (3, 2),
                17 => (3, 3),
                _ => (11, 7),
            };
            if self.bits < length + extra {
                return Ok(());
            }
            let value = match symbol {
                16 if self.lengths_read == 0 => return Err(InflateError::InvalidCodeLengthRepeat),
                16 => self.lengths[self.lengths_read - 1],
                _ => 0,
            };
            let end = self.lengths_read + base + (self.peek(length + extra) >> length) as usize;
            if end > total {
                return Err(InflateError::InvalidCodeLengthRepeat);
            }
            self.lengths[self.lengths_read..end].fill(value);
            self.lengths_read = end;
            self.consume(length + extra);
        }

        let mut distances = [0u8; 32];
        distances[..self.distance_count].copy_from_slice(&self.lengths[self.literal_count..total]);
        self.codes.build(&self.lengths[..self.literal_count], &distances)?;
        self.state = State::CompressedData;
        Ok(())
    }

    /// Repeats earlier output. What does not fit is queued; returns whether that is so.
    fn copy(&mut self, output: &mut [u8], at: &mut usize, distance: usize, length: usize) -> bool {
        let start = *at;
        let count = length.min(output.len() - start);
        *at += count;
        repeat(output, start, distance, count);
        if count < length {
            if distance == 1 {
                self.queued_run = Some((output[start - 1], length - count));
            } else {
                self.queued_copy = Some((distance, length - count));
            }
        }
        count < length
    }

    /// Returns where the output ends then. How much input is used is as in fdeflate, because which error
    /// a damaged file gives can depend on it.
    fn read_compressed(
        &mut self,
        input: &mut &[u8],
        output: &mut [u8],
        mut at: usize,
    ) -> Result<usize, InflateError> {
        self.fill(input);
        at = self.read_with_room(input, output, at)?;
        while self.state == State::CompressedData {
            self.fill(input);
            if at == output.len() {
                break;
            }
            let mut rest = self.buffer;
            let entry = self.codes.literals[(rest & 0xfff) as usize];
            let mut code_length = entry as u8;
            if entry & LITERAL != 0 {
                if self.bits < code_length {
                    break;
                }
                self.consume(code_length);
                output[at] = (entry >> 16) as u8;
                at += 1;
                let second = (entry >> 24) as u8;
                let is_pair = entry & 0xf00 == 0x200;
                if at == output.len() {
                    if is_pair {
                        self.queued_run = Some((second, 1));
                    }
                    break;
                }
                if is_pair {
                    output[at] = second;
                    at += 1;
                }
                continue;
            }

            let (base, extra) = if entry & EXCEPTIONAL == 0 {
                (entry >> 16, (entry >> 8) as u8)
            } else if entry & SECONDARY != 0 {
                let (symbol, long_length) = self.codes.long_literal(entry, self.buffer);
                code_length = long_length;
                if self.bits < code_length {
                    break;
                }
                if symbol < 256 {
                    self.consume(code_length);
                    output[at] = symbol as u8;
                    at += 1;
                    continue;
                }
                if symbol == 256 {
                    self.consume(code_length);
                    self.end_block();
                    break;
                }
                (u32::from(LENGTH_BASE[symbol - 257]), LENGTH_EXTRA[symbol - 257])
            } else if code_length == 0 {
                return Err(InflateError::InvalidLiteralLengthCode);
            } else {
                if self.bits < code_length {
                    break;
                }
                self.consume(code_length);
                self.end_block();
                break;
            };
            rest >>= code_length;
            let length = base as usize + (rest & ((1 << extra) - 1)) as usize;
            rest >>= extra;
            let mut used = code_length + extra;

            let entry = self.codes.distances[(rest & 0x1ff) as usize];
            let (base, extra, code_length) = if entry & LITERAL != 0 {
                ((entry >> 16) as u16, (entry >> 8) as u8 & 0xf, entry as u8)
            } else if self.bits > used + 9 {
                self.codes.long_distance(entry, rest)?
            } else {
                break;
            };
            rest >>= code_length;
            let distance = usize::from(base) + (rest & ((1 << extra) - 1)) as usize;
            used += code_length + extra;
            if self.bits < used {
                break;
            }
            if distance > at {
                return Err(InflateError::DistanceTooFarBack);
            }
            self.consume(used);
            if self.copy(output, &mut at, distance, length) {
                break;
            }
        }

        // The end of the block may have come, though there is no room for more output.
        if self.state == State::CompressedData
            && self.queued_copy.is_none()
            && self.queued_run.is_none()
            && self.bits >= 15
            && self.peek(self.codes.end_length) as u16 == self.codes.end_code
        {
            self.consume(self.codes.end_length);
            self.end_block();
        }
        Ok(at)
    }

    /// The same without having to look whether there are enough bits, as long as there is enough input and
    /// room for the output. The buffer has been filled.
    ///
    /// This is where the time goes, so what changes all the time is in variables of its own here, and they
    /// have the registers for themselves.
    #[inline(never)]
    fn read_with_room(
        &mut self,
        input: &mut &[u8],
        output: &mut [u8],
        mut at: usize,
    ) -> Result<usize, InflateError> {
        let codes = &self.codes;
        let literals: &[u32; LITERAL_TABLE_SIZE] = &codes.literals;
        let distances: &[u32; DISTANCE_TABLE_SIZE] = &codes.distances;
        let (mut buffer, mut bits, mut left) = (self.buffer, self.bits, *input);
        // How long the code is that ended the block, which is still in the buffer.
        let mut end: Option<u8> = None;
        let mut long_copy: Option<(usize, usize)> = None;
        let mut entry = literals[(buffer & 0xfff) as usize];
        while at + 8 <= output.len() && left.len() >= 8 {
            if entry & LITERAL != 0 {
                let mut used = entry as u8;
                let second = literals[bits_after(buffer, used)];
                at = write_literals(output, at, entry);
                if second & LITERAL != 0 {
                    used += second as u8;
                    let third = literals[bits_after(buffer, used)];
                    at = write_literals(output, at, second);
                    if third & LITERAL != 0 {
                        used += third as u8;
                        entry = literals[bits_after(buffer, used)];
                        at = write_literals(output, at, third);
                        (buffer, bits, left) = filled(buffer >> (used & 63), bits - used, left);
                        continue;
                    }
                    (buffer, bits, left) = filled(buffer >> (used & 63), bits - used, left);
                    entry = third;
                } else {
                    buffer >>= used & 63;
                    bits -= used;
                    if bits < 48 {
                        (buffer, bits, left) = filled(buffer, bits, left);
                    }
                    entry = second;
                }
            }

            let mut code_length = entry as u8;
            let (base, extra) = if entry & EXCEPTIONAL == 0 {
                (entry >> 16, (entry >> 8) as u8)
            } else if entry & SECONDARY != 0 {
                let (symbol, long_length) = codes.long_literal(entry, buffer);
                code_length = long_length;
                if symbol < 256 {
                    buffer >>= code_length & 63;
                    entry = literals[(buffer & 0xfff) as usize];
                    (buffer, bits, left) = filled(buffer, bits - code_length, left);
                    output[at] = symbol as u8;
                    at += 1;
                    continue;
                }
                if symbol == 256 {
                    end = Some(code_length);
                    break;
                }
                (u32::from(LENGTH_BASE[symbol - 257]), LENGTH_EXTRA[symbol - 257])
            } else if code_length == 0 {
                return Err(InflateError::InvalidLiteralLengthCode);
            } else {
                end = Some(code_length);
                break;
            };
            let mut rest = buffer >> (code_length & 63);
            let length = base as usize + (rest & ((1 << (extra & 63)) - 1)) as usize;
            rest >>= extra & 63;
            let mut used = code_length + extra;

            let distance_entry = distances[(rest & 0x1ff) as usize];
            let (base, extra, code_length) = if distance_entry & LITERAL != 0 {
                let extra = (distance_entry >> 8) as u8 & 0xf;
                ((distance_entry >> 16) as u16, extra, distance_entry as u8)
            } else {
                codes.long_distance(distance_entry, rest)?
            };
            rest >>= code_length & 63;
            let distance = usize::from(base) + (rest & ((1 << (extra & 63)) - 1)) as usize;
            used += code_length + extra;
            if distance > at {
                return Err(InflateError::DistanceTooFarBack);
            }
            (buffer, bits, left) = filled(buffer >> (used & 63), bits - used, left);
            entry = literals[(buffer & 0xfff) as usize];
            if length > output.len() - at {
                long_copy = Some((distance, length));
                break;
            }
            repeat(output, at, distance, length);
            at += length;
        }

        (self.buffer, self.bits, *input) = (buffer, bits, left);
        if let Some(code_length) = end {
            self.consume(code_length);
            self.end_block();
        }
        if let Some((distance, length)) = long_copy {
            self.copy(output, &mut at, distance, length);
        }
        Ok(at)
    }

    /// Decompresses into `output` from `start`; what is before that are earlier bytes, of which the last
    /// 32768 have to be there. Returns how many bytes were used and written.
    pub(crate) fn read(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        start: usize,
    ) -> Result<(usize, usize), InflateError> {
        if self.state == State::Done {
            return Ok((0, 0));
        }
        let mut rest = input;
        let mut at = start;
        if let Some((byte, length)) = self.queued_run.take() {
            let count = length.min(output.len() - at);
            output[at..at + count].fill(byte);
            at += count;
            if count < length {
                self.queued_run = Some((byte, length - count));
                return Ok((0, count));
            }
        }
        if let Some((distance, length)) = self.queued_copy.take() {
            let count = length.min(output.len() - at);
            copy_back(output, at, distance, count);
            at += count;
            if count < length {
                self.queued_copy = Some((distance, length - count));
                return Ok((0, count));
            }
        }

        loop {
            let state = self.state;
            match state {
                State::ZlibHeader => {
                    self.fill(&mut rest);
                    if self.bits < 16 {
                        break;
                    }
                    let first = self.peek(8);
                    let second = self.peek(16) >> 8;
                    if first & 0x0f != 8
                        || first >> 4 > 7
                        || second & 0x20 != 0
                        || (first << 8 | second) % 31 != 0
                    {
                        return Err(InflateError::BadZlibHeader);
                    }
                    self.consume(16);
                    self.state = State::BlockHeader;
                }
                State::BlockHeader => self.read_block_header(&mut rest)?,
                State::CodeLengthCodes => self.read_code_length_codes(&mut rest)?,
                State::CodeLengths => self.read_code_lengths(&mut rest)?,
                State::CompressedData => at = self.read_compressed(&mut rest, output, at)?,
                State::UncompressedData => {
                    while self.bits > 0 && self.stored_left > 0 && at < output.len() {
                        output[at] = self.peek(8) as u8;
                        self.consume(8);
                        at += 1;
                        self.stored_left -= 1;
                    }
                    if self.bits == 0 {
                        // There can be bits above those that were counted.
                        self.buffer = 0;
                    }
                    let count =
                        usize::from(self.stored_left).min(rest.len()).min(output.len() - at);
                    output[at..at + count].copy_from_slice(&rest[..count]);
                    rest = &rest[count..];
                    at += count;
                    self.stored_left -= count as u16;
                    if self.stored_left == 0 {
                        self.end_block();
                    }
                }
                State::Checksum => {
                    self.fill(&mut rest);
                    let padding = self.bits % 8;
                    if self.bits >= 32 + padding {
                        self.consume(padding);
                        self.checksum = (self.peek(32) as u32).swap_bytes();
                        self.consume(32);
                        self.state = State::Done;
                    }
                }
                State::Done => {}
            }
            if self.state == state || self.state == State::Done {
                break;
            }
        }
        Ok((input.len() - rest.len(), at - start))
    }

    pub(crate) fn is_done(&self) -> bool {
        self.state == State::Done
    }
}

/// Adds as many bytes as fit to a buffer that has some bits. Returns it, how many bits it has then, and
/// the input that is left.
#[inline(always)]
fn filled(buffer: u64, bits: u8, input: &[u8]) -> (u64, u8, &[u8]) {
    if input.len() < 8 {
        return filled_at_end(buffer, bits, input);
    }
    let next = u64::from_le_bytes([
        input[0], input[1], input[2], input[3], input[4], input[5], input[6], input[7],
    ]);
    (buffer | next << (bits & 63), bits | 56, &input[(63 - usize::from(bits)) / 8..])
}

#[inline(never)]
fn filled_at_end(mut buffer: u64, mut bits: u8, input: &[u8]) -> (u64, u8, &[u8]) {
    let count = input.len().min((63 - usize::from(bits)) / 8);
    for byte in &input[..count] {
        buffer |= u64::from(*byte) << bits;
        bits += 8;
    }
    (buffer, bits, &input[count..])
}

/// Where the primary table for literals has what comes after some bits, of which there are fewer than 64.
#[inline]
fn bits_after(buffer: u64, used: u8) -> usize {
    (buffer >> (used & 63) & 0xfff) as usize
}

/// Writes the one or two bytes of an entry, for both of which there has to be room.
fn write_literals(output: &mut [u8], at: usize, entry: u32) -> usize {
    output[at] = (entry >> 16) as u8;
    output[at + 1] = (entry >> 24) as u8;
    at + (entry >> 8 & 0xf) as usize
}

/// Writes `count` bytes, which are the same as those `distance` before them.
#[inline]
fn repeat(output: &mut [u8], at: usize, distance: usize, count: usize) {
    if distance == 1 {
        let last = output[at - 1];
        output[at..at + count].fill(last);
    } else {
        copy_back(output, at, distance, count);
    }
}

fn copy_back(output: &mut [u8], at: usize, distance: usize, count: usize) {
    if distance >= count {
        output.copy_within(at - distance..at - distance + count, at);
    } else {
        for i in at..at + count {
            output[i] = output[i - distance];
        }
    }
}

impl Codes {
    /// What a code stands for that is too long for the primary table, and how long it is. `bits` starts
    /// with it.
    fn long_literal(&self, entry: u32, bits: u64) -> (usize, u8) {
        let index = (entry >> 16) + ((bits >> 12) as u32 & (entry & 0xff));
        let long = self.long_literals[index as usize];
        (usize::from(long >> 4), (long & 0xf) as u8)
    }

    /// The base of a distance, its extra bits and the length of its code, which `bits` starts with.
    fn long_distance(&self, entry: u32, bits: u64) -> Result<(u16, u8, u8), InflateError> {
        if entry >> 8 == 0 {
            return Err(InflateError::InvalidDistanceCode);
        }
        let index = (entry >> 16) + ((bits >> 9) as u32 & (entry & 0xff));
        let long = self.long_distances[index as usize];
        let symbol = usize::from(long >> 4);
        if symbol >= 30 {
            return Err(InflateError::InvalidDistanceCode);
        }
        Ok((DISTANCE_BASE[symbol], DISTANCE_EXTRA[symbol], (long & 0xf) as u8))
    }

    /// There are always 32 lengths of distances, some of which can be 0.
    fn build(&mut self, literals: &[u8], distances: &[u8]) -> Result<(), InflateError> {
        if literals[256] == 0 {
            return Err(InflateError::BadLiteralLengthHuffmanTree);
        }
        let mut entries = [EXCEPTIONAL; 288];
        for (symbol, entry) in entries.iter_mut().enumerate().take(286) {
            if symbol < 256 {
                *entry = (symbol as u32) << 16 | LITERAL | 1 << 8;
            } else if symbol > 256 {
                let (base, extra) = (LENGTH_BASE[symbol - 257], LENGTH_EXTRA[symbol - 257]);
                *entry = u32::from(base) << 16 | u32::from(extra) << 8;
            }
        }
        let (table, long) = (&mut self.literals[..], &mut self.long_literals);
        // The name of this error is odd, but it is the one that fdeflate has.
        let codes = build_table(literals, &entries[..literals.len()], table, long, true)
            .ok_or(InflateError::BadCodeLengthHuffmanTree)?;
        self.end_code = codes[256];
        self.end_length = literals[256];

        let used = distances.iter().filter(|length| **length > 0).count();
        let mut entries = [0u32; 32];
        for (symbol, entry) in entries.iter_mut().enumerate().take(30) {
            let (base, extra) = (DISTANCE_BASE[symbol], DISTANCE_EXTRA[symbol]);
            *entry = u32::from(base) << 16 | u32::from(extra) << 8 | LITERAL;
        }
        self.distances.fill(0);
        if used == 0 {
            return Ok(());
        }
        // A single distance may have a code of one bit, though that leaves another code unused.
        if used == 1 {
            if let Some(symbol) = distances.iter().position(|length| *length == 1) {
                for entry in self.distances.iter_mut().step_by(2) {
                    *entry = entries[symbol] | 1;
                }
                return Ok(());
            }
        }
        let (table, long) = (&mut self.distances[..], &mut self.long_distances);
        match build_table(distances, &entries, table, long, false) {
            Some(_) => Ok(()),
            None => Err(InflateError::BadDistanceHuffmanTree),
        }
    }
}

/// The code after this one of the same length, bits being in reverse order. After the last one it stays.
fn next_code(code: u16, size: u32) -> u16 {
    let unset = u32::from(code) ^ (size - 1);
    if unset == 0 {
        return code;
    }
    let bit = 1u16 << (31 - unset.leading_zeros());
    code & (bit - 1) | bit
}

/// Fills a table that is as wide as the logarithm of its length, and one for longer codes. With `pairs`,
/// codes that stand for two bytes are looked up at once where that is possible. Returns the codes of the
/// symbols, or `None` if the lengths do not make a complete code.
fn build_table(
    lengths: &[u8],
    entries: &[u32],
    table: &mut [u32],
    long: &mut Vec<u16>,
    pairs: bool,
) -> Option<[u16; 288]> {
    let mut histogram = [0usize; 16];
    for length in lengths {
        histogram[usize::from(*length)] += 1;
    }
    let mut longest = 15;
    while longest > 1 && histogram[longest] == 0 {
        longest -= 1;
    }
    // Where in the order of lengths the symbols of each length start.
    let mut offsets = [0usize; 16];
    let mut space = 0;
    offsets[1] = histogram[0];
    for length in 1..=longest {
        if length < longest {
            offsets[length + 1] = offsets[length] + histogram[length];
        }
        space = (space << 1) + histogram[length];
    }
    if space != 1 << longest {
        return None;
    }
    let mut ends = offsets;
    let mut sorted = [0usize; 288];
    for (symbol, length) in lengths.iter().enumerate() {
        let end = &mut ends[usize::from(*length)];
        sorted[*end] = symbol;
        *end += 1;
    }

    let mut codes = [0u16; 288];
    let mut code = 0u16;
    let mut next = histogram[0];
    let width = table.len().trailing_zeros() as usize;
    for length in 1..=width {
        let size = 1usize << length;
        for symbol in &sorted[next..next + histogram[length]] {
            table[usize::from(code)] = entries[*symbol] | length as u32;
            codes[*symbol] = code;
            code = next_code(code, size as u32);
        }
        next += histogram[length];

        if pairs {
            for first_length in 1..length - 1 {
                let second_length = length - first_length;
                for first in &sorted[offsets[first_length]..ends[first_length]] {
                    for second in &sorted[offsets[second_length]..ends[second_length]] {
                        if *first < 256 && *second < 256 {
                            let code = codes[*first] | codes[*second] << first_length;
                            let bytes = (*first as u32) << 16 | (*second as u32) << 24;
                            table[usize::from(code)] = bytes | LITERAL | 2 << 8 | length as u32;
                        }
                    }
                }
            }
        }
        if length < width {
            table.copy_within(0..size, size);
        }
    }

    long.clear();
    let mask = (table.len() - 1) as u16;
    let mut start = 0;
    let mut prefix = u16::MAX;
    for length in width + 1..=longest {
        for _ in 0..histogram[length] {
            if code & mask != prefix {
                prefix = code & mask;
                start = long.len();
                long.resize(start + (1 << (length - width)), 0);
                table[usize::from(prefix)] = secondary(start, long.len());
            }
            let symbol = sorted[next];
            next += 1;
            codes[symbol] = code;
            long[start + usize::from(code >> width)] = (symbol as u16) << 4 | length as u16;
            code = next_code(code, 1 << length);
        }
        // Longer codes that start with the same bits need twice the room.
        if length < longest && code & mask == prefix {
            let copy = long[start..].to_vec();
            long.extend_from_slice(copy.as_slice());
            table[usize::from(prefix)] = secondary(start, long.len());
        }
    }
    Some(codes)
}

fn secondary(start: usize, end: usize) -> u32 {
    (start as u32) << 16 | EXCEPTIONAL | SECONDARY | (end - start) as u32 - 1
}

/// Decompresses a whole stream, if it is valid and gives no more than `limit` bytes.
pub(crate) fn decompress(input: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut decompressor = Decompressor::new();
    let mut output = vec![0u8; limit.min(1024)];
    let (mut used, mut written) = (0, 0);
    loop {
        let (more_used, more) =
            decompressor.read(&input[used..], output.as_mut_slice(), written).ok()?;
        used += more_used;
        written += more;
        if decompressor.is_done() {
            break;
        }
        if written < output.len() || written == limit {
            return None;
        }
        output.resize((written + 32 * 1024).min(limit), 0);
    }
    output.truncate(written);
    let mut checksum = Adler32::new();
    checksum.add(output.as_slice());
    if checksum.sum() == decompressor.checksum { Some(output) } else { None }
}
