//! The headers of the frame and of its scans.

use super::JpegDecoder;
use super::components::{Component, SampleRatio};
use super::error::JpegError;
use super::reader::Body;

/// Without arithmetic coding, which zune-jpeg has too but leaves out by default.
const ARITHMETIC: &str =
    "The library cannot yet decode Images Encoded with Extended Sequential DCT Arithmetic scheme";
const PROGRESSIVE_ARITHMETIC: &str =
    "The library cannot yet decode images encoded with Progressive DCT Arithmetic scheme";

fn kind_name(kind: u8) -> &'static str {
    match kind {
        0 => "Baseline DCT",
        1 => "Extended sequential DCT, Huffman Coding",
        2 => "Progressive DCT,Huffman Encoding",
        3 => "Lossless (sequential) Huffman encoding",
        _ => "Lossless (sequential) arithmetic coding",
    }
}

impl JpegDecoder<'_> {
    pub(super) fn parse_start_of_frame(&mut self, kind: u8) -> Result<(), JpegError> {
        match kind {
            0..=3 | 11 => {}
            9 => return Err(JpegError::Unsupported(ARITHMETIC)),
            10 => return Err(JpegError::Unsupported(PROGRESSIVE_ARITHMETIC)),
            _ => {
                return Err(JpegError::Format(format!("Unsupported image format (SOF_{})", kind)));
            }
        }
        if self.seen_sof {
            return Err(JpegError::SofError("Two Start of Frame Markers".to_owned()));
        }
        let is_lossless = matches!(kind, 3 | 11);
        let mut body = self.stream.segment()?;
        let length = body.left.len() + 2;
        for table in self.dc_huffman_tables.iter().flatten() {
            if !table.has_lengths_up_to(if is_lossless { 16 } else { 15 }) {
                return Err(JpegError::HuffmanDecode("Bad Huffman Table".to_owned()));
            }
        }
        let precision = body.read_u8()?;
        let is_known = match kind {
            0 => precision == 8,
            1 | 2 => precision == 8 || precision == 12,
            _ => (2..=16).contains(&precision),
        };
        if !is_known {
            return Err(JpegError::SofError(format!(
                "Unsupported {}-bit sample precision for {}",
                precision,
                kind_name(kind)
            )));
        }
        let height = usize::from(body.read_u16()?);
        let width = usize::from(body.read_u16()?);
        self.check_dimensions(width, height)?;
        let count = usize::from(body.read_u8()?);
        if count == 0 {
            return Err(JpegError::SofError("Number of components cannot be zero.".to_owned()));
        }
        let expected = 8 + 3 * count;
        if length != expected {
            return Err(JpegError::SofError(format!(
                "Length of start of frame differs from expected {},value is {}",
                expected, length
            )));
        }
        if count > 4 {
            return Err(JpegError::SofError(format!(
                "Invalid number of components in start of frame {}, expected in range 1..=4",
                count
            )));
        }
        let mut components = Vec::new();
        for _ in 0..count {
            components.push(Component::new(body.take(3)?)?);
        }

        let h_max = components.iter().map(|c| c.horizontal_sample).max().unwrap_or(1);
        let v_max = components.iter().map(|c| c.vertical_sample).max().unwrap_or(1);
        self.sample_ratio = SampleRatio::new(h_max, v_max);
        self.components = components;
        self.precision = precision;
        self.width = width;
        self.height = height;
        self.expects_dnl = height == 0;
        self.dnl_image = height == 0;
        self.sof = kind;
        self.seen_sof = true;
        Ok(())
    }

    fn check_dimensions(&self, width: usize, height: usize) -> Result<(), JpegError> {
        if width > self.max_width {
            return Err(JpegError::Format(format!(
                "Image width {} greater than width limit {}. If use `set_limits` if you want to support huge images",
                width, self.max_width
            )));
        }
        if height > self.max_height {
            return Err(JpegError::Format(format!(
                "Image height {} greater than height limit {}. If use `set_limits` if you want to support huge images",
                height, self.max_height
            )));
        }
        if width == 0 { Err(JpegError::ZeroError) } else { Ok(()) }
    }

    /// The header of a scan. Nothing changes if there is anything wrong with it.
    pub(super) fn parse_sos(&mut self) -> Result<(), JpegError> {
        let mut body = self.stream.segment()?;
        let length = body.left.len() + 2;
        let count = usize::from(body.read_u8()?);
        if length != 6 + 2 * count {
            return Err(JpegError::SosError(format!("Bad SOS length {},corrupt jpeg", length)));
        }
        if !(1..5).contains(&count) {
            return Err(JpegError::SosError(format!(
                "Invalid number of components in start of scan {}, expected in range 1..5",
                count
            )));
        }
        if self.components.is_empty() {
            return Err(JpegError::FormatStatic(
                "Error decoding SOF Marker, Number of components cannot be zero.",
            ));
        }
        let mut order = self.z_order;
        let mut tables = [0u8; 4];
        let mut seen: Vec<u8> = Vec::new();
        for i in 0..count {
            let id = body.read_u8()?;
            if seen.contains(&id) {
                return Err(JpegError::SofError(format!(
                    "Duplicate ID {} seen twice in the same component",
                    id
                )));
            }
            seen.push(id);
            tables[i] = body.read_u8()?;
            let Some(index) = self.components.iter().position(|c| c.id == id) else {
                let ids: Vec<u8> = self.components.iter().map(|c| c.id).collect();
                return Err(JpegError::SofError(format!(
                    "Invalid component id {}, expected one one of {:?}",
                    id, ids
                )));
            };
            order[i] = index;
        }
        self.parse_spectrum(&mut body)?;

        self.num_scans = count;
        self.z_order = order;
        for (index, tables) in order.iter().zip(tables.iter()).take(count) {
            let component = &mut self.components[*index];
            component.dc_huff_table = usize::from(tables >> 4);
            component.ac_huff_table = usize::from(tables & 0xf);
            component.dc_pred = 0;
        }
        self.todo = match self.restart_interval {
            0 => 0x7fff_ffff,
            interval => interval,
        };
        Ok(())
    }

    /// Which coefficients the scan has, and which of their bits. For lossless images these numbers are
    /// something else: how samples are predicted, and how many bits they have lost.
    fn parse_spectrum(&mut self, body: &mut Body<'_>) -> Result<(), JpegError> {
        let start = body.read_u8()?;
        let end = body.read_u8()?;
        let approximation = body.read_u8()?;
        let (high, low) = (approximation >> 4, approximation & 0xf);
        let out_of_range = |name: &str, value: u8, max: u8| {
            JpegError::SosError(format!(
                "Invalid {} parameter {}, range should be 0-{}",
                name, value, max
            ))
        };
        if self.is_lossless() {
            if !(1..=7).contains(&start) || end != 0 || high != 0 || low >= self.precision {
                return Err(JpegError::SosError(format!(
                    "Invalid lossless scan parameters: predictor={}, Se={}, Ah={}, Pt={}",
                    start, end, high, low
                )));
            }
        } else if end > 63 {
            return Err(out_of_range("Se", end, 63));
        } else if low > 13 {
            return Err(out_of_range("Al", low, 13));
        } else if start > 63 {
            return Err(out_of_range("Ss", start, 63));
        } else if high > 13 {
            return Err(out_of_range("Ah", high, 13));
        }
        self.spec_start = start;
        self.spec_end = end;
        self.succ_high = high;
        self.succ_low = low;
        Ok(())
    }
}
