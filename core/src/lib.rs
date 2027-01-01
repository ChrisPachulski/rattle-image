//! Reading and writing images, and what every image is: all of rattle_image that needs no C.
//!
//! The crate is built with its proof of memory safety. What else is proved is said in the README.

#![forbid(unsafe_code)]
#![cfg_attr(feature = "rattle", targets("x86_64-linux"))]

mod buffer;
pub mod codecs;
mod color;
mod decoder;
mod dynimage;
mod encoder;
pub mod error;
mod format;
mod gif;
mod jpeg;
mod lzw;
pub mod metadata;
mod png;
mod reader;
mod sample;
#[cfg(feature = "rattle")]
mod size;
#[cfg(not(feature = "rattle"))]
#[path = "twin/size.rs"]
mod size;
mod thumbnail;
mod tiff;
mod webp;
mod zlib;

pub use crate::buffer::{
    Gray16Image, GrayAlpha16Image, GrayAlphaImage, GrayImage, ImageBuffer, Rgb16Image, Rgb32FImage,
    RgbImage, Rgba16Image, Rgba32FImage, RgbaImage,
};
pub use crate::color::{ColorType, ExtendedColorType, Luma, LumaA, Pixel, Rgb, Rgba};
pub use crate::decoder::{ImageDecoder, Limits};
pub use crate::dynimage::DynamicImage;
pub use crate::encoder::ImageEncoder;
pub use crate::error::{ImageError, ImageResult};
pub use crate::format::ImageFormat;
pub use crate::reader::{ImageReader, load_from_memory_with_format};
pub use crate::sample::Sample;
