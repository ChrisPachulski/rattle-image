//! What all decoders have in common.

use crate::color::ColorType;
use crate::error::{ImageError, ImageResult, LimitError, LimitErrorKind};
use crate::metadata::Orientation;
use crate::size::{self, Bounds, Refusal};

pub trait ImageDecoder {
    /// Width and height.
    fn dimensions(&self) -> (u32, u32);

    fn color_type(&self) -> ColorType;

    fn icc_profile(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(None)
    }

    fn exif_metadata(&mut self) -> ImageResult<Option<Vec<u8>>> {
        Ok(None)
    }

    /// How the image has to be turned, which not all formats can say.
    fn orientation(&mut self) -> ImageResult<Orientation> {
        let exif = self.exif_metadata()?;
        Ok(exif
            .and_then(|chunk| Orientation::from_exif_chunk(chunk.as_slice()))
            .unwrap_or(Orientation::NoTransforms))
    }

    /// How many bytes the decoded image has.
    fn total_bytes(&self) -> u64 {
        let (width, height) = self.dimensions();
        let pixels = u64::from(width) * u64::from(height);
        pixels.saturating_mul(u64::from(self.color_type().bytes_per_pixel()))
    }

    /// Decodes the image into `total_bytes`, samples being in the machine's byte order.
    ///
    /// The decoder makes the buffer, so that one that has the pixels from top to bottom can add them to it.
    /// Then no page of it is cleared first, or touched before there is something to write there.
    fn read_image(self) -> ImageResult<Vec<u8>>
    where
        Self: Sized;

    fn set_limits(&mut self, limits: Limits) -> ImageResult<()> {
        let (width, height) = self.dimensions();
        limits.check_dimensions(width, height)
    }
}

fn refusal(why: Refusal) -> ImageError {
    let kind = match why {
        Refusal::Memory => LimitErrorKind::InsufficientMemory,
        Refusal::Sides => LimitErrorKind::DimensionError,
    };
    ImageError::Limits(LimitError::from_kind(kind))
}

/// What a file can make a decoder do.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Limits {
    pub max_image_width: Option<u32>,
    pub max_image_height: Option<u32>,
    /// How many bytes a decoder may allocate, more or less, besides the decoded image.
    pub max_alloc: Option<u64>,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { max_image_width: None, max_image_height: None, max_alloc: Some(512 * 1024 * 1024) }
    }
}

impl Limits {
    pub fn no_limits() -> Limits {
        Limits { max_image_width: None, max_image_height: None, max_alloc: None }
    }

    pub fn check_dimensions(&self, width: u32, height: u32) -> ImageResult<()> {
        if size::fits(width, height, self.bounds()) { Ok(()) } else { Err(refusal(Refusal::Sides)) }
    }

    fn bounds(&self) -> Bounds {
        Bounds { width: self.max_image_width, height: self.max_image_height, memory: self.max_alloc }
    }

    /// Decides whether a decoder's image may be made, and takes its bytes from what may be allocated.
    pub(crate) fn admit<D: ImageDecoder>(&mut self, decoder: &D) -> ImageResult<()> {
        let (width, height) = decoder.dimensions();
        let pixel = decoder.color_type().bytes_per_pixel();
        self.max_alloc = size::admit(width, height, pixel, self.bounds()).map_err(refusal)?;
        Ok(())
    }

    /// Takes this many bytes from what may be allocated.
    pub fn reserve(&mut self, amount: u64) -> ImageResult<()> {
        self.max_alloc = size::spend(self.max_alloc, amount).ok_or_else(ImageError::out_of_memory)?;
        Ok(())
    }

    /// Gives them back.
    pub fn free(&mut self, amount: u64) {
        self.max_alloc = self.max_alloc.map(|left| left.saturating_add(amount));
    }
}
