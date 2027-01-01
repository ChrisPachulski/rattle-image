//! The crates that rattle_image replaces, under its name, so that the same workloads run on both.

pub use fast_image_resize::Resizer;
pub use image::*;
pub use webp::Encoder;

/// The workloads only have buffers in a `Vec`.
pub type ImageBuffer<P> = image::ImageBuffer<P, Vec<<P as Pixel>::Subpixel>>;
