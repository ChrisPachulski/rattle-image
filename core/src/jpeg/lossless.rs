//! Lossless images: each sample is the difference to what its neighbours let expect.

use super::JpegDecoder;
use super::error::JpegError;
use super::huffman::HuffmanTable;
use super::marker::Marker;
use super::reader::Reader;

const ONLY_SIMPLE: JpegError = JpegError::Unsupported(
    "Unsupported lossless Huffman JPEG configuration: only 8-bit grayscale or full-resolution interleaved YCbCr/RGB is supported",
);
const NO_ARITHMETIC: JpegError = JpegError::Unsupported(
    "Lossless arithmetic JPEG requires the arith feature and 8-bit grayscale or full-resolution interleaved YCbCr/RGB",
);
const NO_TABLE: JpegError = JpegError::FormatStatic("Missing lossless JPEG Huffman table");

/// Nothing is read ahead here, and no zeroes are added.
struct Bits {
    byte: u8,
    left: u8,
}

impl Bits {
    fn next(&mut self, reader: &mut Reader<'_>) -> Result<i32, JpegError> {
        if self.left == 0 {
            self.byte = reader.read_u8()?;
            if self.byte == 0xff && reader.read_u8()? != 0 {
                return Err(JpegError::FormatStatic("Premature marker in lossless JPEG scan"));
            }
            self.left = 8;
        }
        self.left -= 1;
        Ok(i32::from(self.byte >> self.left & 1))
    }

    fn difference(
        &mut self,
        reader: &mut Reader<'_>,
        table: &HuffmanTable,
    ) -> Result<i32, JpegError> {
        let mut code = 0;
        for length in 1..17usize {
            code = code << 1 | self.next(reader)?;
            let Some(size) = table.symbol(code, length) else {
                continue;
            };
            if size == 16 {
                return Ok(32768);
            }
            let mut number = 0;
            for _ in 0..size {
                number = number << 1 | self.next(reader)?;
            }
            if size != 0 && number < 1 << (size - 1) {
                number -= (1 << size) - 1;
            }
            return Ok(number);
        }
        Err(JpegError::HuffmanDecode("Invalid lossless Huffman code".to_owned()))
    }

    /// The marker that has to be right after the data.
    fn marker(&mut self, reader: &mut Reader<'_>) -> Result<Marker, JpegError> {
        self.left = 0;
        if reader.read_u8()? != 0xff {
            return Err(JpegError::FormatStatic("Expected marker after lossless JPEG entropy"));
        }
        let mut byte = reader.read_u8()?;
        while byte == 0xff {
            byte = reader.read_u8()?;
        }
        match Marker::from_u8(byte) {
            Marker::Unknown(_) => {
                Err(JpegError::FormatStatic("Invalid marker after lossless JPEG entropy"))
            }
            marker => Ok(marker),
        }
    }
}

/// The samples of a component in this line and the one above.
#[derive(Default)]
struct Lines {
    above: Vec<u16>,
    current: Vec<u16>,
}

impl Lines {
    /// What the sample at `x` is expected to be, from those to the left and above.
    fn prediction(&self, x: usize, predictor: u8) -> i32 {
        let above = i32::from(self.above[x]);
        if x == 0 {
            return above;
        }
        let left = i32::from(self.current[x - 1]);
        let corner = i32::from(self.above[x - 1]);
        match predictor {
            1 => left,
            2 => above,
            3 => corner,
            4 => left + above - corner,
            5 => left + ((above - corner) >> 1),
            6 => above + ((left - corner) >> 1),
            _ => (left + above) >> 1,
        }
    }
}

impl JpegDecoder<'_> {
    pub(super) fn check_lossless(&self) -> Result<(), JpegError> {
        if self.sof == 11 {
            return Err(NO_ARITHMETIC);
        }
        let count = self.components.len();
        let is_whole =
            self.components.iter().all(|c| c.horizontal_sample == 1 && c.vertical_sample == 1);
        if self.precision != 8
            || !(count == 1 || (count == 3 && is_whole))
            || self.num_scans != count
        {
            return Err(ONLY_SIMPLE);
        }
        if self.dnl_image {
            return Err(JpegError::FormatStatic("Lossless JPEG with DNL is not supported"));
        }
        for component in &self.components {
            if component.quantization_table_number != 0 || component.ac_huff_table != 0 {
                return Err(JpegError::FormatStatic(
                    "Lossless JPEG requires zero quantization and AC table selectors",
                ));
            }
            match self.dc_huffman_tables.get(component.dc_huff_table) {
                Some(Some(_)) => {}
                Some(None) => return Err(NO_TABLE),
                None => {
                    return Err(JpegError::FormatStatic("Invalid lossless entropy table selector"));
                }
            }
        }
        if self.restart_interval % self.width != 0 {
            return Err(JpegError::FormatStatic(
                "Lossless JPEG restart interval must contain whole rows",
            ));
        }
        Ok(())
    }

    pub(super) fn decode_lossless(&mut self, pixels: &mut Vec<u8>) -> Result<(), JpegError> {
        let count = self.components.len();
        let rows_between = self.restart_interval / self.width;
        let mut lines: [Lines; 3] = Default::default();
        for lines in lines.iter_mut().take(count) {
            lines.above = vec![0; self.width];
            lines.current = vec![0; self.width];
        }
        let mut bits = Bits { byte: 0, left: 0 };
        let mut restarts = 0u8;
        for y in 0..self.height {
            let is_start = y == 0 || (rows_between != 0 && y % rows_between == 0);
            if is_start && y != 0 {
                if bits.marker(&mut self.stream)? != Marker::Rst(restarts) {
                    return Err(JpegError::FormatStatic(
                        "Incorrect lossless JPEG restart sequence",
                    ));
                }
                restarts = (restarts + 1) & 7;
            }
            self.decode_line(&mut bits, &mut lines, is_start)?;
            self.write_line(&lines, pixels)?;
            for lines in &mut lines {
                std::mem::swap(&mut lines.above, &mut lines.current);
            }
        }
        self.read_end(&mut bits)
    }

    fn decode_line(
        &mut self,
        bits: &mut Bits,
        lines: &mut [Lines; 3],
        is_start: bool,
    ) -> Result<(), JpegError> {
        for x in 0..self.width {
            for index in &self.z_order[..self.num_scans] {
                let table = self.components[*index].dc_huff_table;
                let Some(Some(table)) = self.dc_huffman_tables.get(table) else {
                    return Err(NO_TABLE);
                };
                let lines = &mut lines[*index];
                let prediction = match (is_start, x) {
                    (true, 0) => 1 << (7 - self.succ_low.min(7)),
                    (true, _) => i32::from(lines.current[x - 1]),
                    _ => lines.prediction(x, self.spec_start),
                };
                let difference = bits.difference(&mut self.stream, table)?;
                lines.current[x] = (prediction + difference) as u16;
            }
        }
        Ok(())
    }

    /// Makes pixels of a line, 16 of them at a time.
    fn write_line(&self, lines: &[Lines; 3], pixels: &mut Vec<u8>) -> Result<(), JpegError> {
        let count = self.out_colorspace.num_components();
        for start in (0..self.width).step_by(16) {
            let len = (self.width - start).min(16);
            let mut samples = [[0i16; 16]; 4];
            for (samples, lines) in samples.iter_mut().zip(lines).take(self.components.len()) {
                for (sample, value) in samples.iter_mut().zip(&lines.current[start..start + len]) {
                    *sample = i16::from((*value << self.succ_low) as u8);
                }
            }
            let end = pixels.len();
            pixels.resize(end + len * count, 0);
            let [a, b, c, d] = &samples;
            self.convert([a, b, c, d], &mut pixels[end..])?;
        }
        Ok(())
    }

    /// The end of the image has to be next, but may be missing with the end of the file.
    fn read_end(&mut self, bits: &mut Bits) -> Result<(), JpegError> {
        loop {
            match bits.marker(&mut self.stream) {
                Ok(Marker::Eoi) => return Ok(()),
                Ok(marker @ (Marker::App(_) | Marker::Com)) => self.parse_marker(marker)?,
                Ok(_) => {
                    return Err(JpegError::FormatStatic(
                        "Unexpected marker after lossless JPEG scan",
                    ));
                }
                Err(e) if e.is_end_of_data() => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}
