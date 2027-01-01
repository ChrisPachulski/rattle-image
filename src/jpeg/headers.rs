//! The segments before and between the scans.

use super::bits::un_zig_zag;
use super::components::{Component, SampleRatio};
use super::error::JpegError;
use super::huffman::HuffmanTable;
use super::marker::Marker;
use super::{ColorSpace, IccChunk, JpegDecoder};

impl JpegDecoder<'_> {
    /// Reads up to the first scan.
    pub(crate) fn decode_headers(&mut self) -> Result<(), JpegError> {
        if self.headers_decoded {
            return Ok(());
        }
        let magic = self.stream.get_u16_be_err()?;
        if magic != 0xffd8 {
            return Err(JpegError::IllegalMagicBytes(magic));
        }
        let mut last_byte = 0u8;
        loop {
            let mut byte = self.stream.read_u8_err()?;
            // Some images have filler between 0xff and the rest of the marker.
            if last_byte == 0xff {
                while byte == 0xff || byte == 0 {
                    last_byte = byte;
                    byte = self.stream.read_u8_err()?;
                }
            }
            if last_byte == 0xff {
                match Marker::from_u8(byte) {
                    marker @ Marker::Sos => {
                        self.parse_marker(marker)?;
                        self.headers_decoded = true;
                        // Some encoders say so by the names of the components.
                        let names = self.components.iter().map(|c| c.id);
                        if names.eq([b'R', b'G', b'B']) {
                            self.input_colorspace = ColorSpace::Rgb;
                        }
                        return Ok(());
                    }
                    marker => self.parse_marker(marker)?,
                }
            }
            last_byte = byte;
        }
    }

    pub(super) fn parse_marker(&mut self, marker: Marker) -> Result<(), JpegError> {
        match marker {
            Marker::Sof(kind) => {
                self.is_progressive |= kind == 2;
                self.parse_start_of_frame()
            }
            Marker::App(0) => {
                let mut length = self.stream.get_u16_be_err()?;
                if length < 2 {
                    return Err(invalid_length(length));
                }
                if length > 5 {
                    self.is_mjpeg |= self.stream.read_exact(5)? == b"AVI1\0";
                    length -= 5;
                }
                self.stream.skip(usize::from(length.saturating_sub(2)));
                Ok(())
            }
            Marker::App(1) => self.parse_app1(),
            Marker::App(2) => self.parse_app2(),
            Marker::App(13) => self.parse_app13(),
            Marker::App(14) => self.parse_app14(),
            Marker::Dqt => self.parse_dqt(),
            Marker::Dht => self.parse_huffman(),
            Marker::Sos => self.parse_sos(),
            Marker::Eoi => Err(JpegError::FormatStatic("Premature End of image")),
            Marker::Dac | Marker::Dnl => {
                let name = if marker == Marker::Dac { "DAC" } else { "DNL" };
                Err(JpegError::Format(format!(
                    "Parsing of the following header `{}` is not supported,cannot continue",
                    name
                )))
            }
            Marker::Dri => {
                if self.stream.get_u16_be_err()? != 4 {
                    return Err(JpegError::FormatStatic("Bad DRI length, Corrupt JPEG"));
                }
                self.restart_interval = usize::from(self.stream.get_u16_be_err()?);
                self.todo = self.restart_interval;
                Ok(())
            }
            _ => {
                let length = self.stream.get_u16_be_err()?;
                if length < 2 {
                    return Err(invalid_length(length));
                }
                self.stream.skip(usize::from(length - 2));
                Ok(())
            }
        }
    }

    fn parse_huffman(&mut self) -> Result<(), JpegError> {
        let Some(length) = self.stream.get_u16_be_err()?.checked_sub(2) else {
            return Err(JpegError::FormatStatic("Invalid Huffman length in image"));
        };
        let mut length = usize::from(length);
        while length > 16 {
            let info = self.stream.read_u8_err()?;
            let class = info >> 4;
            let index = usize::from(info & 0xf);
            if index > 3 {
                return Err(JpegError::HuffmanDecode(format!(
                    "Invalid DHT index {}, expected between 0 and 3",
                    index
                )));
            }
            if class > 1 {
                return Err(JpegError::HuffmanDecode(format!(
                    "Invalid DHT position {}, should be 0 or 1",
                    class
                )));
            }
            let mut counts = [0u8; 17];
            counts[1..].copy_from_slice(self.stream.read_exact(16)?);
            let left = length - 17;
            let sum: usize = counts.iter().map(|count| usize::from(*count)).sum();
            if sum > 256 {
                return Err(JpegError::FormatStatic(
                    "Encountered Huffman table with excessive length in DHT",
                ));
            }
            if sum > left {
                return Err(JpegError::HuffmanDecode(format!(
                    "Excessive Huffman table of length {} found when header length is {}",
                    sum, left
                )));
            }
            length = left - sum;
            let symbols = self.stream.read_exact(sum)?;
            let table = Some(HuffmanTable::new(&counts, symbols, class == 0)?);
            if class == 0 {
                self.dc_huffman_tables[index] = table;
            } else {
                self.ac_huffman_tables[index] = table;
            }
        }
        if length > 0 {
            return Err(JpegError::FormatStatic("Bogus Huffman table definition"));
        }
        Ok(())
    }

    fn parse_dqt(&mut self) -> Result<(), JpegError> {
        let Some(length) = self.stream.get_u16_be_err()?.checked_sub(2) else {
            return Err(JpegError::FormatStatic(
                "Invalid DQT length. Length should be greater than 2",
            ));
        };
        let mut length = usize::from(length);
        while length > 0 {
            let info = self.stream.read_u8_err()?;
            let precision = usize::from(info >> 4);
            let index = usize::from(info & 0x0f);
            let size = 64 * (precision + 1);
            if size + 1 > length {
                return Err(JpegError::DqtError(format!(
                    "Invalid QT table bytes left :{}. Too small to construct a valid qt table which should be {} long",
                    length,
                    size + 1
                )));
            }
            if precision > 1 {
                return Err(JpegError::DqtError(format!(
                    "Expected QT precision value of either 0 or 1, found {}",
                    precision
                )));
            }
            let mut table = [0i32; 64];
            if precision == 0 {
                for (position, value) in self.stream.read_exact(64)?.iter().enumerate() {
                    table[un_zig_zag(position)] = i32::from(*value);
                }
            } else {
                for position in 0..64 {
                    table[un_zig_zag(position)] = i32::from(self.stream.get_u16_be_err()?);
                }
            }
            length -= size + 1;
            if index > 3 {
                return Err(JpegError::DqtError(format!(
                    "Too large table position for QT :{}, expected between 0 and 3",
                    index
                )));
            }
            self.qt_tables[index] = Some(table);
        }
        Ok(())
    }

    fn parse_start_of_frame(&mut self) -> Result<(), JpegError> {
        if self.seen_sof {
            return Err(JpegError::SofError("Two Start of Frame Markers".to_owned()));
        }
        let length = self.stream.get_u16_be_err()?;
        let precision = self.stream.read_u8_err()?;
        if precision != 8 {
            return Err(JpegError::SofError(format!(
                "The library can only parse 8-bit images, the image has {} bits of precision",
                precision
            )));
        }
        self.height = usize::from(self.stream.get_u16_be_err()?);
        self.width = usize::from(self.stream.get_u16_be_err()?);
        if self.width > self.max_width {
            return Err(JpegError::Format(format!(
                "Image width {} greater than width limit {}. If use `set_limits` if you want to support huge images",
                self.width, self.max_width
            )));
        }
        if self.height > self.max_height {
            return Err(JpegError::Format(format!(
                "Image height {} greater than height limit {}. If use `set_limits` if you want to support huge images",
                self.height, self.max_height
            )));
        }
        if self.width == 0 || self.height == 0 {
            return Err(JpegError::ZeroError);
        }
        let count = self.stream.read_u8_err()?;
        if count == 0 {
            return Err(JpegError::SofError("Number of components cannot be zero.".to_owned()));
        }
        let expected = 8 + 3 * u16::from(count);
        if length != expected {
            return Err(JpegError::SofError(format!(
                "Length of start of frame differs from expected {},value is {}",
                expected, length
            )));
        }
        if count == 1 {
            self.input_colorspace = ColorSpace::Luma;
        }
        if count == 4 && self.input_colorspace == ColorSpace::YCbCr {
            self.input_colorspace = ColorSpace::Cmyk;
        }
        let mut components = Vec::new();
        for index in 0..usize::from(count) {
            components.push(Component::new(self.stream.read_exact(3)?, index)?);
        }
        self.seen_sof = true;
        let h_max = components.iter().map(|c| c.horizontal_sample).max().unwrap_or(1);
        let v_max = components.iter().map(|c| c.vertical_sample).max().unwrap_or(1);
        self.components = components;
        self.sample_ratio = SampleRatio::new(h_max, v_max);
        Ok(())
    }

    pub(super) fn parse_sos(&mut self) -> Result<(), JpegError> {
        let length = usize::from(self.stream.get_u16_be_err()?);
        let count = self.stream.read_u8_err()?;
        self.num_scans = usize::from(count);
        if length != 6 + 2 * self.num_scans {
            return Err(JpegError::SosError(format!("Bad SOS length {},corrupt jpeg", length)));
        }
        if !(1..5).contains(&count) {
            return Err(JpegError::SosError(format!(
                "Invalid number of components in start of scan {}, expected in range 1..5",
                count
            )));
        }
        if !self.seen_sof {
            return Err(JpegError::FormatStatic(
                "Error decoding SOF Marker, Number of components cannot be zero.",
            ));
        }
        self.scan_subsampled = false;
        let mut seen: Vec<u8> = Vec::new();
        for i in 0..self.num_scans {
            let id = self.stream.read_u8_err()?;
            if seen.contains(&id) {
                return Err(JpegError::SofError(format!(
                    "Duplicate ID {} seen twice in the same component",
                    id
                )));
            }
            seen.push(id);
            let tables = self.stream.read_u8_err()?;
            let Some(index) = self.components.iter().position(|c| c.id == id) else {
                let ids: Vec<u8> = self.components.iter().map(|c| c.id).collect();
                return Err(JpegError::SofError(format!(
                    "Invalid component id {}, expected one one of {:?}",
                    id, ids
                )));
            };
            let component = &mut self.components[index];
            component.dc_huff_table = usize::from(tables >> 4);
            component.ac_huff_table = usize::from(tables & 0xf);
            self.z_order[i] = index;
            if component.vertical_sample != 1 || component.horizontal_sample != 1 {
                self.scan_subsampled = true;
            }
        }

        self.spec_start = self.stream.read_u8_err()?;
        self.spec_end = self.stream.read_u8_err()?;
        let approximation = self.stream.read_u8_err()?;
        self.succ_high = approximation >> 4;
        if self.spec_end > 63 {
            return Err(JpegError::SosError(format!(
                "Invalid Se parameter {}, range should be 0-63",
                self.spec_end
            )));
        }
        if self.spec_start > 63 {
            return Err(JpegError::SosError(format!(
                "Invalid Ss parameter {}, range should be 0-63",
                self.spec_start
            )));
        }
        if self.succ_high > 13 {
            // The text has the other parameter in it, from the scan before.
            return Err(JpegError::SosError(format!(
                "Invalid Ah parameter {}, range should be 0-13",
                self.succ_low
            )));
        }
        self.succ_low = approximation & 0xf;
        if self.succ_low > 13 {
            return Err(JpegError::SosError(format!(
                "Invalid Al parameter {}, range should be 0-13",
                self.succ_low
            )));
        }
        Ok(())
    }

    /// The length of a segment without the length itself.
    fn app_length(&mut self, message: &'static str) -> Result<usize, JpegError> {
        match self.stream.get_u16_be().checked_sub(2) {
            Some(length) => Ok(usize::from(length)),
            None => Err(JpegError::FormatStatic(message)),
        }
    }

    /// Whether the segment has this at its start and more after it.
    fn starts_with(&self, prefix: &[u8], length: usize) -> Result<bool, JpegError> {
        Ok(length > prefix.len() && self.stream.peek_at(0, prefix.len())? == prefix)
    }

    /// Exif metadata; XMP is only checked.
    fn parse_app1(&mut self) -> Result<(), JpegError> {
        const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
        const EXTENDED_XMP: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

        let length = self.app_length("Too small app1 length")?;
        if self.starts_with(b"Exif\0\0", length)? {
            self.stream.skip(6);
            self.exif_data = Some(self.stream.peek_at(0, length - 6)?.to_vec());
            self.stream.skip(length - 6);
            return Ok(());
        }
        if self.starts_with(XMP, length)? {
            self.stream.peek_at(XMP.len(), length - XMP.len())?;
        } else if self.starts_with(EXTENDED_XMP, length)? {
            let left = length - EXTENDED_XMP.len();
            if left < 40 {
                return Err(JpegError::FormatStatic("Too small Extended XMP segment"));
            }
            self.stream.peek_at(EXTENDED_XMP.len(), 40)?;
            self.stream.peek_at(EXTENDED_XMP.len() + 40, left - 40)?;
        }
        self.stream.skip(length);
        Ok(())
    }

    /// A piece of the ICC profile; other known things are only checked.
    fn parse_app2(&mut self) -> Result<(), JpegError> {
        const GAIN_MAP: &[u8] = b"urn:iso:std:iso:ts:21496:-1\0";
        const MULTI_PICTURE: &[u8] = b"MPF\0";

        let length = self.app_length("Too small app2 segment")?;
        if length > 14 && self.stream.peek_at(0, 12)? == b"ICC_PROFILE\0" {
            self.stream.skip(12);
            let seq_no = self.stream.read_u8();
            let num_markers = self.stream.read_u8();
            let data = self.stream.peek_at(0, length - 14)?.to_vec();
            self.icc_data.push(IccChunk { seq_no, num_markers, data });
            self.stream.skip(length - 14);
            return Ok(());
        }
        if self.starts_with(GAIN_MAP, length)? {
            let left = length - GAIN_MAP.len();
            self.stream.skip(GAIN_MAP.len());
            if left == 4 {
                self.stream.get_u16_be();
                self.stream.get_u16_be();
                return Ok(());
            }
            if left > 4 {
                self.stream.peek_at(0, left)?;
            }
            self.stream.skip(left);
            return Ok(());
        }
        if self.starts_with(MULTI_PICTURE, length)? {
            self.stream.peek_at(MULTI_PICTURE.len(), length - MULTI_PICTURE.len())?;
        }
        self.stream.skip(length);
        Ok(())
    }

    /// IPTC metadata, which is only checked.
    fn parse_app13(&mut self) -> Result<(), JpegError> {
        const IPTC: &[u8] = b"Photoshop 3.0\0";
        let length = self.app_length("Too small APP13 length")?;
        if self.starts_with(IPTC, length)? {
            self.stream.peek_at(IPTC.len(), length - IPTC.len())?;
        }
        self.stream.skip(length);
        Ok(())
    }

    /// Adobe's note of the colour space.
    fn parse_app14(&mut self) -> Result<(), JpegError> {
        let length = self.app_length("Too small APP14 length")?;
        if self.stream.peek_at(0, 5)? != b"Adobe" {
            self.stream.skip(length);
            return Ok(());
        }
        if length < 12 {
            return Err(JpegError::FormatStatic("Too short of a length for App14 segment"));
        }
        self.stream.skip(11);
        self.input_colorspace = match self.stream.read_u8() {
            0 => ColorSpace::Cmyk,
            1 => ColorSpace::YCbCr,
            2 => ColorSpace::Ycck,
            transform => {
                return Err(JpegError::Format(format!("Unknown Adobe colorspace {}", transform)));
            }
        };
        self.stream.skip(length - 12);
        Ok(())
    }

    /// The ICC profile, if all of its pieces are there.
    pub(crate) fn icc_profile(&self) -> Option<Vec<u8>> {
        let count = self.icc_data.len();
        if !self.headers_decoded || count == 0 || count >= 255 {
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

fn invalid_length(length: u16) -> JpegError {
    JpegError::Format(format!("Found a marker with invalid length:{}\n", length))
}
