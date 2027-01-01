//! An image whose pixels are all of one type.

use std::fmt;
use std::ops::Deref;

use crate::color::{Luma, LumaA, Pixel, Rgb, Rgba};

pub type GrayImage = ImageBuffer<Luma<u8>>;
pub type GrayAlphaImage = ImageBuffer<LumaA<u8>>;
pub type RgbImage = ImageBuffer<Rgb<u8>>;
pub type RgbaImage = ImageBuffer<Rgba<u8>>;
pub type Gray16Image = ImageBuffer<Luma<u16>>;
pub type GrayAlpha16Image = ImageBuffer<LumaA<u16>>;
pub type Rgb16Image = ImageBuffer<Rgb<u16>>;
pub type Rgba16Image = ImageBuffer<Rgba<u16>>;
pub type Rgb32FImage = ImageBuffer<Rgb<f32>>;
pub type Rgba32FImage = ImageBuffer<Rgba<f32>>;

pub struct ImageBuffer<P: Pixel> {
    width: u32,
    height: u32,
    /// The samples of the pixels, row by row.
    data: Vec<P::Subpixel>,
}

impl<P: Pixel> ImageBuffer<P> {
    /// A black image, which is transparent if it can be.
    pub fn new(width: u32, height: u32) -> ImageBuffer<P> {
        let len = width as usize * height as usize * P::CHANNEL_COUNT;
        ImageBuffer { width, height, data: vec![P::Subpixel::default(); len] }
    }

    /// Fails if there are too few samples.
    pub fn from_raw(width: u32, height: u32, data: Vec<P::Subpixel>) -> Option<ImageBuffer<P>> {
        let len = (width as usize).checked_mul(height as usize)?.checked_mul(P::CHANNEL_COUNT)?;
        if len <= data.len() { Some(ImageBuffer { width, height, data }) } else { None }
    }

    pub fn from_pixel(width: u32, height: u32, pixel: P) -> ImageBuffer<P> {
        ImageBuffer::from_fn(width, height, |_, _| pixel)
    }

    pub fn from_fn<F: FnMut(u32, u32) -> P>(width: u32, height: u32, mut f: F) -> ImageBuffer<P> {
        let len = width as usize * height as usize * P::CHANNEL_COUNT;
        let mut data = Vec::with_capacity(len);
        for y in 0..height {
            for x in 0..width {
                data.extend_from_slice(f(x, y).samples());
            }
        }
        ImageBuffer { width, height, data }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn as_raw(&self) -> &Vec<P::Subpixel> {
        &self.data
    }

    pub fn into_raw(self) -> Vec<P::Subpixel> {
        self.data
    }

    /// The samples of the pixels, without any that were given too many.
    #[doc(hidden)]
    pub fn samples(&self) -> &[P::Subpixel] {
        &self.data[..self.width as usize * self.height as usize * P::CHANNEL_COUNT]
    }

    #[doc(hidden)]
    pub fn samples_mut(&mut self) -> &mut [P::Subpixel] {
        let len = self.width as usize * self.height as usize * P::CHANNEL_COUNT;
        &mut self.data[..len]
    }

    fn position(&self, x: u32, y: u32) -> usize {
        assert!(x < self.width && y < self.height, "Image index out of bounds");
        (y as usize * self.width as usize + x as usize) * P::CHANNEL_COUNT
    }

    /// The samples of one pixel.
    pub(crate) fn at(&self, x: u32, y: u32) -> &[P::Subpixel] {
        let start = self.position(x, y);
        &self.data[start..start + P::CHANNEL_COUNT]
    }

    pub fn get_pixel(&self, x: u32, y: u32) -> P {
        P::from_samples(self.at(x, y))
    }

    /// The image with each pixel moved to where `place` says.
    fn moved<F: Fn(u32, u32) -> (u32, u32)>(
        &self,
        width: u32,
        height: u32,
        place: F,
    ) -> ImageBuffer<P> {
        let mut out: ImageBuffer<P> = ImageBuffer::new(width, height);
        for y in 0..self.height {
            for x in 0..self.width {
                let (to_x, to_y) = place(x, y);
                let start = out.position(to_x, to_y);
                out.data[start..start + P::CHANNEL_COUNT].copy_from_slice(self.at(x, y));
            }
        }
        out
    }

    pub(crate) fn rotate90(&self) -> ImageBuffer<P> {
        self.moved(self.height, self.width, |x, y| (self.height - y - 1, x))
    }

    pub(crate) fn rotate180(&self) -> ImageBuffer<P> {
        self.moved(self.width, self.height, |x, y| (self.width - x - 1, self.height - y - 1))
    }

    pub(crate) fn rotate270(&self) -> ImageBuffer<P> {
        self.moved(self.height, self.width, |x, y| (y, self.width - x - 1))
    }

    pub(crate) fn flip_horizontal(&self) -> ImageBuffer<P> {
        self.moved(self.width, self.height, |x, y| (self.width - x - 1, y))
    }

    pub(crate) fn flip_vertical(&self) -> ImageBuffer<P> {
        self.moved(self.width, self.height, |x, y| (x, self.height - y - 1))
    }
}

impl<P: Pixel> Clone for ImageBuffer<P> {
    fn clone(&self) -> ImageBuffer<P> {
        ImageBuffer { width: self.width, height: self.height, data: self.data.clone() }
    }
}

impl<P: Pixel> PartialEq for ImageBuffer<P> {
    fn eq(&self, other: &ImageBuffer<P>) -> bool {
        self.width == other.width && self.height == other.height && self.data == other.data
    }
}

impl<P: Pixel> fmt::Debug for ImageBuffer<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageBuffer")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("data", &self.data)
            .finish()
    }
}

impl<P: Pixel> Deref for ImageBuffer<P> {
    type Target = [P::Subpixel];

    fn deref(&self) -> &[P::Subpixel] {
        self.data.as_slice()
    }
}
