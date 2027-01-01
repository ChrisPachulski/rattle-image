//! Markers within the data and between scans.

use super::JpegDecoder;
use super::bits::BitStream;
use super::error::JpegError;
use super::marker::Marker;
use super::reader::Reader;

const MAX_SEGMENTS: usize = 64;
pub(super) const MAX_SCANS: usize = 100;

const SCANS_WITH_DNL: JpegError =
    JpegError::FormatStatic("JPEG with DNL cannot contain multiple scans");

/// What comes after a scan.
pub(super) enum After {
    /// Another scan, whose header has been read.
    Scan,
    /// Another scan, although there is nothing left that it could have.
    ExtraScan,
    /// The end of the image, or of the file.
    End,
}

pub(super) fn too_many_scans() -> JpegError {
    JpegError::Format(format!("Too many scans, exceeded limit of {}", MAX_SCANS))
}

/// The marker that the data stopped at, or else the next one in the file.
pub(super) fn get_marker(
    reader: &mut Reader<'_>,
    stream: &mut BitStream,
) -> Result<Marker, JpegError> {
    if let Some(marker) = stream.marker.take() {
        return Ok(marker);
    }
    while !reader.eof() {
        if reader.read_u8()? == 0xff {
            let mut byte = reader.read_u8()?;
            while byte == 0xff {
                byte = reader.read_u8()?;
            }
            if byte != 0 {
                return Ok(Marker::from_u8(byte));
            }
        }
    }
    Err(JpegError::ExhaustedData)
}

impl JpegDecoder<'_> {
    /// An image with a DNL segment has one scan, because that says how long the scan is.
    pub(super) fn check_no_dnl(&self) -> Result<(), JpegError> {
        if self.dnl_image { Err(SCANS_WITH_DNL) } else { Ok(()) }
    }

    /// Reads the segments up to the next scan, from the one on whose marker was read. If the image
    /// `is_complete`, it does not matter if the file ends here.
    pub(super) fn find_next_scan(
        &mut self,
        first: Marker,
        stream: &mut BitStream,
        is_complete: bool,
    ) -> Result<After, JpegError> {
        match self.read_up_to_scan(first, stream, is_complete) {
            Err(e) if is_complete && e.is_end_of_data() => Ok(After::End),
            result => result,
        }
    }

    fn read_up_to_scan(
        &mut self,
        first: Marker,
        stream: &mut BitStream,
        is_complete: bool,
    ) -> Result<After, JpegError> {
        const TOO_MANY: JpegError =
            JpegError::FormatStatic("Too many markers between scans (exceeded limit of 64)");

        self.parse_marker(first)?;
        stream.reset();
        let mut seen = 0;
        loop {
            if !is_complete && seen >= MAX_SEGMENTS {
                return Err(TOO_MANY);
            }
            seen += 1;
            let marker = get_marker(&mut self.stream, stream)?;
            match marker {
                Marker::Sos if seen > MAX_SEGMENTS => return Err(TOO_MANY),
                Marker::Sos if is_complete => {
                    self.check_no_dnl()?;
                    return Ok(After::ExtraScan);
                }
                Marker::Sos => {
                    self.parse_marker(marker)?;
                    stream.reset();
                    return Ok(After::Scan);
                }
                Marker::Eoi => {
                    stream.seen_eoi = true;
                    return Ok(After::End);
                }
                _ if marker.is_between_scans() || marker == Marker::Dnl => {
                    self.parse_marker(marker)?;
                }
                _ if is_complete => return Ok(After::End),
                _ => {
                    let length = self.stream.read_u16()?;
                    self.stream.skip(usize::from(length.saturating_sub(2)));
                }
            }
        }
    }

    /// Reads what there is after the last scan, which can still show that the file is damaged.
    pub(super) fn read_up_to_end(
        &mut self,
        stream: &mut BitStream,
        is_complete: bool,
    ) -> Result<(), JpegError> {
        if stream.seen_eoi {
            return Ok(());
        }
        match get_marker(&mut self.stream, stream) {
            Ok(Marker::Sos) => self.check_no_dnl(),
            Ok(marker) if marker.is_between_scans() || marker == Marker::Dnl => {
                match self.find_next_scan(marker, stream, is_complete)? {
                    After::Scan => self.check_no_dnl(),
                    _ => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    /// Goes to the marker that should be here, now that enough MCUs have been read. Says whether it is the
    /// one of a restart.
    pub(super) fn handle_restart_interval(
        &mut self,
        stream: &mut BitStream,
    ) -> Result<bool, JpegError> {
        stream.refill(&mut self.stream)?;
        if self.restart_interval != 0 && !stream.has_ended() {
            let Ok(marker) = get_marker(&mut self.stream, stream) else {
                return Err(JpegError::ExhaustedData);
            };
            stream.latch_marker(marker);
        }
        let is_restart = matches!(stream.marker, Some(Marker::Rst(_)));
        self.handle_restart(stream);
        Ok(is_restart)
    }

    pub(super) fn handle_restart(&mut self, stream: &mut BitStream) {
        self.todo = self.restart_interval;
        match stream.marker {
            Some(Marker::Rst(_)) => {
                stream.reset();
                for component in &mut self.components {
                    component.dc_pred = 0;
                }
            }
            Some(_) => stream.discard_bits(),
            None => {}
        }
    }
}
