//! The segments before and between the scans.

use super::bits::un_zig_zag;
use super::error::JpegError;
use super::huffman::{HuffmanTable, Symbols};
use super::marker::Marker;
use super::{ColorSpace, JpegDecoder};

impl JpegDecoder<'_> {
    /// Reads up to the first scan.
    pub(crate) fn decode_headers(&mut self) -> Result<(), JpegError> {
        if self.headers_decoded {
            return Ok(());
        }
        let magic = self.stream.read_u16()?;
        if magic != 0xffd8 {
            return Err(JpegError::IllegalMagicBytes(magic));
        }
        let mut last_byte = 0u8;
        loop {
            let mut byte = self.stream.read_u8()?;
            // Some images have filler between 0xff and the rest of the marker.
            if last_byte == 0xff {
                while byte == 0xff || byte == 0 {
                    last_byte = byte;
                    byte = self.stream.read_u8()?;
                }
            }
            if last_byte == 0xff {
                let marker = Marker::from_u8(byte);
                self.parse_marker(marker)?;
                if marker == Marker::Sos {
                    self.input_colorspace = self.colorspace_in_file();
                    self.headers_decoded = true;
                    return Ok(());
                }
            }
            last_byte = byte;
        }
    }

    /// By the rules of libjpeg-turbo.
    fn colorspace_in_file(&self) -> ColorSpace {
        match (self.components.len(), self.adobe_transform) {
            (1, _) => ColorSpace::Luma,
            (3, _) if self.is_jfif => ColorSpace::YCbCr,
            (3, Some(0)) => ColorSpace::Rgb,
            // Some encoders say so by the names of the components.
            (3, None) if self.components.iter().map(|c| c.id).eq([b'R', b'G', b'B']) => {
                ColorSpace::Rgb
            }
            (3, _) => ColorSpace::YCbCr,
            (4, None | Some(0)) => ColorSpace::Cmyk,
            (4, Some(_)) => ColorSpace::Ycck,
            (count, _) => ColorSpace::MultiBand(count),
        }
    }

    pub(super) fn parse_marker(&mut self, marker: Marker) -> Result<(), JpegError> {
        match marker {
            Marker::Sof(kind) => self.parse_start_of_frame(kind),
            Marker::App(0) => {
                let body = self.stream.segment()?.left;
                self.is_jfif |= body.len() >= 14 && body.starts_with(b"JFIF\0");
                self.is_mjpeg |= body.starts_with(b"AVI1\0");
                Ok(())
            }
            Marker::App(1) => self.parse_app1(),
            Marker::App(2) => self.parse_app2(),
            Marker::App(14) => self.parse_app14(),
            Marker::Dqt => self.parse_dqt(),
            Marker::Dht => self.parse_huffman(),
            Marker::Sos => self.parse_sos(),
            Marker::Dnl => self.parse_dnl(),
            Marker::Eoi => Err(JpegError::FormatStatic("Premature End of image")),
            Marker::Dri => {
                let mut body = self.stream.segment()?;
                if body.left.len() != 2 {
                    return Err(JpegError::FormatStatic("Bad DRI length, Corrupt JPEG"));
                }
                self.restart_interval = usize::from(body.read_u16()?);
                self.todo = self.restart_interval;
                Ok(())
            }
            _ => {
                self.stream.segment()?;
                Ok(())
            }
        }
    }

    fn parse_huffman(&mut self) -> Result<(), JpegError> {
        let mut body = self.stream.segment()?;
        while body.left.len() > 16 {
            let info = body.read_u8()?;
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
            counts[1..].copy_from_slice(body.take(16)?);
            let sum: usize = counts.iter().map(|count| usize::from(*count)).sum();
            if sum > 256 {
                return Err(JpegError::FormatStatic(
                    "Encountered Huffman table with excessive length in DHT",
                ));
            }
            if sum > body.left.len() {
                return Err(JpegError::HuffmanDecode(format!(
                    "Excessive Huffman table of length {} found when remaining bytes is {}",
                    sum,
                    body.left.len()
                )));
            }
            let symbols = body.take(sum)?;
            if class == 0 {
                // Only lossless images have differences of 16 bits.
                let limit = if !self.seen_sof || self.is_lossless() { 16 } else { 15 };
                let table = HuffmanTable::new(&counts, symbols, Symbols::Lengths(limit))?;
                self.dc_huffman_tables[index] = Some(table);
            } else {
                let table = HuffmanTable::new(&counts, symbols, Symbols::Runs)?;
                self.ac_huffman_tables[index] = Some(table);
            }
        }
        if !body.left.is_empty() {
            return Err(JpegError::FormatStatic("Bogus Huffman table definition"));
        }
        Ok(())
    }

    fn parse_dqt(&mut self) -> Result<(), JpegError> {
        let mut body = self.stream.segment()?;
        while !body.left.is_empty() {
            let info = body.read_u8()?;
            let precision = usize::from(info >> 4);
            let index = usize::from(info & 0x0f);
            let size = 64 * (precision + 1);
            if size > body.left.len() {
                return Err(JpegError::DqtError(format!(
                    "Invalid QT table bytes left: {}. Too small to construct a valid qt table which should be {} long",
                    body.left.len(),
                    size
                )));
            }
            if index > 3 {
                return Err(JpegError::DqtError(format!(
                    "Too large table position for QT :{}, expected between 0 and 3",
                    index
                )));
            }
            if precision > 1 {
                return Err(JpegError::DqtError(format!(
                    "Expected QT precision value of either 0 or 1, found {}",
                    precision
                )));
            }
            let mut table = [0i32; 64];
            for position in 0..64 {
                let value = match precision {
                    0 => u16::from(body.read_u8()?),
                    _ => body.read_u16()?,
                };
                table[un_zig_zag(position)] = i32::from(value);
            }
            self.qt_tables[index] = Some(table);
        }
        Ok(())
    }
}
