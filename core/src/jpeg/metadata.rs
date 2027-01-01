//! The segments that say something about the image and have none of it.

use super::error::JpegError;
use super::{IccChunk, JpegDecoder};

impl JpegDecoder<'_> {
    /// Exif metadata.
    pub(super) fn parse_app1(&mut self) -> Result<(), JpegError> {
        const EXTENDED_XMP: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

        let body = self.stream.segment()?.left;
        if body.len() > 6 && body.starts_with(b"Exif\0\0") {
            self.exif_data = Some(body[6..].to_vec());
        } else if body.len() > EXTENDED_XMP.len()
            && body.starts_with(EXTENDED_XMP)
            && body.len() - EXTENDED_XMP.len() < 40
        {
            return Err(JpegError::FormatStatic("Too small Extended XMP segment"));
        }
        Ok(())
    }

    /// A piece of the ICC profile.
    pub(super) fn parse_app2(&mut self) -> Result<(), JpegError> {
        let body = self.stream.segment()?.left;
        // The pieces are numbered with a byte, so there cannot be more.
        if body.len() > 14 && body.starts_with(b"ICC_PROFILE\0") && self.icc_data.len() < 255 {
            self.icc_data.push(IccChunk {
                seq_no: body[12],
                num_markers: body[13],
                data: body[14..].to_vec(),
            });
        }
        Ok(())
    }

    /// Adobe's note of the colour space.
    pub(super) fn parse_app14(&mut self) -> Result<(), JpegError> {
        let body = self.stream.segment()?.left;
        if !body.starts_with(b"Adobe") {
            return Ok(());
        }
        if body.len() < 12 {
            return Err(JpegError::FormatStatic("Too short of a length for App14 segment"));
        }
        self.adobe_transform = Some(body[11]);
        Ok(())
    }

    /// The ICC profile, if all of its pieces are there.
    pub(crate) fn icc_profile(&self) -> Option<Vec<u8>> {
        let count = self.icc_data.len();
        if !self.headers_decoded || count == 0 {
            return None;
        }
        let mut pieces: Vec<Option<&IccChunk>> = vec![None; 256];
        for chunk in &self.icc_data {
            let place = &mut pieces[usize::from(chunk.seq_no)];
            if usize::from(chunk.num_markers) != count || chunk.seq_no == 0 || place.is_some() {
                return None;
            }
            *place = Some(chunk);
        }
        let mut profile = Vec::new();
        for piece in &pieces[1..=count] {
            profile.extend_from_slice(piece.as_ref()?.data.as_slice());
        }
        Some(profile)
    }
}
