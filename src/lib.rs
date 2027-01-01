//! Images with no outside dependencies: the parts of image 0.25.10, fast_image_resize 6.2.0 and webp
//! 0.3.1 that a program which makes thumbnails calls, under the same names.
//!
//! Programs switch with `use rattle_image as image;`. The code is ported from those crates and the
//! decoders below them (see NOTICE), and `oracle/` checks that it makes the same pixels.
//!
//! Reading and writing images is in `core/`, which has no C. Here are the two things that have some: resizing, whose
//! loops for newer processors are in `c/`, and lossy WebP, which libwebp writes, as it does in the webp crate. The
//! crate declares those functions and doesn't name a library: whoever links the program supplies it, see
//! `third_party/libwebp`.

#![deny(unsafe_code)]

#[doc(hidden)]
pub mod kernels;
mod libwebp;
mod resize;

pub use rattle_image_core::*;

pub use crate::libwebp::{Encoder, WebPEncodingError, WebPMemory};
pub use crate::resize::{ResizeError, ResizeOptions, Resizer};

// Links libwebp into the unit tests that cargo builds.
#[cfg(all(test, feature = "cargo"))]
use rattle_image_link as _;
