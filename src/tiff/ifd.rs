//! The directory of a TIFF file, which has the tags of an image, and their values.

use std::collections::BTreeMap;

use super::{Limits, int_size, tiff_error};
use crate::error::{ImageError, ImageResult};

/// The tags that matter here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tag {
    ImageWidth = 256,
    ImageLength = 257,
    BitsPerSample = 258,
    Compression = 259,
    PhotometricInterpretation = 262,
    StripOffsets = 273,
    Orientation = 274,
    SamplesPerPixel = 277,
    RowsPerStrip = 278,
    StripByteCounts = 279,
    PlanarConfiguration = 284,
    Predictor = 317,
    TileWidth = 322,
    TileLength = 323,
    TileOffsets = 324,
    TileByteCounts = 325,
    ExtraSamples = 338,
    SampleFormat = 339,
    JPEGTables = 347,
    ChromaSubsampling = 530,
    IccProfile = 34675,
}

/// What the numbers of a value are. Only the kinds that matter here are told apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Byte,
    Short,
    /// Of 4 or 8 bytes.
    Long,
    /// The place of another directory, also of 4 or 8 bytes.
    Ifd,
    Other,
}

#[derive(Clone, Debug)]
pub(crate) enum Value {
    One(Kind, u64),
    List(Kind, Vec<u64>),
    Rational(u32, u32),
    Ascii(String),
}

fn invalid_type<T>() -> ImageResult<T> {
    tiff_error("tag has invalid type".to_string())
}

fn invalid_tag<T>() -> ImageResult<T> {
    tiff_error("image contains invalid tag".to_string())
}

pub(crate) fn unexpected_value<T>(tag: Tag) -> ImageResult<T> {
    tiff_error(format!("tag `{:?}` did not have the expected value type", tag))
}

fn to_u16(kind: Kind, number: u64) -> ImageResult<u16> {
    match kind {
        Kind::Byte | Kind::Short | Kind::Long => u16::try_from(number).map_err(|_| int_size()),
        _ => invalid_type(),
    }
}

impl Value {
    pub(crate) fn into_u16(self) -> ImageResult<u16> {
        match self {
            Value::One(kind, number) => to_u16(kind, number),
            _ => invalid_type(),
        }
    }

    pub(crate) fn into_u32(self) -> ImageResult<u32> {
        match self {
            Value::One(kind, number) if kind != Kind::Other => {
                u32::try_from(number).map_err(|_| int_size())
            }
            _ => invalid_type(),
        }
    }

    pub(crate) fn into_u8_vec(self) -> ImageResult<Vec<u8>> {
        match self {
            Value::One(Kind::Byte, number) => Ok(vec![number as u8]),
            Value::List(kind, numbers) if kind == Kind::Byte || numbers.is_empty() => {
                Ok(numbers.iter().map(|number| *number as u8).collect())
            }
            _ => invalid_type(),
        }
    }

    pub(crate) fn into_u16_vec(self) -> ImageResult<Vec<u16>> {
        match self {
            Value::One(Kind::Byte | Kind::Short, number) => Ok(vec![number as u16]),
            Value::List(kind, numbers) => {
                numbers.iter().map(|number| to_u16(kind, *number)).collect()
            }
            _ => invalid_type(),
        }
    }

    pub(crate) fn into_u64_vec(self) -> ImageResult<Vec<u64>> {
        match self {
            Value::One(kind, number) if kind != Kind::Other => Ok(vec![number]),
            Value::List(kind, numbers) if kind != Kind::Other || numbers.is_empty() => Ok(numbers),
            Value::Rational(numerator, denominator) => {
                Ok(vec![u64::from(numerator), u64::from(denominator)])
            }
            Value::Ascii(text) => Ok(text.chars().map(|c| u64::from(u32::from(c))).collect()),
            _ => invalid_type(),
        }
    }
}

/// How numbers are stored in the file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub(crate) is_big_endian: bool,
    /// Whether offsets have 8 bytes.
    pub(crate) is_bigtiff: bool,
}

impl Layout {
    fn number(&self, bytes: &[u8]) -> u64 {
        let mut number = 0u64;
        for i in 0..bytes.len() {
            let byte = if self.is_big_endian { bytes[i] } else { bytes[bytes.len() - 1 - i] };
            number = number << 8 | u64::from(byte);
        }
        number
    }
}

pub(crate) struct Input<'a> {
    data: &'a [u8],
    position: u64,
    layout: Layout,
}

impl<'a> Input<'a> {
    pub(crate) fn new(data: &'a [u8], position: u64, layout: Layout) -> Input<'a> {
        Input { data, position, layout }
    }

    fn take(&mut self, len: u64) -> ImageResult<&'a [u8]> {
        let size = self.data.len() as u64;
        if self.position > size || len > size - self.position {
            return Err(super::end_of_file());
        }
        let start = self.position as usize;
        self.position += len;
        Ok(&self.data[start..start + len as usize])
    }

    /// Reads a number of some bytes.
    pub(crate) fn number(&mut self, len: u64) -> ImageResult<u64> {
        let layout = self.layout;
        Ok(layout.number(self.take(len)?))
    }
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    /// The type of the value, as a number.
    kind: u16,
    count: u64,
    /// The value if it fits, or where it is.
    field: [u8; 8],
}

/// How many bytes a number has in the types of values, or `None` for unknown types.
fn size_of_kind(kind: u16) -> Option<u64> {
    match kind {
        BYTE | ASCII | SBYTE | UNDEFINED => Some(1),
        SHORT | SSHORT => Some(2),
        LONG | SLONG | FLOAT | IFD => Some(4),
        RATIONAL | SRATIONAL | DOUBLE | LONG8 | SLONG8 | IFD8 => Some(8),
        _ => None,
    }
}

const BYTE: u16 = 1;
const ASCII: u16 = 2;
const SHORT: u16 = 3;
const LONG: u16 = 4;
const RATIONAL: u16 = 5;
const SBYTE: u16 = 6;
const UNDEFINED: u16 = 7;
const SSHORT: u16 = 8;
const SLONG: u16 = 9;
const SRATIONAL: u16 = 10;
const FLOAT: u16 = 11;
const DOUBLE: u16 = 12;
const IFD: u16 = 13;
const LONG8: u16 = 16;
const SLONG8: u16 = 17;
const IFD8: u16 = 18;

/// How much memory the tiff crate needs for a number in a list, which counts towards the limits.
const NUMBER_SIZE: usize = 32;

impl Entry {
    fn value(&self, data: &[u8], layout: Layout, limits: &Limits) -> ImageResult<Value> {
        if self.count == 0 {
            return Ok(Value::List(Kind::Other, Vec::new()));
        }
        let size = size_of_kind(self.kind).unwrap_or(1);
        let Some(len) = self.count.checked_mul(size) else {
            return Err(ImageError::out_of_memory());
        };
        let mut kind = match self.kind {
            BYTE | UNDEFINED => Kind::Byte,
            SHORT => Kind::Short,
            LONG | LONG8 => Kind::Long,
            IFD | IFD8 => Kind::Ifd,
            _ => Kind::Other,
        };
        let is_here = len <= 4 || layout.is_bigtiff && len <= 8;
        let bytes = if is_here {
            &self.field[..len as usize]
        } else {
            let offset_len = if layout.is_bigtiff { 8 } else { 4 };
            let offset = layout.number(&self.field[..offset_len]);
            // Only lists are limited.
            let most = match self.kind {
                _ if self.count == 1 => usize::MAX,
                ASCII => limits.decoded,
                _ => limits.decoded / NUMBER_SIZE,
            };
            if self.count > most as u64 {
                return Err(ImageError::out_of_memory());
            }
            Input::new(data, offset, layout).take(len)?
        };
        if self.kind == ASCII {
            return ascii(bytes, is_here);
        }
        if self.count == 1 {
            return Ok(if self.kind == RATIONAL {
                let part = |at: usize| layout.number(&bytes[at..at + 4]) as u32;
                Value::Rational(part(0), part(4))
            } else {
                Value::One(kind, layout.number(bytes))
            });
        }
        if is_here && self.kind == BYTE {
            // These are longer numbers in the tiff crate.
            kind = Kind::Long;
        }
        let numbers = bytes.chunks_exact(size as usize).map(|bytes| layout.number(bytes));
        Ok(Value::List(kind, numbers.collect()))
    }
}

/// Short texts have to end with a zero, and in others what follows one is left out.
fn ascii(bytes: &[u8], is_short: bool) -> ImageResult<Value> {
    let bytes = if is_short {
        let is_ok = bytes.is_ascii() && bytes[bytes.len() - 1] == 0;
        if !is_ok {
            return invalid_tag();
        }
        let start = bytes.iter().position(|byte| *byte != 0).unwrap_or(bytes.len());
        let end = bytes.iter().rposition(|byte| *byte != 0).map_or(start, |last| last + 1);
        &bytes[start..end]
    } else {
        let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
        &bytes[..end]
    };
    match String::from_utf8(bytes.to_vec()) {
        Ok(text) => Ok(Value::Ascii(text)),
        Err(_) => invalid_tag(),
    }
}

#[derive(Debug)]
pub(crate) struct Directory {
    layout: Layout,
    entries: BTreeMap<u16, Entry>,
}

impl Directory {
    /// Reads the directory at an offset, and also returns where the next is, or 0.
    pub(crate) fn read(data: &[u8], offset: u64, layout: Layout) -> ImageResult<(Directory, u64)> {
        let mut input = Input::new(data, offset, layout);
        let offset_len = if layout.is_bigtiff { 8 } else { 4 };
        let count = input.number(if layout.is_bigtiff { 8 } else { 2 })?;
        let mut entries = BTreeMap::new();
        for _ in 0..count {
            let tag = input.number(2)? as u16;
            let kind = input.number(2)? as u16;
            if size_of_kind(kind).is_none() {
                // In a BigTIFF this is only a part of the entry, as in the tiff crate.
                input.take(8)?;
                continue;
            }
            let count = input.number(offset_len)?;
            let mut field = [0u8; 8];
            field[..offset_len as usize].copy_from_slice(input.take(offset_len)?);
            entries.insert(tag, Entry { kind, count, field });
        }
        let next = input.number(offset_len)?;
        Ok((Directory { layout, entries }, next))
    }

    pub(crate) fn contains(&self, tag: Tag) -> bool {
        self.entries.contains_key(&(tag as u16))
    }

    pub(crate) fn find(
        &self,
        data: &[u8],
        limits: &Limits,
        tag: Tag,
    ) -> ImageResult<Option<Value>> {
        match self.entries.get(&(tag as u16)) {
            Some(entry) => Ok(Some(entry.value(data, self.layout, limits)?)),
            None => Ok(None),
        }
    }
}
