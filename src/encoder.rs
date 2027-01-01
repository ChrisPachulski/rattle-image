//! What all encoders have in common.

use crate::color::ExtendedColorType;
use crate::error::{ImageResult, UnsupportedError, UnsupportedErrorKind};

pub trait ImageEncoder {
    /// Writes a whole image. The samples are in the machine's byte order, and there have to be as many
    /// bytes as the size and the colour type say.
    fn write_image(
        self,
        buf: &[u8],
        width: u32,
        height: u32,
        color_type: ExtendedColorType,
    ) -> ImageResult<()>
    where
        Self: Sized;

    fn set_icc_profile(&mut self, _icc_profile: Vec<u8>) -> Result<(), UnsupportedError> {
        Err(UnsupportedError::new(
            None,
            UnsupportedErrorKind::GenericFeature(
                "ICC profiles are not supported for this format".to_string(),
            ),
        ))
    }

    fn set_exif_metadata(&mut self, _exif: Vec<u8>) -> Result<(), UnsupportedError> {
        Err(UnsupportedError::new(
            None,
            UnsupportedErrorKind::GenericFeature(
                "EXIF metadata is not supported for this format".to_string(),
            ),
        ))
    }
}

/// Panics if the buffer is not as large as it has to be.
pub(crate) fn check_length(buf: &[u8], width: u32, height: u32, color_type: ExtendedColorType) {
    let expected = color_type.buffer_size(width, height);
    assert!(
        expected == buf.len() as u64,
        "Invalid buffer length: expected {} got {} for {}x{} image",
        expected,
        buf.len(),
        width,
        height
    );
}
