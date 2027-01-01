//! BMP for the image traits. A port of the decoder in the image crate.

use std::io::{Error, ErrorKind};

use crate::color::ColorType;
use crate::decoder::ImageDecoder;
use crate::error::{
    DecodingError, ImageError, ImageResult, UnsupportedError, UnsupportedErrorKind,
};
use crate::format::ImageFormat;

const CORE_HEADER: u32 = 12;
const INFO_HEADER: u32 = 40;
const V2_HEADER: u32 = 52;
const V3_HEADER: u32 = 56;
const V4_HEADER: u32 = 108;
const V5_HEADER: u32 = 124;

const LARGEST_SIDE: i32 = 0xffff;

/// Where in a pixel a channel is.
#[derive(Clone, Copy)]
struct Field {
    shift: u32,
    len: u32,
}

/// Red, green, blue and alpha, of which the last can have a length of zero.
type Fields = [Field; 4];

const fn fields(shifts: [u32; 3], len: u32) -> Fields {
    [
        Field { shift: shifts[0], len },
        Field { shift: shifts[1], len },
        Field { shift: shifts[2], len },
        Field { shift: 0, len: 0 },
    ]
}

enum Kind {
    /// Places in the palette, of as many bits as the pixels have.
    Palette,
    /// The same, compressed.
    Runs,
    /// Pixels of 3 bytes.
    Rgb24,
    /// Pixels of 2 or 4 bytes.
    Fields(Fields),
}

pub struct BmpDecoder {
    data: Vec<u8>,
    width: usize,
    height: usize,
    is_top_down: bool,
    has_alpha: bool,
    kind: Kind,
    bit_count: u16,
    /// Always 256 colours, black where the file has less.
    palette: Vec<[u8; 3]>,
    /// Where the pixels start.
    start: usize,
}

fn decoding<T>(message: String) -> ImageResult<T> {
    Err(ImageError::Decoding(DecodingError::new(ImageFormat::Bmp, message)))
}

fn unsupported<T>(feature: String) -> ImageResult<T> {
    let kind = UnsupportedErrorKind::GenericFeature(feature);
    Err(ImageError::Unsupported(UnsupportedError::new(Some(ImageFormat::Bmp), kind)))
}

fn corrupt<T>() -> ImageResult<T> {
    decoding("Corrupt RLE data".to_string())
}

fn invalid_bit_count<T>(kind: &str, bit_count: u16) -> ImageResult<T> {
    decoding(format!("Invalid channel bit count for {}: {}", kind, bit_count))
}

struct Input<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Input<'a> {
    fn take(&mut self, len: usize) -> ImageResult<&'a [u8]> {
        let rest = self.data.get(self.position..).unwrap_or(&[]);
        if rest.len() < len {
            let e = Error::new(ErrorKind::UnexpectedEof, "failed to fill whole buffer");
            return Err(ImageError::IoError(e));
        }
        self.position += len;
        Ok(&rest[..len])
    }

    fn u8(&mut self) -> ImageResult<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> ImageResult<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> ImageResult<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

impl Field {
    /// `max_len` is how many bits a pixel has.
    fn from_mask(mask: u32, max_len: u32) -> ImageResult<Field> {
        if mask == 0 {
            return Ok(Field { shift: 0, len: 0 });
        }
        let shift = mask.trailing_zeros();
        let len = mask.count_ones();
        if (mask >> shift).trailing_ones() != len {
            return decoding("Non-contiguous bitfield mask".to_string());
        }
        if len + shift > max_len {
            return decoding("Invalid bitfield mask".to_string());
        }
        // Only the 8 high bits matter.
        Ok(Field { shift: shift + len.saturating_sub(8), len: len.min(8) })
    }

    /// The channel, spread over the whole range.
    fn get(&self, pixel: u32) -> u8 {
        if self.len == 0 {
            return 0;
        }
        let largest = (1u32 << self.len) - 1;
        let value = pixel >> self.shift & largest;
        if self.len == 7 {
            // The high bit again, which is not quite the closest number.
            return (value << 1 | value >> 6) as u8;
        }
        ((value * 255 + largest / 2) / largest) as u8
    }
}

/// What the header says about the pixels. `compression` and `bit_count` are as in the file.
fn kind(compression: u32, bit_count: u16) -> ImageResult<Kind> {
    match (compression, bit_count) {
        (0, 1 | 2 | 4 | 8) => Ok(Kind::Palette),
        (0, 16) => Ok(Kind::Fields(fields([10, 5, 0], 5))),
        (0, 24) => Ok(Kind::Rgb24),
        (0, 32) => Ok(Kind::Fields(fields([16, 8, 0], 8))),
        (0, _) => invalid_bit_count("RGB", bit_count),
        (1, 8) => Ok(Kind::Runs),
        (1, _) => invalid_bit_count("RLE8", bit_count),
        (2, 4) => Ok(Kind::Runs),
        (2, _) => invalid_bit_count("RLE4", bit_count),
        // The masks follow later.
        (3, 16 | 32) => Ok(Kind::Fields(fields([0, 0, 0], 0))),
        (3, _) => invalid_bit_count("bitfields", bit_count),
        (4, _) => unsupported("JPEG compression".to_string()),
        (5, _) => unsupported("PNG compression".to_string()),
        (11..=13, _) => unsupported("CMYK format".to_string()),
        _ => decoding(format!("Unknown image compression type {}", compression)),
    }
}

fn check_size(width: i32, height: i32) -> ImageResult<()> {
    if width <= 0 || height <= 0 {
        return unsupported(format!(
            "Image dimensions ({}x{} w/3 channels) are too large",
            width, height
        ));
    }
    Ok(())
}

fn check_planes(input: &mut Input) -> ImageResult<()> {
    if input.u16()? != 1 {
        return decoding("More than one plane".to_string());
    }
    Ok(())
}

impl BmpDecoder {
    pub fn new(data: Vec<u8>) -> ImageResult<BmpDecoder> {
        let mut input = Input { data: data.as_slice(), position: 0 };
        if input.take(2)? != b"BM" {
            return decoding("BMP signature not found".to_string());
        }
        // The size of the file and two numbers that are reserved.
        input.take(4)?;
        input.take(4)?;
        let start = input.u32()? as usize;
        let header_start = input.position;
        let header_len = input.u32()?;
        let is_core = match header_len {
            CORE_HEADER => true,
            INFO_HEADER | V2_HEADER | V3_HEADER | V4_HEADER | V5_HEADER => false,
            0..CORE_HEADER => {
                return decoding(format!("Bitmap header too small ({} bytes)", header_len));
            }
            _ => {
                return unsupported(format!("Unknown bitmap header type (size={})", header_len));
            }
        };

        let (width, mut height, bit_count);
        let mut is_top_down = false;
        let mut colors_used = 0;
        let mut compression = 0;
        let mut kind_found;
        if is_core {
            width = i32::from(input.u16()?);
            height = i32::from(input.u16()?);
            check_size(width, height)?;
            check_planes(&mut input)?;
            bit_count = input.u16()?;
            if ![1, 4, 8, 24].contains(&bit_count) {
                return invalid_bit_count("RGB", bit_count);
            }
            kind_found = kind(0, bit_count)?;
        } else {
            width = input.u32()? as i32;
            height = input.u32()? as i32;
            if width < 0 {
                return decoding(format!("Negative width ({})", width));
            }
            if width > LARGEST_SIDE || height > LARGEST_SIDE {
                return decoding(format!(
                    "Image too large (one of ({}, {}) > soft limit of {})",
                    width, height, LARGEST_SIDE
                ));
            }
            if height == i32::MIN {
                return decoding("Invalid height".to_string());
            }
            is_top_down = height < 0;
            height = height.abs();
            check_size(width, height)?;
            check_planes(&mut input)?;
            bit_count = input.u16()?;
            compression = input.u32()?;
            if is_top_down && compression != 0 && compression != 3 {
                return decoding(format!("Invalid image type {} for top-down image.", compression));
            }
            kind_found = kind(compression, bit_count)?;
            // The size of the pixels, and how many there are per metre in both directions.
            input.take(4)?;
            input.take(4)?;
            input.take(4)?;
            colors_used = input.u32()?;
            // How many colours are important.
            input.take(4)?;
        }

        let mut has_alpha = false;
        let mut header_end = header_start + header_len as usize;
        if compression == 3 {
            let mut masks = [input.u32()?, input.u32()?, input.u32()?, 0];
            if [V3_HEADER, V4_HEADER, V5_HEADER].contains(&header_len) {
                masks[3] = input.u32()?;
            }
            let max_len = u32::from(bit_count);
            let mut found = fields([0, 0, 0], 0);
            for (field, mask) in found.iter_mut().zip(masks) {
                *field = Field::from_mask(mask, max_len)?;
            }
            if found[..3].iter().any(|field| field.len == 0) {
                return decoding(format!("Missing {}-bit bitfield mask", max_len));
            }
            has_alpha = masks[3] != 0;
            kind_found = Kind::Fields(found);
            if [INFO_HEADER, V4_HEADER, V5_HEADER].contains(&header_len) {
                header_end += 12;
            }
        }

        let mut palette = vec![[0u8; 3]; 256];
        if matches!(kind_found, Kind::Palette | Kind::Runs) {
            let most = 1u32 << bit_count;
            if colors_used > most {
                return decoding(format!(
                    "Palette size {} exceeds maximum size for BMP with bit count of {}",
                    colors_used, bit_count
                ));
            }
            let count = if colors_used == 0 { most } else { colors_used } as usize;
            let color_len = if is_core { 3usize } else { 4 };
            input.position = header_end;
            let colors = input.take(count * color_len)?;
            for (color, bytes) in palette.iter_mut().zip(colors.chunks_exact(color_len)) {
                *color = [bytes[2], bytes[1], bytes[0]];
            }
        }
        Ok(BmpDecoder {
            width: width as usize,
            height: height as usize,
            is_top_down,
            has_alpha,
            kind: kind_found,
            bit_count,
            palette,
            start,
            data,
        })
    }

    fn pixel_len(&self) -> usize {
        if self.has_alpha { 4 } else { 3 }
    }

    /// The part of the image for a row of the file, whose first one is mostly the last of the image.
    fn row<'b>(&self, buf: &'b mut [u8], row: usize) -> &'b mut [u8] {
        let len = self.width * self.pixel_len();
        let row = if self.is_top_down { row } else { self.height - 1 - row };
        &mut buf[row * len..][..len]
    }

    fn read_rows(&self, buf: &mut [u8]) -> ImageResult<()> {
        let mut input = Input { data: self.data.as_slice(), position: self.start };
        let bits = usize::from(self.bit_count);
        let row_len = (bits * self.width).div_ceil(32) * 4;
        for y in 0..self.height {
            let bytes = input.take(row_len)?;
            let pixels = self.row(buf, y).chunks_exact_mut(self.pixel_len());
            match &self.kind {
                Kind::Fields(fields) => {
                    for (pixel, bytes) in pixels.zip(bytes.chunks_exact(bits / 8)) {
                        let value =
                            bytes.iter().rev().fold(0u32, |all, byte| all << 8 | u32::from(*byte));
                        for (channel, field) in pixel.iter_mut().zip(fields.iter()) {
                            *channel = field.get(value);
                        }
                    }
                }
                Kind::Rgb24 => {
                    for (pixel, bytes) in pixels.zip(bytes.chunks_exact(3)) {
                        pixel.copy_from_slice(&[bytes[2], bytes[1], bytes[0]]);
                    }
                }
                _ => {
                    let mask = ((1u32 << bits) - 1) as u8;
                    for (x, pixel) in pixels.enumerate() {
                        let place = bytes[x * bits / 8] >> (8 - bits - x * bits % 8) & mask;
                        pixel.copy_from_slice(&self.palette[usize::from(place)]);
                    }
                }
            }
        }
        Ok(())
    }

    /// Reads pixels that are compressed as runs of one place in the palette, or with 4 bits of two.
    fn read_runs(&self, buf: &mut [u8]) -> ImageResult<()> {
        let mut input = Input { data: self.data.as_slice(), position: self.start };
        let is_small = self.bit_count == 4;
        let place = |bytes: &[u8], i: usize| {
            usize::from(match (is_small, i % 2) {
                (false, _) => bytes[i],
                (true, 0) => bytes[i / 2] >> 4,
                _ => bytes[i / 2] & 0xf,
            })
        };
        // What is skipped is black.
        buf.fill(0);
        let mut y = 0usize;
        while y < self.height {
            // The place in the row, and how far it would be if runs were not cut off at its end.
            let mut x = 0usize;
            let mut moved = 0usize;
            loop {
                let count = usize::from(input.u8()?);
                let value = input.u8()?;
                if count > 0 {
                    let fitting = count.min(self.width - x);
                    if is_small && fitting < count {
                        return corrupt();
                    }
                    let run = [value; 128];
                    let pixels = self.row(buf, y).chunks_exact_mut(3).skip(x).take(fitting);
                    for (i, pixel) in pixels.enumerate() {
                        let place = if is_small { place(&run, i) } else { usize::from(value) };
                        pixel.copy_from_slice(&self.palette[place]);
                    }
                    x += fitting;
                    moved += count;
                    continue;
                }
                match value {
                    0 => break,
                    1 => return Ok(()),
                    2 => {
                        let right = usize::from(input.u8()?);
                        let down = usize::from(input.u8()?);
                        if down > 0 {
                            y += down;
                            x = moved;
                            if y >= self.height {
                                return corrupt();
                            }
                        }
                        x += right;
                        moved += right;
                        if x > self.width {
                            return corrupt();
                        }
                    }
                    _ => {
                        let count = usize::from(value);
                        let len = if is_small { count.div_ceil(2) } else { count };
                        let Ok(bytes) = input.take(len + len % 2) else {
                            let e = Error::from(ErrorKind::UnexpectedEof);
                            return Err(ImageError::IoError(e));
                        };
                        if count > self.width - x {
                            return corrupt();
                        }
                        let pixels = self.row(buf, y).chunks_exact_mut(3).skip(x).take(count);
                        for (i, pixel) in pixels.enumerate() {
                            pixel.copy_from_slice(&self.palette[place(bytes, i)]);
                        }
                        x += count;
                        moved += count;
                    }
                }
            }
            y += 1;
        }
        Ok(())
    }
}

impl ImageDecoder for BmpDecoder {
    fn dimensions(&self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }

    fn color_type(&self) -> ColorType {
        if self.has_alpha { ColorType::Rgba8 } else { ColorType::Rgb8 }
    }

    fn read_image(self) -> ImageResult<Vec<u8>> {
        let mut buf = vec![0u8; self.total_bytes() as usize];
        if let Kind::Runs = self.kind {
            self.read_runs(buf.as_mut_slice())?;
        } else {
            self.read_rows(buf.as_mut_slice())?;
        }
        Ok(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers that image has in tables.
    #[test]
    fn spreads_channels_over_the_range() {
        let all = |len: u32| -> Vec<u8> {
            let field = Field { shift: 3, len };
            (0..1u32 << len).map(|value| field.get(value << 3)).collect()
        };
        assert_eq!(all(1), [0, 255]);
        assert_eq!(all(2), [0, 0x55, 0xaa, 255]);
        assert_eq!(all(3), [0, 36, 73, 109, 146, 182, 219, 255]);
        assert_eq!(all(4)[14], 238);
        assert_eq!(all(5)[..8], [0, 8, 16, 25, 33, 41, 49, 58]);
        assert_eq!(all(6)[10..13], [40, 45, 49]);
        assert_eq!(all(8)[77], 77);
    }
}
