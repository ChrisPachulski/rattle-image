//! TIFF for the image traits. A port of the decoder in the image crate.

use crate::color::{ColorType, ExtendedColorType};
use crate::decoder::{ImageDecoder, Limits};
use crate::error::{DecodingError, ImageError, ImageResult};
use crate::format::ImageFormat;
use crate::metadata::Orientation;
use crate::tiff::{self, ColorType as TiffColor, Planes, unsupported};

pub struct TiffDecoder {
    inner: tiff::TiffDecoder,
    tiff_color: TiffColor,
    color: ColorType,
}

fn unknown_color<T>(bits: u8, samples: u16) -> ImageResult<T> {
    let color = ExtendedColorType::Unknown(bits.saturating_mul(samples.min(255) as u8));
    Err(ImageError::unsupported_color(ImageFormat::Tiff, color))
}

fn check_sample_format(format: u16, color: TiffColor) -> ImageResult<()> {
    let bits = match color {
        TiffColor::Gray(bits)
        | TiffColor::RGB(bits)
        | TiffColor::RGBA(bits)
        | TiffColor::CMYK(bits) => bits,
        TiffColor::YCbCr(bits) => {
            return unsupported(format!("Unhandled TIFF color type {:?} for {} bits", color, bits));
        }
        _ => return unsupported(format!("Unhandled TIFF color type {:?}", color)),
    };
    if format == 1 && bits <= 16 || format == 3 && bits == 32 {
        return Ok(());
    }
    unsupported(format!("Unhandled TIFF sample format {} for {} bits", format, bits))
}

impl TiffDecoder {
    pub fn new(data: Vec<u8>) -> ImageResult<TiffDecoder> {
        let inner = tiff::TiffDecoder::new(data)?;
        let tiff_color = inner.color_type()?;
        if let Some(format) = inner.sample_format() {
            check_sample_format(format, tiff_color)?;
        }
        let color = match tiff_color {
            TiffColor::Gray(1 | 8) => ColorType::L8,
            TiffColor::Gray(16) => ColorType::L16,
            TiffColor::RGB(8) | TiffColor::CMYK(8) => ColorType::Rgb8,
            TiffColor::RGB(16) | TiffColor::CMYK(16) => ColorType::Rgb16,
            TiffColor::RGB(32) => ColorType::Rgb32F,
            TiffColor::RGBA(8) => ColorType::Rgba8,
            TiffColor::RGBA(16) => ColorType::Rgba16,
            TiffColor::RGBA(32) => ColorType::Rgba32F,
            TiffColor::Gray(bits) => return unknown_color(bits, 1),
            TiffColor::RGB(bits) | TiffColor::YCbCr(bits) => return unknown_color(bits, 3),
            TiffColor::RGBA(bits) | TiffColor::CMYK(bits) => return unknown_color(bits, 4),
            TiffColor::Multiband { bit_depth, num_samples } => {
                return unknown_color(bit_depth, num_samples);
            }
            TiffColor::CMYKA(_) | TiffColor::Lab(_) => return unknown_color(0, 1),
        };
        Ok(TiffDecoder { inner, tiff_color, color })
    }
}

impl ImageDecoder for TiffDecoder {
    fn dimensions(&self) -> (u32, u32) {
        self.inner.dimensions()
    }

    fn color_type(&self) -> ColorType {
        self.color
    }

    /// There is none if it is damaged, or has more than an item for every 32 bytes that may be
    /// allocated.
    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(self.inner.icc_profile())
    }

    fn orientation(&mut self) -> ImageResult<Orientation> {
        let value = self.inner.orientation()?;
        let orientation = value.and_then(|value| Orientation::from_exif(value.min(255) as u8));
        Ok(orientation.unwrap_or(Orientation::NoTransforms))
    }

    fn read_image(self) -> ImageResult<Vec<u8>> {
        let planes = self.inner.read_image(self.tiff_color)?;
        let len = self.total_bytes() as usize;
        let is_cmyk = matches!(self.tiff_color, TiffColor::CMYK(_));
        if planes.count > 1 {
            if is_cmyk {
                return unsupported(
                    "Planar TIFF with CMYK color type is not supported".to_string(),
                );
            }
            return interleave(&planes, self.color, len);
        }
        if !is_cmyk && self.tiff_color != TiffColor::Gray(1) {
            assert_eq!(planes.bytes.len(), len);
            return Ok(planes.bytes);
        }
        let bytes = planes.bytes.as_slice();
        let mut buf = vec![0u8; len];
        match self.tiff_color {
            TiffColor::CMYK(8) => {
                for (rgb, cmyk) in buf.chunks_exact_mut(3).zip(bytes.chunks_exact(4)) {
                    let black = 1. - f32::from(cmyk[3]) / 255.;
                    for (out, ink) in rgb.iter_mut().zip(cmyk) {
                        *out = ((255. - f32::from(*ink)) * black) as u8;
                    }
                }
            }
            TiffColor::CMYK(_) => {
                for (rgb, cmyk) in buf.chunks_exact_mut(6).zip(bytes.chunks_exact(8)) {
                    let ink =
                        |i: usize| f32::from(u16::from_ne_bytes([cmyk[i * 2], cmyk[i * 2 + 1]]));
                    let black = 1. - ink(3) / 65535.;
                    for (i, out) in rgb.chunks_exact_mut(2).enumerate() {
                        let value = ((65535. - ink(i)) * black) as u16;
                        out.copy_from_slice(&value.to_ne_bytes());
                    }
                }
            }
            _ => {
                let width = self.inner.dimensions().0 as usize;
                let rows = buf.chunks_exact_mut(width).zip(bytes.chunks_exact(width.div_ceil(8)));
                for (out, row) in rows {
                    for (x, out) in out.iter_mut().enumerate() {
                        *out = (row[x / 8] >> (7 - x % 8) & 1) * 255;
                    }
                }
            }
        }
        Ok(buf)
    }

    fn set_limits(&mut self, limits: Limits) -> ImageResult<()> {
        let (width, height) = self.dimensions();
        limits.check_dimensions(width, height)?;
        // CMYK has more samples than what it is turned into.
        let bytes_per_pixel = match self.tiff_color {
            TiffColor::CMYK(bits) => u64::from(bits) / 2,
            _ => u64::from(self.color.bytes_per_pixel()),
        };
        let pixels = u64::from(width) * u64::from(height);
        let max_alloc = limits.max_alloc.unwrap_or(u64::MAX);
        let decoded = pixels.saturating_mul(bytes_per_pixel).min(max_alloc);
        self.inner.set_limits(tiff::Limits {
            decoded: decoded as usize,
            compressed: (max_alloc - decoded) as usize,
        });
        Ok(())
    }
}

/// Puts the samples of each pixel next to each other.
fn interleave(planes: &Planes, color: ColorType, len: usize) -> ImageResult<Vec<u8>> {
    let pixel_size = usize::from(color.bytes_per_pixel());
    let size = pixel_size / planes.count;
    if planes.bytes.len() < planes.stride * planes.count {
        let message = "Not enough planes read from TIFF image".to_string();
        return Err(ImageError::Decoding(DecodingError::new(ImageFormat::Tiff, message)));
    }
    let mut buf = vec![0u8; len];
    for (plane, samples) in planes.bytes.chunks_exact(planes.stride).enumerate() {
        let place = plane * size..(plane + 1) * size;
        for (pixel, sample) in buf.chunks_exact_mut(pixel_size).zip(samples.chunks_exact(size)) {
            pixel[place.clone()].copy_from_slice(sample);
        }
    }
    Ok(buf)
}
