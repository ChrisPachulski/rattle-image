//! WebP for the image traits. Its encoder is without loss, `rattle_image::Encoder` is the other one.

use std::io::Write;

use crate::color::{ColorType, ExtendedColorType};
use crate::decoder::ImageDecoder;
use crate::encoder::{ImageEncoder, check_length};
use crate::error::{DecodingError, EncodingError, ImageError, ImageResult, UnsupportedError};
use crate::format::ImageFormat;
use crate::webp::{self, WebpError};

/// Reads WebP files, and of animations the first picture.
pub struct WebPDecoder {
    inner: webp::WebpDecoder,
}

fn decoding(e: WebpError) -> ImageError {
    match e {
        WebpError::EndOfFile => ImageError::IoError(WebpError::end_of_file()),
        _ => ImageError::Decoding(DecodingError::new(ImageFormat::WebP, e)),
    }
}

impl WebPDecoder {
    pub fn new(input: Vec<u8>) -> ImageResult<WebPDecoder> {
        Ok(WebPDecoder { inner: webp::WebpDecoder::new(input).map_err(decoding)? })
    }
}

impl ImageDecoder for WebPDecoder {
    fn dimensions(&self) -> (u32, u32) {
        self.inner.dimensions()
    }

    fn color_type(&self) -> ColorType {
        if self.inner.has_alpha() { ColorType::Rgba8 } else { ColorType::Rgb8 }
    }

    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        self.inner.chunk(b"ICCP").map_err(decoding)
    }

    fn exif_metadata(&mut self) -> ImageResult<Option<Vec<u8>>> {
        self.inner.chunk(b"EXIF").map_err(decoding)
    }

    fn read_image(self) -> ImageResult<Vec<u8>> {
        self.inner.read_image().map_err(decoding)
    }
}

/// Writes WebPs without loss, of images with samples of 8 bits.
pub struct WebPEncoder<W> {
    w: W,
    icc_profile: Vec<u8>,
    exif: Vec<u8>,
}

impl<W: Write> WebPEncoder<W> {
    pub fn new_lossless(w: W) -> WebPEncoder<W> {
        WebPEncoder { w, icc_profile: Vec::new(), exif: Vec::new() }
    }

    pub fn encode(
        mut self,
        buf: &[u8],
        width: u32,
        height: u32,
        color_type: ExtendedColorType,
    ) -> ImageResult<()> {
        check_length(buf, width, height, color_type);
        let pixel_len = match color_type {
            ExtendedColorType::L8 => 1,
            ExtendedColorType::La8 => 2,
            ExtendedColorType::Rgb8 => 3,
            ExtendedColorType::Rgba8 => 4,
            _ => return Err(ImageError::unsupported_color(ImageFormat::WebP, color_type)),
        };
        let (icc_profile, exif) = (self.icc_profile.as_slice(), self.exif.as_slice());
        let Some(file) = webp::encode(buf, width, height, pixel_len, icc_profile, exif) else {
            let e = EncodingError::new(ImageFormat::WebP, "Invalid dimensions");
            return Err(ImageError::Encoding(e));
        };
        self.w.write_all(file.as_slice())?;
        Ok(())
    }
}

impl<W: Write> ImageEncoder for WebPEncoder<W> {
    fn write_image(
        self,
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
