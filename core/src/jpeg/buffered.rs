//! Baseline images with several scans, whose coefficients wait until all components are there.

use super::JpegDecoder;
use super::between::{After, MAX_SCANS, get_marker, too_many_scans};
use super::bits::BitStream;
use super::error::JpegError;
use super::idct::write_any_block;
use super::marker::Marker;
use super::row::{BROKEN, Next, Planes};

/// How a scan of several ended.
enum End {
    Scan,
    /// Nothing more is read.
    Extra,
    Image,
}

impl JpegDecoder<'_> {
    pub(super) fn decode_scans(
        &mut self,
        stream: &mut BitStream,
        pixels: &mut Vec<u8>,
    ) -> Result<(), JpegError> {
        let mut planes: Planes = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for (component, plane) in self.components.iter().zip(planes.iter_mut()) {
            let lines = component.vertical_sample * self.mcu_y * 8;
            *plane = vec![0; component.width_stride * lines];
        }
        let mut seen = [false; 4];
        let mut scans = 0;
        let end = loop {
            scans += 1;
            if scans > MAX_SCANS {
                return Err(too_many_scans());
            }
            self.check_tables()?;
            self.latch_quantization_tables()?;
            match self.decode_plane_scan(stream, &mut planes, &mut seen)? {
                End::Scan => {}
                end => break end,
            }
        };
        self.finish_scans(&planes, pixels)?;
        if let End::Extra = end {
            return Ok(());
        }
        self.read_up_to_end(stream, self.is_complete(&seen))
    }

    fn is_complete(&self, seen: &[bool; 4]) -> bool {
        seen.iter().take(self.components.len()).all(|seen| *seen)
    }

    fn decode_plane_scan(
        &mut self,
        stream: &mut BitStream,
        planes: &mut Planes,
        seen: &mut [bool; 4],
    ) -> Result<End, JpegError> {
        let mcu_width = self.mcu_x;
        let mut rows = self.mcu_y;
        if self.num_scans == 1 {
            let lines = self.height * self.components[self.z_order[0]].vertical_sample;
            rows = lines.div_ceil(self.v_max * 8);
        }
        let order = self.z_order;
        let order = &order[..self.num_scans];
        for row in 0..rows {
            if stream.is_past_end() {
                return Ok(End::Image);
            }
            let is_last = row + 1 == rows;
            let next = match self.decode_plane_row(row, mcu_width, is_last, stream, planes) {
                Ok(next) => next,
                Err(e) if e.is_end_of_data() => return Ok(End::Image),
                Err(e) => return Err(e),
            };
            if let Next::DnlFound(height) = next {
                self.check_dnl_rows(height, row + 1, false)?;
            }
            if stream.is_past_end() {
                return Ok(End::Image);
            }
            if is_last || !matches!(next, Next::Row | Next::Stop) {
                for index in order {
                    seen[*index] = true;
                }
            }
            match next {
                Next::Row => {}
                Next::AnotherScan => {
                    self.check_no_dnl()?;
                    return self.start_scan(stream, seen);
                }
                Next::Segment(marker) => {
                    match self.find_next_scan(marker, stream, self.is_complete(seen))? {
                        After::Scan => {
                            self.check_no_dnl()?;
                            return Ok(End::Scan);
                        }
                        After::ExtraScan => return Ok(End::Extra),
                        After::End => break,
                    }
                }
                Next::Stop | Next::DnlFound(_) => return Ok(End::Image),
            }
        }
        if stream.seen_eoi {
            return Ok(End::Image);
        }
        match get_marker(&mut self.stream, stream) {
            Err(_) => Ok(End::Image),
            Ok(Marker::Eoi) => {
                stream.seen_eoi = true;
                Ok(End::Image)
            }
            Ok(Marker::Sos) => self.start_scan(stream, seen),
            Ok(marker) => match self.find_next_scan(marker, stream, self.is_complete(seen))? {
                After::Scan => Ok(End::Scan),
                _ => Ok(End::Image),
            },
        }
    }

    /// Reads the header of the next scan, unless all components are there.
    fn start_scan(&mut self, stream: &mut BitStream, seen: &[bool; 4]) -> Result<End, JpegError> {
        if self.is_complete(seen) {
            return Ok(End::Extra);
        }
        match self.parse_sos() {
            Err(e) if e.is_end_of_data() => Ok(End::Image),
            Err(e) => Err(e),
            Ok(()) => {
                stream.reset();
                Ok(End::Scan)
            }
        }
    }

    /// Makes pixels of the coefficients, one row of MCUs at a time.
    fn finish_scans(&mut self, planes: &Planes, pixels: &mut Vec<u8>) -> Result<(), JpegError> {
        for row in 0..self.mcu_y {
            for (component, plane) in self.components.iter_mut().zip(planes.iter()) {
                let stride = component.width_stride;
                let down = component.vertical_sample;
                for (v, out) in component.raw_coeff.chunks_exact_mut(stride * 8).enumerate() {
                    let start = (row * down + v) * stride * 8;
                    let Some(blocks) = plane.get(start..start + stride * 8) else {
                        return Err(BROKEN);
                    };
                    let mut block = [0i32; 64];
                    for (column, coefficients) in blocks.chunks_exact(64).enumerate() {
                        block.copy_from_slice(coefficients);
                        write_any_block(&block, &mut out[column * 8..], stride);
                    }
                }
            }
            self.post_process(pixels, row, self.mcu_y)?;
        }
        Ok(())
    }
}
