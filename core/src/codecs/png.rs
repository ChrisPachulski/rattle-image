//! PNG for the image traits.

use std::io::{self, Write};

use crate::color::{ColorType, ExtendedColorType};
use crate::decoder::{ImageDecoder, Limits};
use crate::encoder::{ImageEncoder, check_length};
use crate::error::{DecodingError, ImageError, ImageResult, UnsupportedError};
use crate::format::ImageFormat;
use crate::png::{self, Color, PngError};

pub struct PngDecoder {
    inner: png::PngDecoder,
    color_type: ColorType,
}

fn decoding(e: PngError) -> ImageError {
    match e {
        PngError::Io(kind) => ImageError::IoError(io::Error::from(kind)),
        PngError::Format(_) => ImageError::Decoding(DecodingError::new(ImageFormat::Png, e)),
        PngError::LimitsExceeded => ImageError::out_of_memory(),
    }
}

impl PngDecoder {
    pub fn new(input: Vec<u8>) -> ImageResult<PngDecoder> {
        PngDecoder::with_limits(input, Limits::no_limits())
    }

    pub fn with_limits(input: Vec<u8>, limits: Limits) -> ImageResult<PngDecoder> {
        let limit = limits.max_alloc.map_or(usize::MAX, |bytes| bytes as usize);
        let mut inner = png::PngDecoder::new(input, limit).map_err(decoding)?;
        let (width, height) = inner.dimensions();
        limits.check_dimensions(width, height)?;
        inner.read_until_image_data().map_err(decoding)?;
        let (color, depth) = inner.output_color();
        let color_type = match (color, depth) {
            (Color::Grayscale, 16) => ColorType::L16,
            (Color::Grayscale, _) => ColorType::L8,
            (Color::GrayscaleAlpha, 16) => ColorType::La16,
            (Color::GrayscaleAlpha, _) => ColorType::La8,
            (Color::Rgba, 16) => ColorType::Rgba16,
            (Color::Rgba, _) => ColorType::Rgba8,
            (_, 16) => ColorType::Rgb16,
            _ => ColorType::Rgb8,
        };
        Ok(PngDecoder { inner, color_type })
    }
}

/// Puts the bytes of samples of 16 bits, of which the high one is first, into the machine's order, or back.
fn reorder(samples: &mut [u8]) {
    for sample in samples.chunks_exact_mut(2) {
        let bytes = u16::from_be_bytes([sample[0], sample[1]]).to_ne_bytes();
        sample.copy_from_slice(&bytes);
    }
}

impl ImageDecoder for PngDecoder {
    fn dimensions(&self) -> (u32, u32) {
        self.inner.dimensions()
    }

    fn color_type(&self) -> ColorType {
        self.color_type
    }

    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(self.inner.icc_profile.clone())
    }

    fn exif_metadata(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(self.inner.exif.clone())
    }

    fn read_image(self) -> ImageResult<Vec<u8>> {
        let mut pixels = self.inner.decode().map_err(decoding)?;
        if self.inner.output_color().1 == 16 {
            reorder(pixels.as_mut_slice());
        }
        Ok(pixels)
    }
}

/// Writes PNGs of images with samples of 8 or 16 bits.
pub struct PngEncoder<W> {
    w: W,
    icc_profile: Vec<u8>,
    exif: Vec<u8>,
}

impl<W: Write> PngEncoder<W> {
    pub fn new(w: W) -> PngEncoder<W> {
        PngEncoder { w, icc_profile: Vec::new(), exif: Vec::new() }
    }
}

impl<W: Write> ImageEncoder for PngEncoder<W> {
    fn write_image(
        mut self,
        buf: &[u8],
        width: u32,
        height: u32,
        color_type: ExtendedColorType,
    ) -> ImageResult<()> {
        check_length(buf, width, height, color_type);
        let (color, depth) = match color_type {
            ExtendedColorType::L8 => (Color::Grayscale, 8),
            ExtendedColorType::La8 => (Color::GrayscaleAlpha, 8),
            ExtendedColorType::Rgb8 => (Color::Rgb, 8),
            ExtendedColorType::Rgba8 => (Color::Rgba, 8),
            ExtendedColorType::L16 => (Color::Grayscale, 16),
            ExtendedColorType::La16 => (Color::GrayscaleAlpha, 16),
            ExtendedColorType::Rgb16 => (Color::Rgb, 16),
            ExtendedColorType::Rgba16 => (Color::Rgba, 16),
            _ => return Err(ImageError::unsupported_color(ImageFormat::Png, color_type)),
        };
        if width == 0 || height == 0 {
            let side = if width == 0 { "width" } else { "height" };
            let message = format!("Zero {} not allowed", side);
            return Err(ImageError::IoError(io::Error::new(io::ErrorKind::Other, message)));
        }
        let mut samples = buf.to_vec();
        if depth == 16 {
            reorder(samples.as_mut_slice());
        }
        let (icc_profile, exif) = (self.icc_profile.as_slice(), self.exif.as_slice());
        let file = png::encode(width, height, color, depth, icc_profile, exif, samples.as_slice());
        self.w.write_all(file.as_slice())?;
        Ok(())
    }

    fn set_icc_profile(&mut self, icc_profile: Vec<u8>) -> Result<(), UnsupportedError> {
        self.icc_profile = icc_profile;
        Ok(())
    }

    fn set_exif_metadata(&mut self, exif: Vec<u8>) -> Result<(), UnsupportedError> {
        self.exif = exif;
        Ok(())
    }
}
