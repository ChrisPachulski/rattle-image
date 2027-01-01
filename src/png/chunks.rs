//! The chunks before the image data.

use std::io::ErrorKind;

use super::rows::ImageData;
use super::{CrcTables, PngError, format_error};
use crate::zlib;

/// The kinds of pixel, by the names that messages have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Color {
    Grayscale,
    Rgb,
    Indexed,
    GrayscaleAlpha,
    Rgba,
}

impl Color {
    pub(super) fn samples(self) -> usize {
        match self {
            Color::Grayscale | Color::Indexed => 1,
            Color::GrayscaleAlpha => 2,
            Color::Rgb => 3,
            Color::Rgba => 4,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Header {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) depth: u8,
    pub(super) color: Color,
    pub(super) interlaced: bool,
}

/// What a chunk of an animation says before its frame.
struct FrameControl {
    sequence: u32,
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    dispose: u8,
    blend: u8,
}

pub(crate) struct PngDecoder {
    pub(super) data: Vec<u8>,
    /// How much of it has been read.
    pub(super) at: usize,
    pub(super) header: Header,
    pub(super) palette: Option<Vec<u8>>,
    pub(super) transparency: Option<Vec<u8>>,
    pub(crate) icc_profile: Option<Vec<u8>>,
    pub(crate) exif: Option<Vec<u8>>,
    pub(super) crc: CrcTables,
    /// The length of the first chunk of image data.
    pub(super) image_data_length: u32,
    limit: usize,
    /// How large the buffer for chunks is. It grows as it does in the png crate, because that is
    /// taken from the limit.
    buffer_size: usize,
    has_icc_profile: bool,
    has_background: bool,
    has_color_space: bool,
    sequence: Option<u32>,
}

/// What the length of a chunk can be.
enum Expected {
    Length(u32, u32),
    /// Not a chunk that is known, or one that does not matter.
    Skip,
}

fn is_critical(kind: [u8; 4]) -> bool {
    kind[0] & 32 == 0
}

pub(super) fn chunk_name(kind: [u8; 4]) -> String {
    let mut name = String::new();
    for byte in kind {
        name.extend(char::from(byte).escape_debug());
    }
    format!(
        "ChunkType {{ type: {}, critical: {}, private: {}, reserved: {}, safecopy: {} }}",
        name,
        is_critical(kind),
        kind[1] & 32 != 0,
        kind[2] & 32 != 0,
        kind[3] & 32 != 0
    )
}

fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

pub(super) fn crc_error(expected: u32, found: u32, kind: [u8; 4]) -> PngError {
    PngError::Format(format!(
        "CRC error: expected 0x{:x} have 0x{:x} while decoding {} chunk.",
        expected,
        found,
        chunk_name(kind)
    ))
}

impl PngDecoder {
    /// Reads the header. The limit is for what is allocated besides the image.
    pub(crate) fn new(data: Vec<u8>, limit: usize) -> Result<PngDecoder, PngError> {
        let mut decoder = PngDecoder {
            data,
            at: 0,
            header: Header {
                width: 0,
                height: 0,
                depth: 8,
                color: Color::Grayscale,
                interlaced: false,
            },
            palette: None,
            transparency: None,
            icc_profile: None,
            exif: None,
            crc: CrcTables::new(),
            image_data_length: 0,
            limit,
            buffer_size: 128,
            has_icc_profile: false,
            has_background: false,
            has_color_space: false,
            sequence: None,
        };
        for part in [b"\x89PNG", b"\r\n\x1a\n"] {
            if &decoder.take4()? != part {
                return format_error("Invalid PNG signature.".to_string());
            }
        }
        let length = u32::from_be_bytes(decoder.take4()?);
        let kind = decoder.take4()?;
        if &kind != b"IHDR" {
            let name = chunk_name(kind);
            return format_error(format!("{} chunk appeared before IHDR chunk", name));
        }
        let body = decoder.read_chunk(kind, length)?;
        decoder.header = parse_header(body.unwrap_or_default().as_slice())?;
        Ok(decoder)
    }

    pub(crate) fn dimensions(&self) -> (u32, u32) {
        (self.header.width, self.header.height)
    }

    /// What the pixels become: indexed ones RGB, those with a transparent colour get alpha, and none has
    /// fewer than 8 bits to a sample.
    pub(crate) fn output_color(&self) -> (Color, u8) {
        let color = match (self.header.color, self.transparency.is_some()) {
            (Color::Grayscale, true) => Color::GrayscaleAlpha,
            (Color::Rgb | Color::Indexed, true) => Color::Rgba,
            (Color::Indexed, false) => Color::Rgb,
            (color, _) => color,
        };
        (color, self.header.depth.max(8))
    }

    pub(super) fn output_line_size(&self) -> u64 {
        let (color, depth) = self.output_color();
        u64::from(self.header.width) * color.samples() as u64 * u64::from(depth / 8)
    }

    fn take4(&mut self) -> Result<[u8; 4], PngError> {
        match self.data.get(self.at..self.at + 4) {
            Some(b) => {
                self.at += 4;
                Ok([b[0], b[1], b[2], b[3]])
            }
            None => Err(PngError::Io(ErrorKind::UnexpectedEof)),
        }
    }

    fn reserve(&mut self, bytes: usize) -> Result<(), PngError> {
        self.limit = self.limit.checked_sub(bytes).ok_or(PngError::LimitsExceeded)?;
        Ok(())
    }

    /// Reads up to where the image data starts.
    pub(crate) fn read_until_image_data(&mut self) -> Result<(), PngError> {
        let size = self.output_line_size().checked_mul(u64::from(self.header.height));
        if size.is_none_or(|size| size > isize::MAX as u64) {
            return Err(PngError::LimitsExceeded);
        }
        loop {
            let length = u32::from_be_bytes(self.take4()?);
            let kind = self.take4()?;
            match &kind {
                b"IDAT" => {
                    self.image_data_length = length;
                    break;
                }
                b"fdAT" => {
                    let name = chunk_name(kind);
                    return format_error(format!("Unexpected restart of {} chunk sequence", name));
                }
                _ => {}
            }
            if let Some(body) = self.read_chunk(kind, length)? {
                self.parse_chunk(kind, body.as_slice())?;
            }
        }
        let line = self.output_line_size();
        self.reserve(line as usize)
    }

    /// Reads the data and the checksum. `None` if the chunk is not wanted or damaged in a way that does
    /// not matter.
    fn read_chunk(&mut self, kind: [u8; 4], length: u32) -> Result<Option<Vec<u8>>, PngError> {
        let (is_wanted, can_be_wrong) = match expected_length(kind)? {
            Expected::Length(least, most) => {
                let is_wrong = length < least || length > most;
                (!is_wrong, !matches!(&kind, b"IHDR" | b"PLTE" | b"IEND" | b"fcTL"))
            }
            Expected::Skip => (false, true),
        };
        if !is_wanted && !can_be_wrong {
            return format_error(format!("Chunk length wrong: {}", chunk_name(kind)));
        }

        let start = self.at;
        let available = self.data.len() - start;
        let length = length as usize;
        if is_wanted {
            // The buffer only grows while there are more bytes to put into it.
            while self.buffer_size < length && self.buffer_size < available {
                if self.limit == 0 {
                    return Err(PngError::LimitsExceeded);
                }
                let more = self.buffer_size.min(self.limit);
                self.reserve(more)?;
                self.buffer_size += more;
            }
        }
        if available < length {
            return Err(PngError::Io(ErrorKind::UnexpectedEof));
        }
        self.at += length;
        let found = u32::from_be_bytes(self.take4()?);
        let body = &self.data[start..start + length];
        let sum = !self.crc.add(self.crc.add(u32::MAX, &kind), body);
        if sum != found {
            return if is_critical(kind) { Err(crc_error(found, sum, kind)) } else { Ok(None) };
        }
        Ok(if is_wanted { Some(body.to_vec()) } else { None })
    }

    /// Most of what can be wrong with chunks that are not critical is ignored.
    fn parse_chunk(&mut self, kind: [u8; 4], body: &[u8]) -> Result<(), PngError> {
        match &kind {
            b"IHDR" => format_error(at_most_once(kind)),
            b"PLTE" => {
                if self.palette.is_some() {
                    return format_error(at_most_once(kind));
                }
                self.palette = Some(body.to_vec());
                Ok(())
            }
            b"IEND" => format_error("IDAT or fdAT chunk is missing.".to_string()),
            b"tRNS" => {
                self.parse_transparency(body);
                Ok(())
            }
            b"bKGD" => self.parse_background(body),
            b"cICP" => self.parse_color_space(body),
            b"fcTL" => self.parse_frame_control(body),
            b"eXIf" => {
                if self.exif.is_none() {
                    self.exif = Some(body.to_vec());
                }
                Ok(())
            }
            b"iCCP" => {
                if !self.has_icc_profile {
                    self.has_icc_profile = true;
                    self.parse_icc_profile(body);
                }
                Ok(())
            }
            // The texts are not kept, but the png crate would keep them.
            b"tEXt" | b"zTXt" | b"iTXt" => self.reserve(body.len()),
            _ => Ok(()),
        }
    }

    fn parse_transparency(&mut self, body: &[u8]) {
        if self.transparency.is_some() {
            return;
        }
        // With fewer than 16 bits the first byte of each sample is not used.
        let is_deep = self.header.depth == 16;
        self.transparency = match self.header.color {
            Color::Grayscale if body.len() < 2 => None,
            Color::Grayscale if !is_deep => Some(vec![body[1]]),
            Color::Rgb if body.len() < 6 => None,
            Color::Rgb if !is_deep => Some(vec![body[1], body[3], body[5]]),
            Color::Grayscale | Color::Rgb => Some(body.to_vec()),
            Color::Indexed if self.palette.is_some() => Some(body.to_vec()),
            _ => None,
        };
    }

    fn parse_background(&mut self, body: &[u8]) -> Result<(), PngError> {
        if self.has_background {
            return Ok(());
        }
        let expected = match self.header.color {
            Color::Indexed if self.palette.is_none() => {
                return Err(PngError::Io(ErrorKind::InvalidData));
            }
            Color::Indexed => 1,
            Color::Grayscale | Color::GrayscaleAlpha => 2,
            Color::Rgb | Color::Rgba => 6,
        };
        self.has_background = body.len() == expected;
        Ok(())
    }

    fn parse_color_space(&mut self, body: &[u8]) -> Result<(), PngError> {
        if self.has_color_space || self.palette.is_some() {
            return Ok(());
        }
        if body[3] > 1 || body[2] != 0 {
            return Err(PngError::Io(ErrorKind::InvalidData));
        }
        self.has_color_space = true;
        Ok(())
    }

    /// The frames of an animation are not decoded, but what is said of the first one has to be right.
    fn parse_frame_control(&mut self, body: &[u8]) -> Result<(), PngError> {
        let frame = FrameControl {
            sequence: number(body, 0),
            width: number(body, 4),
            height: number(body, 8),
            x: number(body, 12),
            y: number(body, 16),
            dispose: body[24],
            blend: body[25],
        };
        let expected = self.sequence.map_or(0, |sequence| sequence + 1);
        if frame.sequence != expected {
            return format_error(format!(
                "Sequence is not in order, expected #{} got #{}.",
                expected, frame.sequence
            ));
        }
        self.sequence = Some(expected);
        if frame.dispose > 2 {
            return format_error(format!("Invalid dispose op {}.", frame.dispose));
        }
        if frame.blend > 1 {
            return format_error(format!("Invalid blend op {}.", frame.blend));
        }
        if frame.width == 0 || frame.height == 0 {
            return format_error("Invalid image dimensions".to_string());
        }
        let is_whole = (frame.width, frame.height) == self.dimensions();
        if frame.x != 0 || frame.y != 0 || !is_whole {
            return format_error("Sub frame is out-of-bounds.".to_string());
        }
        Ok(())
    }

    /// A name, a zero, the compression method and the compressed profile. A damaged one is ignored.
    fn parse_icc_profile(&mut self, body: &[u8]) {
        let Some(end) = body.iter().take(81).position(|byte| *byte == 0) else {
            return;
        };
        if end == 0 || body.get(end + 1) != Some(&0) {
            return;
        }
        let profile = zlib::decompress(&body[end + 2..], self.limit);
        if let Some(profile) = &profile {
            self.limit -= profile.len();
        }
        self.icc_profile = profile;
    }

    /// Decodes the image. Samples of 16 bits have their high byte first.
    pub(crate) fn decode(&self) -> Result<Vec<u8>, PngError> {
        ImageData::new(self).decode()
    }
}

fn at_most_once(kind: [u8; 4]) -> String {
    format!("Chunk {} must appear at most once.", chunk_name(kind))
}

fn expected_length(kind: [u8; 4]) -> Result<Expected, PngError> {
    Ok(match &kind {
        b"IHDR" => Expected::Length(13, 13),
        b"PLTE" => Expected::Length(3, 768),
        b"IEND" => Expected::Length(0, 0),
        b"tRNS" => Expected::Length(1, 256),
        b"fcTL" => Expected::Length(26, 26),
        b"cICP" => Expected::Length(4, 4),
        b"bKGD" => Expected::Length(1, 6),
        b"eXIf" | b"iCCP" | b"tEXt" | b"zTXt" | b"iTXt" => Expected::Length(0, u32::MAX >> 1),
        _ if is_critical(kind) => {
            let name = chunk_name(kind);
            return format_error(format!("Unrecognized critical chunk: {}", name));
        }
        _ => Expected::Skip,
    })
}

fn parse_header(body: &[u8]) -> Result<Header, PngError> {
    let (width, height) = (number(body, 0), number(body, 4));
    if width == 0 || height == 0 {
        return format_error("Invalid image dimensions".to_string());
    }
    let depth = body[8];
    let depth_name = match depth {
        1 => "One",
        2 => "Two",
        4 => "Four",
        8 => "Eight",
        16 => "Sixteen",
        _ => return format_error(format!("Invalid bit depth {}.", depth)),
    };
    let color = match body[9] {
        0 => Color::Grayscale,
        2 => Color::Rgb,
        3 => Color::Indexed,
        4 => Color::GrayscaleAlpha,
        6 => Color::Rgba,
        other => return format_error(format!("Invalid color type {}.", other)),
    };
    let is_valid = match color {
        Color::Grayscale => true,
        Color::Indexed => depth <= 8,
        _ => depth >= 8,
    };
    if !is_valid {
        return format_error(format!(
            "Invalid color/depth combination in header: {:?}/{}",
            color, depth_name
        ));
    }
    if body[10] != 0 {
        return format_error(format!("Unknown compression method {}.", body[10]));
    }
    if body[11] != 0 {
        return format_error(format!("Unknown filter method {}.", body[11]));
    }
    if body[12] > 1 {
        return format_error(format!("Unknown interlace method {}.", body[12]));
    }
    Ok(Header { width, height, depth, color, interlaced: body[12] == 1 })
}
