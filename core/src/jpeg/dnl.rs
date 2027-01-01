//! Images whose height is not in the frame header, but in a DNL segment after the data.

use super::JpegDecoder;
use super::between::get_marker;
use super::bits::BitStream;
use super::error::JpegError;
use super::marker::Marker;
use super::row::Next;

pub(super) const NO_HEIGHT: JpegError =
    JpegError::FormatStatic("Scan ended before the DNL marker that defines the image height");

impl JpegDecoder<'_> {
    fn check_dnl_height(&self, height: usize) -> Result<(), JpegError> {
        if height == 0 {
            return Err(JpegError::FormatStatic("DNL height must be nonzero"));
        }
        if height > self.max_height {
            return Err(JpegError::Format(format!(
                "DNL height {} greater than height limit {}",
                height, self.max_height
            )));
        }
        if !self.expects_dnl && self.height != height {
            return Err(JpegError::Format(format!(
                "DNL height changed from {} to {} during replay",
                self.height, height
            )));
        }
        Ok(())
    }

    fn set_dnl_height(&mut self, height: usize) -> Result<(), JpegError> {
        self.check_dnl_height(height)?;
        self.height = height;
        self.expects_dnl = false;
        Ok(())
    }

    /// The segment before or between scans. It means nothing if the height is known.
    pub(super) fn parse_dnl(&mut self) -> Result<(), JpegError> {
        let mut body = self.stream.segment()?;
        if body.left.len() != 2 {
            return Err(JpegError::FormatStatic("Malformed DNL segment: expected 2-byte body"));
        }
        let height = usize::from(body.read_u16()?);
        if self.dnl_image { self.set_dnl_height(height) } else { Ok(()) }
    }

    fn read_dnl_height(&mut self) -> Result<usize, JpegError> {
        if self.stream.read_u16()? != 4 {
            return Err(JpegError::FormatStatic("Malformed DNL segment: length must be 4"));
        }
        Ok(usize::from(self.stream.read_u16()?))
    }

    /// The segment after the row `row` of the data. There can be more rows, of bits read before it.
    pub(super) fn dnl_after_row(
        &mut self,
        stream: &mut BitStream,
        row: usize,
    ) -> Result<Next, JpegError> {
        stream.marker = None;
        let height = self.read_dnl_height()?;
        self.set_dnl_height(height)?;
        self.pending_dnl = Some((height, self.stream.position()));
        self.check_last_row(stream, row, height)
    }

    /// Whether the row was the last one that the DNL segment allows.
    pub(super) fn check_last_row(
        &mut self,
        stream: &mut BitStream,
        row: usize,
        height: usize,
    ) -> Result<Next, JpegError> {
        let rows = height.div_ceil(self.v_max * 8);
        if row + 1 < rows {
            stream.latch_marker(Marker::Dnl);
            return Ok(Next::Row);
        }
        if row + 1 > rows {
            return Err(wrong_rows(height, rows, row + 1));
        }
        if stream.marker == Some(Marker::Dnl) {
            stream.marker = None;
        }
        self.pending_dnl = None;
        Ok(Next::DnlFound(height))
    }

    pub(super) fn check_dnl_rows(
        &self,
        height: usize,
        decoded: usize,
        all_in_first_scan: bool,
    ) -> Result<(), JpegError> {
        let rows = if all_in_first_scan {
            height.div_ceil(self.v_max * 8)
        } else {
            let component = &self.components[self.z_order[0]];
            (height * component.vertical_sample).div_ceil(self.v_max * 8)
        };
        if decoded == rows { Ok(()) } else { Err(wrong_rows(height, rows, decoded)) }
    }

    /// After a DNL segment only the bits that were read before it may be used.
    pub(super) fn check_pending_dnl(&self, stream: &BitStream) -> Result<(), JpegError> {
        let Some((_, position)) = self.pending_dnl else {
            return Ok(());
        };
        let has_moved = self.stream.position() != position;
        if has_moved || stream.is_padding_used || stream.overread_by > 0 {
            return Err(JpegError::FormatStatic(
                "Entropy data ended before the height declared by DNL",
            ));
        }
        Ok(())
    }

    /// Looks for the segment behind the data.
    pub(super) fn find_dnl(
        &mut self,
        stream: &mut BitStream,
        decoded: usize,
    ) -> Result<(), JpegError> {
        match get_marker(&mut self.stream, stream) {
            Ok(Marker::Dnl) => {
                let height = self.read_dnl_height()?;
                self.check_dnl_height(height)?;
                self.check_dnl_rows(height, decoded, true)?;
                self.set_dnl_height(height)
            }
            Ok(other) => Err(JpegError::Format(format!(
                "Expected DNL marker after height-0 scan, got {}",
                other
            ))),
            Err(_) => Err(JpegError::FormatStatic(
                "DNL marker expected (SOF height was 0) but not found in scan data",
            )),
        }
    }
}

fn wrong_rows(height: usize, rows: usize, decoded: usize) -> JpegError {
    JpegError::Format(format!(
        "DNL height {} requires {} MCU rows, decoded {}",
        height, rows, decoded
    ))
}
