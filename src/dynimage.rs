//! An image whose pixels can be of any type.

use std::io::{Seek, Write};

use crate::buffer::{
    Gray16Image, GrayAlpha16Image, GrayAlphaImage, GrayImage, ImageBuffer, Rgb16Image, Rgb32FImage,
    RgbImage, Rgba16Image, Rgba32FImage, RgbaImage,
};
use crate::color::{ColorType, Pixel};
use crate::decoder::ImageDecoder;
use crate::error::{ImageError, ImageResult, LimitError, LimitErrorKind};
use crate::format::ImageFormat;
use crate::metadata::Orientation;
use crate::sample::Sample;
use crate::thumbnail;

#[derive(Debug, Clone, PartialEq)]
pub enum DynamicImage {
    ImageLuma8(GrayImage),
    ImageLumaA8(GrayAlphaImage),
    ImageRgb8(RgbImage),
    ImageRgba8(RgbaImage),
    ImageLuma16(Gray16Image),
    ImageLumaA16(GrayAlpha16Image),
    ImageRgb16(Rgb16Image),
    ImageRgba16(Rgba16Image),
    ImageRgb32F(Rgb32FImage),
    ImageRgba32F(Rgba32FImage),
}

/// Does the same with the buffer of any image.
macro_rules! with_buffer {
    ($image:expr, $buffer:ident => $action:expr) => {
        match $image {
            DynamicImage::ImageLuma8($buffer) => $action,
            DynamicImage::ImageLumaA8($buffer) => $action,
            DynamicImage::ImageRgb8($buffer) => $action,
            DynamicImage::ImageRgba8($buffer) => $action,
            DynamicImage::ImageLuma16($buffer) => $action,
            DynamicImage::ImageLumaA16($buffer) => $action,
            DynamicImage::ImageRgb16($buffer) => $action,
            DynamicImage::ImageRgba16($buffer) => $action,
            DynamicImage::ImageRgb32F($buffer) => $action,
            DynamicImage::ImageRgba32F($buffer) => $action,
        }
    };
}

/// Makes an image of the same type from the buffer of any image.
macro_rules! map_buffer {
    ($image:expr, $buffer:ident => $action:expr) => {
        match $image {
            DynamicImage::ImageLuma8($buffer) => DynamicImage::ImageLuma8($action),
            DynamicImage::ImageLumaA8($buffer) => DynamicImage::ImageLumaA8($action),
            DynamicImage::ImageRgb8($buffer) => DynamicImage::ImageRgb8($action),
            DynamicImage::ImageRgba8($buffer) => DynamicImage::ImageRgba8($action),
            DynamicImage::ImageLuma16($buffer) => DynamicImage::ImageLuma16($action),
            DynamicImage::ImageLumaA16($buffer) => DynamicImage::ImageLumaA16($action),
            DynamicImage::ImageRgb16($buffer) => DynamicImage::ImageRgb16($action),
            DynamicImage::ImageRgba16($buffer) => DynamicImage::ImageRgba16($action),
            DynamicImage::ImageRgb32F($buffer) => DynamicImage::ImageRgb32F($action),
            DynamicImage::ImageRgba32F($buffer) => DynamicImage::ImageRgba32F($action),
        }
    };
}

impl DynamicImage {
    pub fn new(w: u32, h: u32, color: ColorType) -> DynamicImage {
        match color {
            ColorType::L8 => DynamicImage::ImageLuma8(ImageBuffer::new(w, h)),
            ColorType::La8 => DynamicImage::ImageLumaA8(ImageBuffer::new(w, h)),
            ColorType::Rgb8 => DynamicImage::ImageRgb8(ImageBuffer::new(w, h)),
            ColorType::Rgba8 => DynamicImage::ImageRgba8(ImageBuffer::new(w, h)),
            ColorType::L16 => DynamicImage::ImageLuma16(ImageBuffer::new(w, h)),
            ColorType::La16 => DynamicImage::ImageLumaA16(ImageBuffer::new(w, h)),
            ColorType::Rgb16 => DynamicImage::ImageRgb16(ImageBuffer::new(w, h)),
            ColorType::Rgba16 => DynamicImage::ImageRgba16(ImageBuffer::new(w, h)),
            ColorType::Rgb32F => DynamicImage::ImageRgb32F(ImageBuffer::new(w, h)),
            ColorType::Rgba32F => DynamicImage::ImageRgba32F(ImageBuffer::new(w, h)),
        }
    }

    /// Decodes a whole image.
    pub fn from_decoder<D: ImageDecoder>(decoder: D) -> ImageResult<DynamicImage> {
        let (w, h) = decoder.dimensions();
        let color = decoder.color_type();
        if decoder.total_bytes() > isize::MAX as u64 {
            return Err(ImageError::Limits(LimitError::from_kind(
                LimitErrorKind::InsufficientMemory,
            )));
        }
        let bytes = decoder.read_image()?;
        Ok(match color {
            ColorType::L8 => DynamicImage::ImageLuma8(buffer(w, h, bytes)),
            ColorType::La8 => DynamicImage::ImageLumaA8(buffer(w, h, bytes)),
            ColorType::Rgb8 => DynamicImage::ImageRgb8(buffer(w, h, bytes)),
            ColorType::Rgba8 => DynamicImage::ImageRgba8(buffer(w, h, bytes)),
            ColorType::L16 => DynamicImage::ImageLuma16(buffer(w, h, bytes)),
            ColorType::La16 => DynamicImage::ImageLumaA16(buffer(w, h, bytes)),
            ColorType::Rgb16 => DynamicImage::ImageRgb16(buffer(w, h, bytes)),
            ColorType::Rgba16 => DynamicImage::ImageRgba16(buffer(w, h, bytes)),
            ColorType::Rgb32F => DynamicImage::ImageRgb32F(buffer(w, h, bytes)),
            ColorType::Rgba32F => DynamicImage::ImageRgba32F(buffer(w, h, bytes)),
        })
    }

    pub fn width(&self) -> u32 {
        with_buffer!(self, b => b.width())
    }

    pub fn height(&self) -> u32 {
        with_buffer!(self, b => b.height())
    }

    pub fn color(&self) -> ColorType {
        match self {
            DynamicImage::ImageLuma8(_) => ColorType::L8,
            DynamicImage::ImageLumaA8(_) => ColorType::La8,
            DynamicImage::ImageRgb8(_) => ColorType::Rgb8,
            DynamicImage::ImageRgba8(_) => ColorType::Rgba8,
            DynamicImage::ImageLuma16(_) => ColorType::L16,
            DynamicImage::ImageLumaA16(_) => ColorType::La16,
            DynamicImage::ImageRgb16(_) => ColorType::Rgb16,
            DynamicImage::ImageRgba16(_) => ColorType::Rgba16,
            DynamicImage::ImageRgb32F(_) => ColorType::Rgb32F,
            DynamicImage::ImageRgba32F(_) => ColorType::Rgba32F,
        }
    }

    /// The samples as bytes, in the machine's order.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        with_buffer!(self, b => {
            for sample in b.samples() {
                sample.write_bytes(&mut out);
            }
        });
        out
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.to_bytes()
    }

    pub fn to_rgb8(&self) -> RgbImage {
        match self {
            DynamicImage::ImageRgb8(b) => b.clone(),
            _ => self.to_color8(false),
        }
    }

    pub fn to_rgba8(&self) -> RgbaImage {
        match self {
            DynamicImage::ImageRgba8(b) => b.clone(),
            _ => self.to_color8(true),
        }
    }

    pub fn into_rgb8(self) -> RgbImage {
        match self {
            DynamicImage::ImageRgb8(b) => b,
            _ => self.to_color8(false),
        }
    }

    pub fn into_rgba8(self) -> RgbaImage {
        match self {
            DynamicImage::ImageRgba8(b) => b,
            _ => self.to_color8(true),
        }
    }

    fn to_color8<P: Pixel<Subpixel = u8>>(&self, alpha: bool) -> ImageBuffer<P> {
        let data = with_buffer!(self, b => samples8(b, false, alpha));
        buffer(self.width(), self.height(), data)
    }

    /// Like `to_rgb8`, but grey stays grey.
    pub(crate) fn without_alpha8(&self) -> DynamicImage {
        self.to_samples8(false)
    }

    /// The image with samples of 8 bits.
    pub(crate) fn with_alpha8(&self) -> DynamicImage {
        self.to_samples8(self.color().has_alpha())
    }

    fn to_samples8(&self, alpha: bool) -> DynamicImage {
        let (w, h) = (self.width(), self.height());
        let grey = matches!(
            self.color(),
            ColorType::L8 | ColorType::La8 | ColorType::L16 | ColorType::La16
        );
        let data = with_buffer!(self, b => samples8(b, grey, alpha));
        match (grey, alpha) {
            (true, false) => DynamicImage::ImageLuma8(buffer(w, h, data)),
            (true, true) => DynamicImage::ImageLumaA8(buffer(w, h, data)),
            (false, false) => DynamicImage::ImageRgb8(buffer(w, h, data)),
            (false, true) => DynamicImage::ImageRgba8(buffer(w, h, data)),
        }
    }

    /// The image made to fit in a size with its shape kept, from averages of its pixels.
    pub fn thumbnail(&self, nwidth: u32, nheight: u32) -> DynamicImage {
        let (w, h) = thumbnail::fit(self.width(), self.height(), nwidth, nheight);
        map_buffer!(self, b => thumbnail::thumbnail(b, w, h))
    }

    /// Turns the image the way that its metadata says it should be seen.
    pub fn apply_orientation(&mut self, orientation: Orientation) {
        let image = &*self;
        let turned = match orientation {
            Orientation::NoTransforms => return,
            Orientation::Rotate90 => map_buffer!(image, b => b.rotate90()),
            Orientation::Rotate180 => map_buffer!(image, b => b.rotate180()),
            Orientation::Rotate270 => map_buffer!(image, b => b.rotate270()),
            Orientation::FlipHorizontal => map_buffer!(image, b => b.flip_horizontal()),
            Orientation::FlipVertical => map_buffer!(image, b => b.flip_vertical()),
            Orientation::Rotate90FlipH => {
                map_buffer!(image, b => b.rotate90().flip_horizontal())
            }
            Orientation::Rotate270FlipH => {
                map_buffer!(image, b => b.rotate270().flip_horizontal())
            }
        };
        *self = turned;
    }

    /// Encodes the image. There are encoders for JPEG, PNG and WebP, the last without loss.
    pub fn write_to<W: Write + Seek>(&self, w: W, format: ImageFormat) -> ImageResult<()> {
        crate::codecs::write(self, w, format)
    }
}

fn buffer<P: Pixel>(width: u32, height: u32, bytes: Vec<u8>) -> ImageBuffer<P> {
    match ImageBuffer::from_raw(width, height, P::Subpixel::from_bytes(bytes)) {
        Some(image) => image,
        // The decoder said how many bytes there are.
        None => ImageBuffer::new(width, height),
    }
}

/// The pixels with samples of 8 bits, as grey or RGB, and with alpha or without. Coloured pixels cannot
/// be made grey here. Pixels without transparency are opaque.
fn samples8<P: Pixel>(image: &ImageBuffer<P>, grey: bool, alpha: bool) -> Vec<u8> {
    let samples = image.samples();
    let mut out = Vec::with_capacity(samples.len() / P::CHANNEL_COUNT * 4);
    for pixel in samples.chunks_exact(P::CHANNEL_COUNT) {
        let opacity = match P::CHANNEL_COUNT {
            1 | 2 if grey => {
                out.push(pixel[0].to_u8());
                pixel.get(1).map(|a| a.to_u8())
            }
            1 | 2 => {
                let level = pixel[0].grey_to_u8();
                out.extend_from_slice(&[level, level, level]);
                pixel.get(1).map(|a| a.grey_to_u8())
            }
            _ => {
                out.extend_from_slice(&[pixel[0].to_u8(), pixel[1].to_u8(), pixel[2].to_u8()]);
                pixel.get(3).map(|a| a.to_u8())
            }
        };
        if alpha {
            out.push(opacity.unwrap_or(255));
        }
    }
    out
}
