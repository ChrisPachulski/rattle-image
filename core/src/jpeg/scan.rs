//! Baseline images whose only scan has all components. Each row of MCUs becomes pixels at once.

use super::between::After;
use super::bits::BitStream;
use super::error::JpegError;
use super::row::Next;
use super::{ColorSpace, JpegDecoder};

impl JpegDecoder<'_> {
    pub(super) fn decode_baseline(&mut self, pixels: &mut Vec<u8>) -> Result<(), JpegError> {
        self.setup_component_params();
        if self.is_interleaved {
            self.set_upsampling();
            if self.input_colorspace == ColorSpace::Luma {
                self.reset_params();
            }
        }
        for component in &mut self.components {
            component.raw_coeff = vec![0; component.width_stride * component.vertical_sample * 8];
        }
        let mut stream = BitStream::baseline();
        if self.num_scans == self.components.len() {
            return self.decode_only_scan(&mut stream, pixels);
        }
        if self.expects_dnl {
            return Err(JpegError::FormatStatic(
                "baseline multi-scan JPEG with DNL is not supported",
            ));
        }
        self.decode_scans(&mut stream, pixels)
    }

    fn decode_only_scan(
        &mut self,
        stream: &mut BitStream,
        pixels: &mut Vec<u8>,
    ) -> Result<(), JpegError> {
        self.check_tables()?;
        self.latch_quantization_tables()?;
        let (mcu_width, mcu_height) = (self.mcu_x, self.mcu_y);
        // Whether the last lines are still held, because they need those below them.
        let mut is_behind = false;
        let mut decoded = 0;
        for row in 0..mcu_height {
            if stream.is_past_end() {
                return self.stop_early(pixels, is_behind);
            }
            let next = match self.decode_row(row, mcu_width, row + 1 == mcu_height, stream) {
                Ok(next) => next,
                Err(e) if e.is_end_of_data() => {
                    // It is not known which MCUs are from zeroes past the end, so then none is used.
                    if !stream.is_past_end() {
                        self.post_process(pixels, row, mcu_height)?;
                        is_behind = row + 1 < mcu_height;
                    }
                    return self.stop_early(pixels, is_behind);
                }
                Err(e) => return Err(e),
            };
            decoded = row + 1;
            let mut height = mcu_height;
            if let Next::DnlFound(lines) = next {
                self.check_dnl_rows(lines, decoded, true)?;
                height = decoded;
            }
            if stream.is_past_end() {
                return self.stop_early(pixels, is_behind);
            }
            self.post_process(pixels, row, height)?;
            is_behind = row + 1 < height;
            match next {
                Next::Row if self.has_lost_height(stream) => {
                    // Without data every further row is the same, up to the largest height.
                    decoded = mcu_height;
                    stream.marker = None;
                    stream.seen_eoi = true;
                    break;
                }
                Next::Row
                    if !self.is_interleaved && !self.dnl_image && stream.is_rest_missing() =>
                {
                    return self.fill_neutral(pixels);
                }
                Next::Row => {}
                Next::AnotherScan => return self.check_no_dnl(),
                Next::Segment(marker) => match self.find_next_scan(marker, stream, true)? {
                    After::End => break,
                    _ => return Ok(()),
                },
                Next::Stop => return self.stop_early(pixels, is_behind),
                Next::DnlFound(_) => break,
            }
        }
        if self.expects_dnl {
            self.find_dnl(stream, decoded)?;
            self.fill_neutral(pixels)?;
        }
        self.read_up_to_end(stream, true)
    }
}
