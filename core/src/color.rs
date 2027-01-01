//! The kinds of pixel an image can have.

use crate::sample::Sample;

/// How the pixels of a [`crate::DynamicImage`] are laid out in memory.
#[derive(Copy, PartialEq, Eq, Debug, Clone, Hash)]
pub enum ColorType {
    L8,
    La8,
    Rgb8,
    Rgba8,
    L16,
    La16,
    Rgb16,
    Rgba16,
    Rgb32F,
    Rgba32F,
}

impl ColorType {
    pub fn bytes_per_pixel(self) -> u8 {
        match self {
            ColorType::L8 => 1,
            ColorType::L16 | ColorType::La8 => 2,
            ColorType::Rgb8 => 3,
            ColorType::Rgba8 | ColorType::La16 => 4,
            ColorType::Rgb16 => 6,
            ColorType::Rgba16 => 8,
            ColorType::Rgb32F => 12,
            ColorType::Rgba32F => 16,
        }
    }

    pub fn has_alpha(self) -> bool {
        matches!(
            self,
            ColorType::La8
                | ColorType::Rgba8
                | ColorType::La16
                | ColorType::Rgba16
                | ColorType::Rgba32F
        )
    }
}

/// The kinds of pixel that a file can have. Only those that messages or encoders name are here.
#[derive(Copy, PartialEq, Eq, Debug, Clone, Hash)]
pub enum ExtendedColorType {
    L8,
    La8,
    Rgb8,
    Rgba8,
    L16,
    La16,
    Rgb16,
    Rgba16,
    Rgb32F,
    Rgba32F,
    Cmyk8,
    Cmyk16,
    /// Something else with this many bits to a pixel.
    Unknown(u8),
}

impl From<ColorType> for ExtendedColorType {
    fn from(color: ColorType) -> ExtendedColorType {
        match color {
            ColorType::L8 => ExtendedColorType::L8,
            ColorType::La8 => ExtendedColorType::La8,
            ColorType::Rgb8 => ExtendedColorType::Rgb8,
            ColorType::Rgba8 => ExtendedColorType::Rgba8,
            ColorType::L16 => ExtendedColorType::L16,
            ColorType::La16 => ExtendedColorType::La16,
            ColorType::Rgb16 => ExtendedColorType::Rgb16,
            ColorType::Rgba16 => ExtendedColorType::Rgba16,
            ColorType::Rgb32F => ExtendedColorType::Rgb32F,
            ColorType::Rgba32F => ExtendedColorType::Rgba32F,
        }
    }
}

impl ExtendedColorType {
    fn bits_per_pixel(self) -> u16 {
        match self {
            ExtendedColorType::L8 => 8,
            ExtendedColorType::L16 | ExtendedColorType::La8 => 16,
            ExtendedColorType::Rgb8 => 24,
            ExtendedColorType::Rgba8 | ExtendedColorType::La16 | ExtendedColorType::Cmyk8 => 32,
            ExtendedColorType::Rgb16 => 48,
            ExtendedColorType::Rgba16 | ExtendedColorType::Cmyk16 => 64,
            ExtendedColorType::Rgb32F => 96,
            ExtendedColorType::Rgba32F => 128,
            ExtendedColorType::Unknown(bits) => u16::from(bits),
        }
    }

    /// How many bytes an image has whose rows start at whole bytes.
    pub(crate) fn buffer_size(self, width: u32, height: u32) -> u64 {
        let row = (u64::from(width) * u64::from(self.bits_per_pixel())).div_ceil(8);
        row.saturating_mul(u64::from(height))
    }
}

/// A pixel of some samples.
pub trait Pixel: Copy {
    type Subpixel: Sample;
    const CHANNEL_COUNT: usize;

    /// Makes a pixel of as many samples as it has.
    fn from_samples(samples: &[Self::Subpixel]) -> Self;
    fn samples(&self) -> &[Self::Subpixel];
}

#[derive(PartialEq, Eq, Clone, Debug, Copy, Hash)]
pub struct Luma<T>(pub [T; 1]);
#[derive(PartialEq, Eq, Clone, Debug, Copy, Hash)]
pub struct LumaA<T>(pub [T; 2]);
#[derive(PartialEq, Eq, Clone, Debug, Copy, Hash)]
pub struct Rgb<T>(pub [T; 3]);
#[derive(PartialEq, Eq, Clone, Debug, Copy, Hash)]
pub struct Rgba<T>(pub [T; 4]);

impl<T: Sample> Pixel for Luma<T> {
    type Subpixel = T;
    const CHANNEL_COUNT: usize = 1;

    fn from_samples(samples: &[T]) -> Luma<T> {
        Luma([samples[0]])
    }

    fn samples(&self) -> &[T] {
        &self.0
    }
}

impl<T: Sample> Pixel for LumaA<T> {
    type Subpixel = T;
    const CHANNEL_COUNT: usize = 2;

    fn from_samples(samples: &[T]) -> LumaA<T> {
        LumaA([samples[0], samples[1]])
    }

    fn samples(&self) -> &[T] {
        &self.0
    }
}

impl<T: Sample> Pixel for Rgb<T> {
    type Subpixel = T;
    const CHANNEL_COUNT: usize = 3;

    fn from_samples(samples: &[T]) -> Rgb<T> {
        Rgb([samples[0], samples[1], samples[2]])
    }

    fn samples(&self) -> &[T] {
        &self.0
    }
}

impl<T: Sample> Pixel for Rgba<T> {
    type Subpixel = T;
    const CHANNEL_COUNT: usize = 4;

    fn from_samples(samples: &[T]) -> Rgba<T> {
        Rgba([samples[0], samples[1], samples[2], samples[3]])
    }

    fn samples(&self) -> &[T] {
        &self.0
    }
}
