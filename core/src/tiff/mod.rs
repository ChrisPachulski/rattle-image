//! TIFF: the first image of a file, in strips or tiles. A port of the tiff crate.
//!
//! Only images of the colours that the image crate takes are decoded. In a few cases of tiles that are
//! rarely seen the tiff crate mixes up parts of the image, and this does the same.

mod fax;
mod ifd;
mod stream;

use std::io;

use crate::error::{
    DecodingError, ImageError, ImageResult, UnsupportedError, UnsupportedErrorKind,
};
use crate::format::ImageFormat;
use ifd::{Directory, Input, Layout, Tag, Value, unexpected_value};
use stream::{Compression, Stream};

/// How much memory may be used.
#[derive(Clone, Debug)]
pub(crate) struct Limits {
    /// For the decoded image, and for the values of tags.
    pub(crate) decoded: usize,
    /// For a compressed piece of the image.
    pub(crate) compressed: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { decoded: 256 * 1024 * 1024, compressed: 128 * 1024 * 1024 }
    }
}

fn decoding(message: String) -> ImageError {
    ImageError::Decoding(DecodingError::new(ImageFormat::Tiff, message))
}

fn tiff_error<T>(message: String) -> ImageResult<T> {
    Err(decoding(format!("format error: {}", message)))
}

fn int_size() -> ImageError {
    decoding("platform or format size limits exceeded".to_string())
}

fn inconsistent<T>() -> ImageResult<T> {
    tiff_error("inconsistent sizes encountered".to_string())
}

pub(crate) fn unsupported<T>(feature: String) -> ImageResult<T> {
    let kind = UnsupportedErrorKind::GenericFeature(feature);
    Err(ImageError::Unsupported(UnsupportedError::new(Some(ImageFormat::Tiff), kind)))
}

fn end_of_data() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "failed to fill whole buffer")
}

fn end_of_file() -> ImageError {
    ImageError::IoError(end_of_data())
}

/// The kind of pixels, with the bits of a sample.
#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorType {
    Gray(u8),
    RGB(u8),
    RGBA(u8),
    CMYK(u8),
    CMYKA(u8),
    YCbCr(u8),
    Lab(u8),
    Multiband { bit_depth: u8, num_samples: u16 },
}

impl ColorType {
    fn num_samples(self) -> u16 {
        match self {
            ColorType::Gray(_) => 1,
            ColorType::RGB(_) | ColorType::YCbCr(_) | ColorType::Lab(_) => 3,
            ColorType::RGBA(_) | ColorType::CMYK(_) => 4,
            ColorType::CMYKA(_) => 5,
            ColorType::Multiband { num_samples, .. } => num_samples,
        }
    }
}

#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Interpretation {
    WhiteIsZero,
    BlackIsZero,
    RGB,
    RGBPalette,
    TransparencyMask,
    CMYK,
    YCbCr,
    CIELab,
    IccLab,
    ItuLab,
}

impl Interpretation {
    fn new(number: u16) -> Option<Interpretation> {
        Some(match number {
            0 => Interpretation::WhiteIsZero,
            1 => Interpretation::BlackIsZero,
            2 => Interpretation::RGB,
            3 => Interpretation::RGBPalette,
            4 => Interpretation::TransparencyMask,
            5 => Interpretation::CMYK,
            6 => Interpretation::YCbCr,
            8 => Interpretation::CIELab,
            9 => Interpretation::IccLab,
            10 => Interpretation::ItuLab,
            _ => return None,
        })
    }
}

/// What the numbers for sample formats are called.
#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SampleFormat {
    Uint,
    Int,
    IEEEFP,
    Void,
    Unknown(u16),
}

impl SampleFormat {
    fn new(number: u16) -> SampleFormat {
        match number {
            1 => SampleFormat::Uint,
            2 => SampleFormat::Int,
            3 => SampleFormat::IEEEFP,
            4 => SampleFormat::Void,
            _ => SampleFormat::Unknown(number),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Predictor {
    None,
    /// Samples are the differences from those to the left.
    Horizontal,
    /// The same with the bytes of floating point numbers, of which first come all the highest.
    FloatingPoint,
}

#[derive(Debug)]
pub(crate) struct TiffDecoder {
    data: Vec<u8>,
    layout: Layout,
    directory: Directory,
    limits: Limits,
    width: u32,
    height: u32,
    bits: u8,
    samples: u16,
    /// How many samples are colours or alpha that belongs to the kind of pixels.
    photometric_samples: u16,
    has_extra_alpha: bool,
    sample_format: Option<u16>,
    interpretation: Interpretation,
    compression: Compression,
    jpeg_tables: Option<Vec<u8>>,
    predictor: Predictor,
    /// Whether each sample has pieces of its own.
    is_planar: bool,
    is_tiled: bool,
    /// The size of a strip or tile.
    piece_width: u32,
    piece_height: u32,
    offsets: Vec<u64>,
    lengths: Vec<u64>,
}

/// The planes of an image after each other.
pub(crate) struct Planes {
    pub(crate) bytes: Vec<u8>,
    pub(crate) count: usize,
    pub(crate) stride: usize,
}

/// Where the pieces go, all in bytes.
struct Places {
    /// A row of the image.
    row: usize,
    /// A row of a piece without samples that are left out, and as it is in the file.
    piece_row: usize,
    stored_row: usize,
    /// All rows of a line of pieces, and all of a plane.
    pieces_across: usize,
    plane: usize,
    /// How many pieces there are.
    across: u32,
    per_plane: u32,
    /// How many samples a pixel has in a plane in the file, and how many are kept.
    stored_samples: u16,
    samples: u16,
}

fn row_bytes(width: u32, bits: u8, samples: u16) -> usize {
    (u64::from(width) * u64::from(bits) * u64::from(samples)).div_ceil(8) as usize
}

/// Reads the numbers of a tag, each of which has to be small enough.
fn numbers_up_to(value: Option<Value>, tag: Tag, max: u64) -> ImageResult<Option<Vec<u64>>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let numbers = value.into_u64_vec()?;
    if numbers.iter().any(|number| *number > max) {
        return unexpected_value(tag);
    }
    Ok(Some(numbers))
}

impl TiffDecoder {
    pub(crate) fn new(data: Vec<u8>) -> ImageResult<TiffDecoder> {
        let no_signature = || tiff_error("TIFF signature not found".to_string());
        let is_big_endian = match data.get(..2) {
            Some(b"II") => false,
            Some(b"MM") => true,
            _ => return no_signature(),
        };
        let mut layout = Layout { is_big_endian, is_bigtiff: false };
        let mut input = Input::new(data.as_slice(), 2, layout);
        let offset = match input.number(2)? {
            42 => input.number(4)?,
            43 => {
                layout.is_bigtiff = true;
                // The size of offsets, and nothing.
                if input.number(2)? != 8 {
                    return no_signature();
                }
                if input.number(2)? != 0 {
                    return no_signature();
                }
                input.number(8)?
            }
            _ => return tiff_error("TIFF signature invalid".to_string()),
        };
        let (directory, next) = Directory::read(data.as_slice(), offset, layout)?;
        if next != 0 && next == offset {
            return tiff_error("file contained a cycle in the list of IFDs".to_string());
        }
        TiffDecoder::from_directory(data, layout, directory)
    }

    fn from_directory(
        data: Vec<u8>,
        layout: Layout,
        directory: Directory,
    ) -> ImageResult<TiffDecoder> {
        let limits = Limits::default();
        let find = |tag: Tag| directory.find(data.as_slice(), &limits, tag);
        let find_u16 = |tag: Tag| -> ImageResult<Option<u16>> {
            match find(tag)? {
                Some(value) => Ok(Some(value.into_u16()?)),
                None => Ok(None),
            }
        };
        let require_u32 = |tag: Tag| -> ImageResult<u32> {
            match find(tag)? {
                Some(value) => value.into_u32(),
                None => tiff_error(format!("required tag `{:?}` not found", tag)),
            }
        };

        let width = require_u32(Tag::ImageWidth)?;
        let height = require_u32(Tag::ImageLength)?;
        if width == 0 || height == 0 {
            return tiff_error(format!("invalid dimensions: {}x{}", width, height));
        }
        let number = find_u16(Tag::PhotometricInterpretation)?;
        let Some(interpretation) = number.and_then(Interpretation::new) else {
            return unsupported("unknown photometric interpretation".to_string());
        };
        let compression = Compression::new(find_u16(Tag::Compression)?.unwrap_or(1));
        let mut jpeg_tables = None;
        if compression == Compression::ModernJPEG
            && let Some(value) = find(Tag::JPEGTables)?
        {
            let tables = value.into_u8_vec()?;
            if tables.len() < 2 {
                return unexpected_value(Tag::JPEGTables);
            }
            jpeg_tables = Some(tables);
        }
        let samples = find_u16(Tag::SamplesPerPixel)?.unwrap_or(1);
        if samples == 0 {
            return tiff_error("samples per pixel is zero".to_string());
        }
        let extra_samples = match find(Tag::ExtraSamples)? {
            Some(value) => value.into_u16_vec()?,
            None => Vec::new(),
        };
        let Some(photometric_samples) = usize::from(samples).checked_sub(extra_samples.len())
        else {
            return inconsistent();
        };

        let tag = Tag::SampleFormat;
        let sample_format = match numbers_up_to(find(tag)?, tag, 0xffff)? {
            Some(formats) => {
                let Some(format) = formats.first() else {
                    return unexpected_value(tag);
                };
                if formats.iter().any(|other| other != format) {
                    let formats = formats.iter().map(|format| SampleFormat::new(*format as u16));
                    let formats: Vec<SampleFormat> = formats.collect();
                    return unsupported(format!("sample format {:?} is unsupported", formats));
                }
                Some(*format as u16)
            }
            None => None,
        };
        let tag = Tag::BitsPerSample;
        let bits = numbers_up_to(find(tag)?, tag, 0xff)?.unwrap_or(vec![1]);
        if bits.len() != usize::from(samples) && bits.len() != 1 {
            return inconsistent();
        }
        if bits[0] == 0 || bits.iter().any(|other| *other != bits[0]) {
            return unsupported(format!("inconsistent bits per sample: {:?}", bits));
        }

        let predictor = match find_u16(Tag::Predictor)? {
            None | Some(1) => Predictor::None,
            Some(2) => Predictor::Horizontal,
            Some(3) => Predictor::FloatingPoint,
            Some(n) => return tiff_error(format!("unknown predictor “{}” encountered", n)),
        };
        let is_planar = match find_u16(Tag::PlanarConfiguration)? {
            None | Some(1) => false,
            Some(2) => true,
            Some(n) => return tiff_error(format!("unknown planar configuration “{}”", n)),
        };
        let tag = Tag::ChromaSubsampling;
        if let Some(subsampling) = numbers_up_to(find(tag)?, tag, 0xffff)?
            && subsampling.len() != 2
        {
            return tiff_error(format!(
                "tag `{:?}` with incorrect number of elements ({}) encountered",
                tag,
                subsampling.len()
            ));
        }

        let planes = if is_planar { samples } else { 1 };
        let find_places = |tag: Tag| -> ImageResult<Vec<u64>> {
            match find(tag)? {
                Some(value) => value.into_u64_vec(),
                None => Ok(Vec::new()),
            }
        };
        let has = |tag: Tag| directory.contains(tag);
        let has_strips = (has(Tag::StripByteCounts), has(Tag::StripOffsets));
        let has_tiles = (has(Tag::TileByteCounts), has(Tag::TileOffsets));
        let is_tiled = match (has_strips, has_tiles) {
            ((true, true), (false, false)) => false,
            ((false, false), (true, true)) => true,
            _ => {
                return tiff_error(
                    "file should contain either (StripByteCounts and StripOffsets) or \
                     (TileByteCounts and TileOffsets), other combination was found"
                        .to_string(),
                );
            }
        };
        let (piece_width, piece_height, offsets, lengths);
        if is_tiled {
            piece_width = require_u32(Tag::TileWidth)?;
            piece_height = require_u32(Tag::TileLength)?;
            if piece_width == 0 {
                return unexpected_value(Tag::TileWidth);
            }
            if piece_height == 0 {
                return unexpected_value(Tag::TileLength);
            }
            offsets = find_places(Tag::TileOffsets)?;
            lengths = find_places(Tag::TileByteCounts)?;
            let count = u64::from(height.div_ceil(piece_height))
                .wrapping_mul(u64::from(width.div_ceil(piece_width)))
                .wrapping_mul(u64::from(planes));
            if offsets.len() != lengths.len() || offsets.len() as u64 != count {
                return inconsistent();
            }
        } else {
            offsets = find_places(Tag::StripOffsets)?;
            lengths = find_places(Tag::StripByteCounts)?;
            piece_width = width;
            piece_height = match find(Tag::RowsPerStrip)? {
                Some(value) => value.into_u32()?,
                None => height,
            };
            if offsets.len() != lengths.len()
                || piece_height == 0
                || offsets.len() as u32
                    != height.div_ceil(piece_height).wrapping_mul(u32::from(planes))
            {
                return inconsistent();
            }
        }
        Ok(TiffDecoder {
            layout,
            limits: limits.clone(),
            width,
            height,
            bits: bits[0] as u8,
            samples,
            photometric_samples: photometric_samples as u16,
            has_extra_alpha: matches!(extra_samples.first(), Some(1 | 2)),
            sample_format,
            interpretation,
            compression,
            jpeg_tables,
            predictor,
            is_planar,
            is_tiled,
            piece_width,
            piece_height,
            offsets,
            lengths,
            directory,
            data,
        })
    }

    pub(crate) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The number for the format of samples, if the file has one.
    pub(crate) fn sample_format(&self) -> Option<u16> {
        self.sample_format
    }

    pub(crate) fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    pub(crate) fn icc_profile(&self) -> Option<Vec<u8>> {
        let value = self.directory.find(self.data.as_slice(), &self.limits, Tag::IccProfile);
        value.ok()??.into_u8_vec().ok()
    }

    /// The number that Exif has for it, too.
    pub(crate) fn orientation(&self) -> ImageResult<Option<u16>> {
        let value = self.directory.find(self.data.as_slice(), &self.limits, Tag::Orientation)?;
        Ok(value.and_then(|value| value.into_u16().ok()))
    }

    pub(crate) fn color_type(&self) -> ImageResult<ColorType> {
        let bits = self.bits;
        let color = match (self.interpretation, self.photometric_samples) {
            (Interpretation::RGB, 3) if !self.has_extra_alpha => ColorType::RGB(bits),
            (Interpretation::RGB, 3 | 4) => ColorType::RGBA(bits),
            (Interpretation::CMYK, 4) if !self.has_extra_alpha => ColorType::CMYK(bits),
            (Interpretation::CMYK, 4 | 5) => ColorType::CMYKA(bits),
            (Interpretation::YCbCr, 3) => ColorType::YCbCr(bits),
            (Interpretation::BlackIsZero | Interpretation::WhiteIsZero, _) => {
                if self.samples == 1 {
                    ColorType::Gray(bits)
                } else {
                    ColorType::Multiband { bit_depth: bits, num_samples: self.samples }
                }
            }
            (Interpretation::IccLab, 3) if matches!(self.sample_format, None | Some(1)) => {
                ColorType::Lab(bits)
            }
            _ => {
                let name = match self.interpretation {
                    Interpretation::ItuLab => Interpretation::CIELab,
                    name => name,
                };
                return unsupported(format!(
                    "Photometric interpretation {:?} with bits per sample {:?} is unsupported",
                    name,
                    vec![bits; usize::from(self.samples)]
                ));
            }
        };
        Ok(color)
    }

    fn places(&self, color: ColorType) -> ImageResult<Places> {
        let (stored_samples, samples) =
            if self.is_planar { (1, 1) } else { (self.samples, color.num_samples()) };
        let row = row_bytes(self.width, self.bits, samples);
        let rows = |count: u32| match row.checked_mul(count as usize) {
            Some(bytes) => Ok(bytes),
            None => Err(ImageError::out_of_memory()),
        };
        let pieces_across = rows(self.piece_height)?;
        let plane = rows(self.height)?;
        let across = self.width.div_ceil(self.piece_width);
        let piece_bits = u64::from(self.piece_width) * u64::from(self.bits) * u64::from(samples);
        if across > 1 && !piece_bits.is_multiple_of(8) {
            return unsupported("tile rows are not aligned to byte boundaries".to_string());
        }
        let planes = if self.is_planar { u32::from(self.samples) } else { 1 };
        Ok(Places {
            row,
            piece_row: row_bytes(self.piece_width, self.bits, samples),
            stored_row: row_bytes(self.piece_width, self.bits, stored_samples),
            pieces_across,
            plane,
            across,
            per_plane: self.offsets.len() as u32 / planes,
            stored_samples,
            samples,
        })
    }

    /// Decodes the image, or only its first plane if all would be larger than the limit. Samples get the
    /// byte order of the machine.
    pub(crate) fn read_image(&self, color: ColorType) -> ImageResult<Planes> {
        let places = self.places(color)?;
        let all_planes = usize::from(color.num_samples() / places.samples);
        let Some(total) = places.plane.checked_mul(all_planes) else {
            return Err(ImageError::out_of_memory());
        };
        let is_all = total <= self.limits.decoded;
        let len = if is_all { total } else { places.plane };
        let sample_size = usize::from(self.bits.div_ceil(8));
        if len.div_ceil(sample_size) > self.limits.decoded / sample_size {
            return Err(ImageError::out_of_memory());
        }
        let mut bytes = vec![0u8; len.div_ceil(sample_size) * sample_size];
        let count = if is_all { all_planes } else { 1 };
        for piece in 0..places.per_plane {
            let x = (piece % places.across) as usize;
            let y = (piece / places.across) as usize;
            let start = y * places.pieces_across + x * places.piece_row;
            for plane in 0..count {
                let piece = piece as usize + plane * places.per_plane as usize;
                self.read_piece(&mut bytes[plane * places.plane + start..], &places, color, piece)?;
            }
        }
        if !is_all {
            return Err(ImageError::out_of_memory());
        }
        Ok(Planes { bytes, count, stride: places.plane })
    }

    /// The size of a piece without what is outside of the image.
    fn piece_size(&self, piece: usize) -> (u32, usize) {
        let (full_width, full_height) = (self.piece_width as usize, self.piece_height as usize);
        let (width, height) = (self.width as usize, self.height as usize);
        let across = width.div_ceil(full_width);
        let down = height.div_ceil(full_height);
        let (x, mut y) = (piece % across, piece / across);
        if !self.is_tiled {
            y %= down;
        }
        // Tiles of all planes but the first are never cut off at the bottom.
        let piece_height = if y == down - 1 { height - y * full_height } else { full_height };
        let piece_width = if x == across - 1 { width - x * full_width } else { full_width };
        (piece_width as u32, piece_height)
    }

    /// Decodes a strip or tile to where it starts in `out`.
    fn read_piece(
        &self,
        out: &mut [u8],
        places: &Places,
        color: ColorType,
        piece: usize,
    ) -> ImageResult<()> {
        let is_float = self.sample_format == Some(3);
        match self.predictor {
            Predictor::Horizontal if self.bits < 8 => {
                return unsupported(format!("horizontal predictor for {:?} is unsupported", color));
            }
            Predictor::FloatingPoint if self.bits < 8 || !is_float => {
                return unsupported(format!(
                    "floating point predictor for {:?} is unsupported",
                    color
                ));
            }
            _ => {}
        }
        let len = self.lengths[piece];
        if len > self.limits.compressed as u64 {
            return Err(ImageError::out_of_memory());
        }
        let (width, height) = self.piece_size(piece);
        let row_len = row_bytes(width, self.bits, places.samples);
        // Here the tiff crate panics.
        if out.len() < places.row * (height - 1) + row_len {
            return inconsistent();
        }
        let mut input = Stream::new(
            self.data.as_slice(),
            self.offsets[piece],
            len,
            self.compression,
            self.jpeg_tables.as_deref(),
            (self.piece_width, self.piece_height),
        )?;

        // For rows that are put together in another order.
        let mut scratch: Vec<u8> = Vec::new();
        let stored_row = places.stored_row;
        let has_all_samples = places.stored_samples == places.samples;
        if places.row == stored_row && has_all_samples {
            let rows = &mut out[..stored_row * height];
            input.read_exact(rows)?;
            for row in rows.chunks_exact_mut(stored_row) {
                self.restore_row(row, places.stored_samples, &mut scratch);
                self.invert(row);
            }
            return Ok(());
        }
        let rows = out.chunks_mut(places.row).take(height);
        if stored_row > row_len && self.predictor == Predictor::FloatingPoint {
            // The bytes of the numbers are spread over all of the row, with what is outside.
            let mut stored = vec![0u8; stored_row];
            for row in rows {
                input.read_exact(stored.as_mut_slice())?;
                let row = &mut row[..row_len];
                restore_floats(stored.as_mut_slice(), row, places.stored_samples);
                self.invert(row);
            }
        } else if has_all_samples {
            for row in rows {
                let row = &mut row[..row_len];
                input.read_exact(row)?;
                input.skip(stored_row - row_len)?;
                self.restore_row(row, places.stored_samples, &mut scratch);
                self.invert(row);
            }
        } else {
            let pixel = row_bytes(1, self.bits, places.samples);
            let stored_pixel = row_bytes(1, self.bits, places.stored_samples);
            let mut stored = vec![0u8; stored_row];
            for row in rows {
                input.read_exact(stored.as_mut_slice())?;
                for (to, from) in row.chunks_exact_mut(pixel).zip(stored.chunks_exact(stored_pixel))
                {
                    to.copy_from_slice(&from[..pixel]);
                }
                // As in the tiff crate this is the row of the image, not only of the piece, and the
                // samples that were left out are counted.
                self.restore_row(row, places.stored_samples, &mut scratch);
                self.invert(row);
            }
        }
        Ok(())
    }

    /// Undoes the predictor, and gives samples the byte order of the machine.
    fn restore_row(&self, row: &mut [u8], samples: u16, scratch: &mut Vec<u8>) {
        if self.predictor == Predictor::FloatingPoint {
            scratch.clear();
            scratch.extend_from_slice(row);
            restore_floats(scratch.as_mut_slice(), row, samples);
            return;
        }
        let size = usize::from(self.bits.div_ceil(8));
        if self.layout.is_big_endian && size > 1 {
            for sample in row.chunks_exact_mut(size) {
                sample.reverse();
            }
        }
        if self.predictor == Predictor::Horizontal {
            let before = usize::from(samples) * size;
            match size {
                1 => {
                    for i in before..row.len() {
                        row[i] = row[i].wrapping_add(row[i - before]);
                    }
                }
                2 => {
                    for i in (before..row.len()).step_by(2) {
                        let difference = u16::from_le_bytes([row[i], row[i + 1]]);
                        let left = u16::from_le_bytes([row[i - before], row[i - before + 1]]);
                        row[i..i + 2].copy_from_slice(&difference.wrapping_add(left).to_le_bytes());
                    }
                }
                _ => {
                    for i in (before..row.len()).step_by(4) {
                        let number = |at: usize| {
                            u32::from_le_bytes([row[at], row[at + 1], row[at + 2], row[at + 3]])
                        };
                        let sum = number(i).wrapping_add(number(i - before));
                        row[i..i + 4].copy_from_slice(&sum.to_le_bytes());
                    }
                }
            }
        }
    }

    /// Turns white into black if the file has them the other way around. Only grey can.
    fn invert(&self, row: &mut [u8]) {
        if self.interpretation == Interpretation::WhiteIsZero {
            for byte in row.iter_mut() {
                *byte = !*byte;
            }
        }
    }
}

/// Undoes the floating point predictor for numbers of 4 bytes. `out` can be shorter than `stored`.
fn restore_floats(stored: &mut [u8], out: &mut [u8], samples: u16) {
    let samples = usize::from(samples);
    for i in samples..stored.len() {
        stored[i] = stored[i].wrapping_add(stored[i - samples]);
    }
    let part = stored.len() / 4;
    for (i, number) in out.chunks_exact_mut(4).enumerate() {
        for (byte, to) in number.iter_mut().enumerate() {
            *to = stored[(3 - byte) * part + i];
        }
    }
}
