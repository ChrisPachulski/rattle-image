//! Images with no outside dependencies: the parts of image 0.25.10, fast_image_resize 6.1.0 and webp
//! 0.3.1 that a program which makes thumbnails calls, under the same names.
//!
//! Programs switch with `use rattle_image as image;`. The code is ported from those crates and the
//! decoders below them (see NOTICE), and `oracle/` checks that it makes the same pixels.
//!
//! Lossy WebP is written by libwebp, as it is there. The crate declares its functions and doesn't name
//! a library: whoever links the program supplies it, see `third_party/libwebp`. The same goes for the few
//! loops in `c`, which only newer processors can run and which are also written here.

#![deny(unsafe_code)]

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
#[doc(hidden)]
pub mod kernels;
mod libwebp;
mod lzw;
pub mod metadata;
mod png;
mod reader;
mod resize;
mod sample;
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
pub use crate::libwebp::{Encoder, WebPEncodingError, WebPMemory};
pub use crate::reader::{ImageReader, load_from_memory_with_format};
pub use crate::resize::{ResizeError, ResizeOptions, Resizer};
pub use crate::sample::Sample;

// Links libwebp into the unit tests that cargo builds.
#[cfg(all(test, feature = "cargo"))]
use rattle_image_link as _;
