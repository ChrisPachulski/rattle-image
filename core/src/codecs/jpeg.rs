//! JPEG for the image traits.

use std::io::{self, Write};

use crate::color::{ColorType, ExtendedColorType};
use crate::decoder::{ImageDecoder, Limits};
use crate::encoder::{ImageEncoder, check_length};
use crate::error::{
    DecodingError, EncodingError, ImageError, ImageResult, UnsupportedError, UnsupportedErrorKind,
};
use crate::format::ImageFormat;
use crate::jpeg::{self, ColorSpace, JpegError};
use crate::metadata::Orientation;

pub struct JpegDecoder {
    input: Vec<u8>,
    is_luma: bool,
    width: usize,
    height: usize,
    limits: Limits,
}

fn decoding(e: JpegError) -> ImageError {
    if let JpegError::Unsupported(what) = e {
        let kind = UnsupportedErrorKind::GenericFeature(what.to_owned());
        return ImageError::Unsupported(UnsupportedError::new(Some(ImageFormat::Jpeg), kind));
    }
    ImageError::Decoding(DecodingError::new(ImageFormat::Jpeg, e))
}

impl JpegDecoder {
    pub fn new(input: Vec<u8>) -> ImageResult<JpegDecoder> {
        let mut decoder = jpeg::JpegDecoder::new(input.as_slice());
        decoder.decode_headers().map_err(decoding)?;
        let (width, height) = decoder.dimensions();
        let is_luma = decoder.input_colorspace() == ColorSpace::Luma;
        Ok(JpegDecoder { input, is_luma, width, height, limits: Limits::no_limits() })
    }

    fn headers(&self) -> ImageResult<jpeg::JpegDecoder<'_>> {
        let mut decoder = jpeg::JpegDecoder::new(self.input.as_slice());
        decoder.decode_headers().map_err(decoding)?;
        Ok(decoder)
    }
}

impl ImageDecoder for JpegDecoder {
    fn dimensions(&self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }

    /// Everything but grey becomes RGB.
    fn color_type(&self) -> ColorType {
        if self.is_luma { ColorType::L8 } else { ColorType::Rgb8 }
    }

    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(self.headers()?.icc_profile())
    }

    fn exif_metadata(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(self.headers()?.exif().cloned())
    }

    fn orientation(&mut self) -> ImageResult<Orientation> {
        let decoder = self.headers()?;
        let found = decoder.exif().and_then(|exif| Orientation::from_exif_chunk(exif.as_slice()));
        Ok(found.unwrap_or(Orientation::NoTransforms))
    }

    fn read_image(self) -> ImageResult<Vec<u8>> {
        let mut decoder = jpeg::JpegDecoder::new(self.input.as_slice());
        let max = |limit: Option<u32>| limit.map_or(usize::MAX, |limit| limit as usize);
        decoder.set_max_dimensions(
            max(self.limits.max_image_width),
            max(self.limits.max_image_height),
        );
        if self.is_luma {
            decoder.set_output_luma();
        }
        decoder.decode(self.total_bytes() as usize).map_err(decoding)
    }

    fn set_limits(&mut self, limits: Limits) -> ImageResult<()> {
        limits.check_dimensions(self.width as u32, self.height as u32)?;
        self.limits = limits;
        Ok(())
    }
}

/// Writes baseline JPEGs of images that are L8 or Rgb8.
pub struct JpegEncoder<W> {
    w: W,
    quality: u8,
    icc_profile: Vec<u8>,
    exif: Vec<u8>,
}

impl<W: Write> JpegEncoder<W> {
    pub fn new(w: W) -> JpegEncoder<W> {
        JpegEncoder::new_with_quality(w, 75)
    }

    /// The quality is from 1 to 100.
    pub fn new_with_quality(w: W, quality: u8) -> JpegEncoder<W> {
        JpegEncoder { w, quality, icc_profile: Vec::new(), exif: Vec::new() }
    }

    pub fn encode(
        &mut self,
        image: &[u8],
        width: u32,
        height: u32,
        color_type: ExtendedColorType,
    ) -> ImageResult<()> {
        check_length(image, width, height, color_type);
        let is_grey = match color_type {
            ExtendedColorType::L8 => true,
            ExtendedColorType::Rgb8 => false,
            _ => return Err(ImageError::unsupported_color(ImageFormat::Jpeg, color_type)),
        };
        let (Ok(w @ 1..), Ok(h @ 1..)) = (u16::try_from(width), u16::try_from(height)) else {
            let message = format!(
                "Invalid image size ({} x {}) to encode as JPEG: width and height must be >= 1 and <= 65535",
                width, height
            );
            return Err(ImageError::Encoding(EncodingError::new(ImageFormat::Jpeg, message)));
        };
        let encoder = jpeg::Encoder {
            width: w,
            height: h,
            is_grey,
            quality: self.quality,
            exif: self.exif.as_slice(),
            icc_profile: self.icc_profile.as_slice(),
        };
        let Some(file) = encoder.encode(image) else {
            let e = io::Error::new(io::ErrorKind::InvalidInput, "ICC profile too large");
            return Err(ImageError::IoError(e));
        };
        self.w.write_all(file.as_slice())?;
        Ok(())
    }
}

impl<W: Write> ImageEncoder for JpegEncoder<W> {
    fn write_image(
        mut self,
        buf: &[u8],
        width: u32,
        height: u32,
        color_type: ExtendedColorType,
    ) -> ImageResult<()> {
        self.encode(buf, width, height, color_type)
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
