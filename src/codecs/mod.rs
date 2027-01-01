//! The formats that can be read or written.

pub mod bmp;
pub mod gif;
pub mod jpeg;
pub mod png;
pub mod tiff;
pub mod webp;

use std::io::{Seek, Write};

use crate::color::ColorType;
use crate::decoder::{ImageDecoder, Limits};
use crate::dynimage::DynamicImage;
use crate::encoder::ImageEncoder;
use crate::error::{ImageError, ImageResult, UnsupportedError, UnsupportedErrorKind};
use crate::format::ImageFormat;
use crate::metadata::Orientation;

/// A decoder of any format.
pub enum Decoder {
    Bmp(bmp::BmpDecoder),
    Gif(gif::GifDecoder),
    Jpeg(jpeg::JpegDecoder),
    Png(png::PngDecoder),
    Tiff(tiff::TiffDecoder),
    WebP(webp::WebPDecoder),
}

macro_rules! with_decoder {
    ($decoder:expr, $inner:ident => $action:expr) => {
        match $decoder {
            Decoder::Bmp($inner) => $action,
            Decoder::Gif($inner) => $action,
            Decoder::Jpeg($inner) => $action,
            Decoder::Png($inner) => $action,
            Decoder::Tiff($inner) => $action,
            Decoder::WebP($inner) => $action,
        }
    };
}

fn unsupported(format: ImageFormat) -> ImageError {
    ImageError::Unsupported(UnsupportedError::new(Some(format), UnsupportedErrorKind::Format))
}

impl Decoder {
    pub(crate) fn is_known(format: ImageFormat) -> bool {
        matches!(
            format,
            ImageFormat::Bmp
                | ImageFormat::Gif
                | ImageFormat::Jpeg
                | ImageFormat::Png
                | ImageFormat::Tiff
                | ImageFormat::WebP
        )
    }

    pub(crate) fn new(format: ImageFormat, data: Vec<u8>, limits: Limits) -> ImageResult<Decoder> {
        match format {
            ImageFormat::Bmp => Ok(Decoder::Bmp(bmp::BmpDecoder::new(data)?)),
            ImageFormat::Gif => Ok(Decoder::Gif(gif::GifDecoder::new(data)?)),
            ImageFormat::Jpeg => Ok(Decoder::Jpeg(jpeg::JpegDecoder::new(data)?)),
            ImageFormat::Png => Ok(Decoder::Png(png::PngDecoder::with_limits(data, limits)?)),
            ImageFormat::Tiff => Ok(Decoder::Tiff(tiff::TiffDecoder::new(data)?)),
            ImageFormat::WebP => Ok(Decoder::WebP(webp::WebPDecoder::new(data)?)),
            _ => Err(unsupported(format)),
        }
    }
}

impl ImageDecoder for Decoder {
    fn dimensions(&self) -> (u32, u32) {
        with_decoder!(self, d => d.dimensions())
    }

    fn color_type(&self) -> ColorType {
        with_decoder!(self, d => d.color_type())
    }

    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        with_decoder!(self, d => d.icc_profile())
    }

    fn exif_metadata(&mut self) -> ImageResult<Option<Vec<u8>>> {
        with_decoder!(self, d => d.exif_metadata())
    }

    fn orientation(&mut self) -> ImageResult<Orientation> {
        with_decoder!(self, d => d.orientation())
    }

    fn read_image(self) -> ImageResult<Vec<u8>> {
        with_decoder!(self, d => d.read_image())
    }

    fn set_limits(&mut self, limits: Limits) -> ImageResult<()> {
        with_decoder!(self, d => d.set_limits(limits))
    }
}

/// Encodes an image after making its pixels ones that the format can have.
pub(crate) fn write<W: Write + Seek>(
    image: &DynamicImage,
    w: W,
    format: ImageFormat,
) -> ImageResult<()> {
    match format {
        ImageFormat::Jpeg => match image.color() {
            ColorType::L8 | ColorType::Rgb8 => encode(jpeg::JpegEncoder::new(w), image),
            _ => encode(jpeg::JpegEncoder::new(w), &image.without_alpha8()),
        },
        ImageFormat::Png => encode(png::PngEncoder::new(w), image),
        ImageFormat::WebP => match image.color() {
            ColorType::L8 | ColorType::La8 | ColorType::Rgb8 | ColorType::Rgba8 => {
                encode(webp::WebPEncoder::new_lossless(w), image)
            }
            _ => encode(webp::WebPEncoder::new_lossless(w), &image.with_alpha8()),
        },
        _ => Err(unsupported(format)),
    }
}

fn encode<E: ImageEncoder>(encoder: E, image: &DynamicImage) -> ImageResult<()> {
    let color = image.color().into();
    encoder.write_image(image.to_bytes().as_slice(), image.width(), image.height(), color)
}
