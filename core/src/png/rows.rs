//! The image data: decompressing it, undoing the filters, and making pixels of the rows.

use std::io::ErrorKind;

use rattle_flate2::Crc;

use super::chunks::{Color, PngDecoder, chunk_name, crc_error};
use super::filter::{Filter, unfilter};
use super::{PngError, format_error};
use crate::zlib::{Decompressor, InflateError};

/// How far back the compressed data can refer.
const LOOKBACK: usize = 32768;
/// How much room for output is made at a time.
const GROWTH: usize = 8 * 1024;
/// How much has to be free at the start of the buffer before the rest is moved there.
const LEAST_SHIFT: usize = 128 * 1024;

/// Where the row before the current one is, with the filter undone.
enum RowBefore {
    None,
    /// In the buffer.
    At(usize),
    /// In a copy, because the decompressor still needed what is in the buffer.
    Copy(Vec<u8>),
}

/// The decompressed bytes that are still needed.
struct Window {
    buffer: Vec<u8>,
    row_before: RowBefore,
    /// Where the current row starts.
    start: usize,
    /// Up to here the decompressor does not need the bytes any more.
    available: usize,
    filled: usize,
    shift: usize,
    /// How many bytes the whole image still has.
    remaining: u64,
}

impl Window {
    fn new(row_length: usize, image_length: u64) -> Window {
        let shift = row_length.saturating_mul(4).saturating_add(63) / 64 * 64;
        Window {
            buffer: Vec::new(),
            row_before: RowBefore::None,
            start: 0,
            available: 0,
            filled: 0,
            shift: shift.max(LEAST_SHIFT),
            remaining: image_length,
        }
    }

    /// Makes room for more.
    fn prepare(&mut self) {
        let unused = match self.row_before {
            RowBefore::At(start) => start,
            _ => self.start,
        };
        let unused = unused.min(self.available);
        if unused >= self.shift && self.filled >= self.buffer.len() / 2 {
            self.buffer.copy_within(unused..self.filled, 0);
            self.start -= unused;
            self.available -= unused;
            self.filled -= unused;
            if let RowBefore::At(start) = &mut self.row_before {
                *start -= unused;
            }
        }
        if self.filled + GROWTH > self.buffer.len() {
            self.buffer.resize(self.filled + GROWTH, 0);
        }
        let left = self.buffer.len() - self.filled;
        if self.remaining < left as u64 {
            self.buffer.truncate(self.filled + self.remaining as usize);
        }
    }

    fn row_before(&self) -> &[u8] {
        match &self.row_before {
            RowBefore::None => &[],
            RowBefore::At(start) => &self.buffer[*start..self.start],
            RowBefore::Copy(row) => row.as_slice(),
        }
    }

    /// Undoes the filter of the current row, which then is the one before.
    fn unfilter(&mut self, length: usize, size: usize) -> Result<(), PngError> {
        let number = self.buffer[self.start];
        let Some(filter) = Filter::from_u8(number) else {
            return format_error(format!("Unknown filter method {}.", number));
        };
        let (from, to) = (self.start + 1, self.start + length);
        if to <= self.available {
            let (before, rest) = self.buffer.split_at_mut(self.start);
            let above: &[u8] = match &self.row_before {
                RowBefore::None => &[],
                RowBefore::At(start) => &before[*start..],
                RowBefore::Copy(row) => row.as_slice(),
            };
            unfilter(filter, size, above, &mut rest[1..length]);
            self.row_before = RowBefore::At(from);
        } else {
            let mut row = self.buffer[from..to].to_vec();
            unfilter(filter, size, self.row_before(), row.as_mut_slice());
            self.row_before = RowBefore::Copy(row);
        }
        self.start = to;
        Ok(())
    }
}

/// What a row is turned into.
enum Expansion {
    Copy,
    /// Grey of fewer than 8 bits, times this, and with alpha if there is a transparent grey.
    Grey(u8, Option<u8>),
    /// Alpha is added: 0 for pixels that are just this.
    Transparent(Vec<u8>),
    Palette([[u8; 4]; 256]),
}

pub(super) struct ImageData<'a> {
    png: &'a PngDecoder,
    at: usize,
    /// What the current chunk still has.
    remaining: usize,
    /// The current chunk has just started. It can be empty.
    is_new: bool,
    crc: Crc,
    inflater: Decompressor,
    started: bool,
    window: Window,
    /// The next chunk is not image data any more.
    finished: bool,
}

/// The rows of one of the seven images that an interlaced one consists of: where the first pixel is
/// and the steps to the next ones, first across and then down.
struct Pass {
    x: u32,
    x_step: u32,
    y: u32,
    y_step: u32,
}

const PASSES: [Pass; 7] = [
    Pass { x: 0, x_step: 8, y: 0, y_step: 8 },
    Pass { x: 4, x_step: 8, y: 0, y_step: 8 },
    Pass { x: 0, x_step: 4, y: 4, y_step: 8 },
    Pass { x: 2, x_step: 4, y: 0, y_step: 4 },
    Pass { x: 0, x_step: 2, y: 2, y_step: 4 },
    Pass { x: 1, x_step: 2, y: 0, y_step: 2 },
    Pass { x: 0, x_step: 1, y: 1, y_step: 2 },
];

impl Pass {
    fn width(&self, width: u32) -> u32 {
        width.saturating_sub(self.x).div_ceil(self.x_step)
    }

    fn height(&self, height: u32) -> u32 {
        height.saturating_sub(self.y).div_ceil(self.y_step)
    }
}

fn corrupt(e: InflateError) -> PngError {
    PngError::Format(format!("Corrupt deflate stream. {:?}", e))
}

/// The checksum of a chunk before its body.
fn started(kind: &[u8; 4]) -> Crc {
    let mut crc = Crc::new();
    crc.update(kind);
    crc
}

impl ImageData<'_> {
    pub(super) fn new(png: &PngDecoder) -> ImageData<'_> {
        ImageData {
            png,
            at: png.at,
            remaining: png.image_data_length as usize,
            is_new: true,
            crc: started(b"IDAT"),
            inflater: Decompressor::new(),
            started: false,
            window: Window::new(0, 0),
            finished: false,
        }
    }

    /// How many bytes a row has that is so many pixels wide, with the one that says how it is filtered.
    fn row_length(&self, width: u32) -> usize {
        let header = &self.png.header;
        let bits = u64::from(width) * header.color.samples() as u64 * u64::from(header.depth);
        1 + bits.div_ceil(8) as usize
    }

    pub(super) fn decode(mut self) -> Result<Vec<u8>, PngError> {
        let header = self.png.header;
        let (width, height) = (header.width, header.height);
        let mut length = 0u64;
        if header.interlaced {
            for pass in &PASSES {
                let row = self.row_length(pass.width(width)) as u64;
                length = length.saturating_add(row * u64::from(pass.height(height)));
            }
        } else {
            length = (self.row_length(width) as u64).saturating_mul(u64::from(height));
        }
        self.window = Window::new(self.row_length(width), length);

        let line = self.png.output_line_size() as usize;
        let pixel = line / width as usize;
        let mut expansion: Option<Expansion> = None;
        let mut out: Vec<u8>;
        if !header.interlaced {
            out = Vec::with_capacity(line * height as usize);
            let row_length = self.row_length(width);
            for _ in 0..height {
                self.read_row(row_length)?;
                let start = out.len();
                out.resize(start + line, 0);
                self.expand(&mut expansion, &mut out[start..])?;
            }
        } else {
            out = vec![0u8; line * height as usize];
            let mut row = vec![0u8; line];
            for pass in &PASSES {
                let count = pass.width(width);
                if count == 0 {
                    continue;
                }
                let row_length = self.row_length(count);
                self.window.row_before = RowBefore::None;
                for y in 0..pass.height(height) {
                    self.read_row(row_length)?;
                    let row = &mut row[..count as usize * pixel];
                    self.expand(&mut expansion, row)?;
                    let start = (pass.y + y * pass.y_step) as usize * line;
                    let out = &mut out[start + pass.x as usize * pixel..start + line];
                    let places = out.chunks_mut(pass.x_step as usize * pixel);
                    for (from, to) in row.chunks_exact(pixel).zip(places) {
                        to[..pixel].copy_from_slice(from);
                    }
                }
            }
        }
        // What is left has to be whole, though it is not needed.
        while !self.finished {
            self.advance(false)?;
        }
        Ok(out)
    }

    fn read_row(&mut self, length: usize) -> Result<(), PngError> {
        while self.window.available.saturating_sub(self.window.start) < length {
            if self.finished {
                return format_error(
                    "IDAT or fDAT chunk does not have enough data for image.".to_string(),
                );
            }
            self.window.prepare();
            let before = self.window.filled;
            let result = self.advance(true);
            self.window.remaining -= (self.window.filled - before) as u64;
            if self.window.remaining == 0 {
                self.window.available = self.window.filled;
            }
            match result {
                Ok(()) => {}
                Err(PngError::Io(ErrorKind::UnexpectedEof))
                    if self.window.filled - self.window.start >= length =>
                {
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        let header = &self.png.header;
        let size = header.color.samples() * usize::from(header.depth.div_ceil(8));
        self.window.unfilter(length, size)
    }

    fn take4(&mut self) -> Result<[u8; 4], PngError> {
        match self.png.data.get(self.at..self.at + 4) {
            Some(b) => {
                self.at += 4;
                Ok([b[0], b[1], b[2], b[3]])
            }
            None => Err(PngError::Io(ErrorKind::UnexpectedEof)),
        }
    }

    /// Goes on for a bit in the image data: some of it, or the end of one chunk and the start of the next.
    /// Without `wanted` the data is only checked.
    fn advance(&mut self, wanted: bool) -> Result<(), PngError> {
        let data = &self.png.data;
        if self.at >= data.len() {
            return Err(PngError::Io(ErrorKind::UnexpectedEof));
        }
        if self.remaining > 0 || self.is_new {
            self.is_new = false;
            let end = data.len().min(self.at + self.remaining);
            let input = &data[self.at..end];
            let used = if wanted { self.decompress(input)? } else { input.len() };
            self.crc.update(&input[..used]);
            self.at += used;
            self.remaining -= used;
            return Ok(());
        }

        let start = self.at;
        let found = u32::from_be_bytes(self.take4()?);
        if found != self.crc.sum() {
            return Err(crc_error(found, self.crc.sum(), *b"IDAT"));
        }
        let length = u32::from_be_bytes(self.take4()?);
        let kind = self.take4()?;
        if &kind == b"IDAT" {
            self.remaining = length as usize;
            self.is_new = true;
            self.crc = started(&kind);
        } else if !wanted || self.flush()? {
            self.finished = true;
        } else {
            // There is more output, for which there was no room.
            self.at = start;
        }
        Ok(())
    }

    fn decompress(&mut self, input: &[u8]) -> Result<usize, PngError> {
        if self.inflater.is_done() {
            return Ok(input.len());
        }
        self.started = true;
        let window = &mut self.window;
        let end = (window.filled + GROWTH).min(window.buffer.len());
        let output = &mut window.buffer[window.available..end];
        let (used, written) =
            self.inflater.read(input, output, window.filled - window.available).map_err(corrupt)?;
        window.filled += written;
        if self.inflater.is_done() {
            window.available = window.filled;
        } else {
            window.available = window.available.max(window.filled.saturating_sub(LOOKBACK));
        }
        Ok(used)
    }

    /// Gets what is left out of the decompressor after all the input. Returns whether that is all.
    fn flush(&mut self) -> Result<bool, PngError> {
        let window = &mut self.window;
        if !self.started || self.inflater.is_done() || window.filled == window.buffer.len() {
            return Ok(true);
        }
        let output = &mut window.buffer[window.available..];
        let (_, written) =
            self.inflater.read(&[], output, window.filled - window.available).map_err(corrupt)?;
        window.filled += written;
        if self.inflater.is_done() {
            window.available = window.filled;
            return Ok(true);
        }
        if window.filled == window.buffer.len() {
            window.available = window.available.max(window.filled.saturating_sub(LOOKBACK));
            return Ok(false);
        }
        Err(corrupt(InflateError::InsufficientInput))
    }

    /// Makes pixels of the row that was read last.
    fn expand(&self, how: &mut Option<Expansion>, out: &mut [u8]) -> Result<(), PngError> {
        if how.is_none() {
            *how = Some(self.expansion()?);
        }
        let row = self.window.row_before();
        let depth = self.png.header.depth;
        match how {
            None | Some(Expansion::Copy) => out.copy_from_slice(row),
            Some(Expansion::Grey(factor, None)) => {
                for (i, out) in out.iter_mut().enumerate() {
                    *out = sample(row, i, depth) * *factor;
                }
            }
            Some(Expansion::Grey(factor, Some(transparent))) => {
                for (i, out) in out.chunks_exact_mut(2).enumerate() {
                    let grey = sample(row, i, depth);
                    out[0] = grey * *factor;
                    out[1] = if grey == *transparent { 0 } else { 0xff };
                }
            }
            Some(Expansion::Transparent(transparent)) => {
                let alpha = usize::from(depth / 8);
                let size = self.png.header.color.samples() * alpha;
                for (pixel, out) in row.chunks_exact(size).zip(out.chunks_exact_mut(size + alpha)) {
                    out[..size].copy_from_slice(pixel);
                    out[size..].fill(if pixel == transparent.as_slice() { 0 } else { 0xff });
                }
            }
            Some(Expansion::Palette(palette)) => {
                let size = if self.png.transparency.is_some() { 4 } else { 3 };
                for (i, out) in out.chunks_exact_mut(size).enumerate() {
                    let color = &palette[usize::from(sample(row, i, depth))];
                    out.copy_from_slice(&color[..size]);
                }
            }
        }
        Ok(())
    }

    fn expansion(&self) -> Result<Expansion, PngError> {
        let png = self.png;
        let depth = png.header.depth;
        Ok(match (png.header.color, &png.transparency) {
            (Color::Indexed, transparency) => {
                let Some(palette) = &png.palette else {
                    return format_error("Missing palette of indexed image.".to_string());
                };
                // The png crate panics.
                if palette.len() % 3 != 0 {
                    return format_error(format!("Chunk length wrong: {}", chunk_name(*b"PLTE")));
                }
                // Colours that are not in the palette are black.
                let mut colors = [[0u8, 0, 0, 0xff]; 256];
                for (color, from) in colors.iter_mut().zip(palette.chunks_exact(3)) {
                    color[..3].copy_from_slice(from);
                }
                let alphas = transparency.as_deref().unwrap_or(&[]);
                // Too many are as good as none.
                if alphas.len() <= palette.len() / 3 {
                    for (color, alpha) in colors.iter_mut().zip(alphas) {
                        color[3] = *alpha;
                    }
                }
                Expansion::Palette(colors)
            }
            (Color::Grayscale, transparency) if depth < 8 => {
                let factor = 255 / ((1u16 << depth) - 1) as u8;
                Expansion::Grey(factor, transparency.as_ref().map(|grey| grey[0]))
            }
            (_, Some(transparent)) => Expansion::Transparent(transparent.clone()),
            (_, None) => Expansion::Copy,
        })
    }
}

/// One sample of a row with 8 bits or fewer to a sample.
fn sample(row: &[u8], i: usize, depth: u8) -> u8 {
    match depth {
        8 => row[i],
        4 => row[i / 2] >> (4 - i % 2 * 4) & 15,
        2 => row[i / 4] >> (6 - i % 4 * 2) & 3,
        _ => row[i / 8] >> (7 - i % 8) & 1,
    }
}
