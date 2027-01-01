//! GIF for the image traits. Of animations it reads the first picture.

use crate::color::ColorType;
use crate::decoder::{ImageDecoder, Limits};
use crate::error::{DecodingError, ImageError, ImageResult, ParameterError, ParameterErrorKind};
use crate::format::ImageFormat;
use crate::gif::{self, GifError};

pub struct GifDecoder {
    inner: gif::GifDecoder,
    limits: Limits,
}

fn decoding(e: GifError) -> ImageError {
    ImageError::Decoding(DecodingError::new(ImageFormat::Gif, e))
}

impl GifDecoder {
    pub fn new(input: Vec<u8>) -> ImageResult<GifDecoder> {
        let inner = gif::GifDecoder::new(input).map_err(decoding)?;
        Ok(GifDecoder { inner, limits: Limits::no_limits() })
    }
}

impl ImageDecoder for GifDecoder {
    fn dimensions(&self) -> (u32, u32) {
        (self.inner.width, self.inner.height)
    }

    fn color_type(&self) -> ColorType {
        ColorType::Rgba8
    }

    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(self.inner.icc_profile.clone())
    }

    fn read_image(mut self) -> ImageResult<Vec<u8>> {
        let mut buf = vec![0u8; self.total_bytes() as usize];
        let Some(frame) = self.inner.read_frame().map_err(decoding)? else {
            let kind = ParameterErrorKind::NoMoreData;
            return Err(ImageError::Parameter(ParameterError::from_kind(kind)));
        };
        let (width, height) = self.dimensions();
        let row_len = width as usize * 4;
        if frame.left == 0 && frame.width == width && frame.top + frame.height <= height {
            // The rows of the picture are those of the screen.
            let start = frame.top as usize * row_len;
            let rows = &mut buf[start..start + frame.height as usize * row_len];
            self.inner.read_image(&frame, rows).map_err(decoding)?;
            return Ok(buf);
        }

        let frame_row_len = frame.width as usize * 4;
        let len = frame_row_len * frame.height as usize;
        self.limits.reserve(len as u64)?;
        let mut pixels = vec![0u8; len];
        self.inner.read_image(&frame, pixels.as_mut_slice()).map_err(decoding)?;
        let left = frame.left as usize * 4;
        if left >= row_len || len == 0 {
            return Ok(buf);
        }
        let shown = frame_row_len.min(row_len - left);
        let rows = buf.chunks_exact_mut(row_len).skip(frame.top as usize);
        for (row, pixels) in rows.zip(pixels.chunks_exact(frame_row_len)) {
            row[left..left + shown].copy_from_slice(&pixels[..shown]);
        }
        Ok(buf)
    }

    fn set_limits(&mut self, limits: Limits) -> ImageResult<()> {
        let (width, height) = self.dimensions();
        limits.check_dimensions(width, height)?;
        self.limits = limits;
        Ok(())
    }
}
