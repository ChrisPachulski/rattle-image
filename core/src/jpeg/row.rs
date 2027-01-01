//! Rows of MCUs of baseline images.

use super::bits::BitStream;
use super::components::Component;
use super::error::JpegError;
use super::huffman::HuffmanTable;
use super::idct::write_block;
use super::marker::Marker;
use super::{JpegDecoder, dnl};

/// For geometry that no image has.
pub(super) const BROKEN: JpegError = JpegError::FormatStatic("Invalid baseline block geometry");

/// What to do after a row of MCUs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Next {
    Row,
    AnotherScan,
    Segment(Marker),
    /// The data is damaged, and what comes after it is not used.
    Stop,
    /// It was the last row of an image that is this high.
    DnlFound(usize),
}

/// The blocks of samples of a whole image, not yet transformed, by component.
pub(super) type Planes = [Vec<i32>; 4];

impl JpegDecoder<'_> {
    /// Decodes a row of MCUs that have blocks of all components.
    pub(super) fn decode_row(
        &mut self,
        row: usize,
        mcu_width: usize,
        is_last: bool,
        stream: &mut BitStream,
    ) -> Result<Next, JpegError> {
        for column in 0..mcu_width {
            stream.begin_mcu();
            if !self.dnl_image && stream.is_rest_missing() {
                self.clear_from(column);
                break;
            }
            for k in 0..self.num_scans {
                let component = &mut self.components[self.z_order[k]];
                let (dc, ac) = tables(&self.dc_huffman_tables, &self.ac_huffman_tables, component)?;
                let stride = component.width_stride;
                for v in 0..component.vertical_sample {
                    for h in 0..component.horizontal_sample {
                        let mut block = [0i32; 64];
                        let result = stream.decode_block(
                            &mut self.stream,
                            dc,
                            ac,
                            &component.quantization_table,
                            &mut block,
                            &mut component.dc_pred,
                        );
                        let len = match result {
                            Ok(len) => len,
                            Err(e) => return self.after_damage(e, stream),
                        };
                        let at = stride * v * 8 + (column * component.horizontal_sample + h) * 8;
                        let Some(out) = component.raw_coeff.get_mut(at..) else {
                            return Err(BROKEN);
                        };
                        write_block(&block, len, out, stride);
                    }
                }
            }
            if self.finish_mcu(stream, column + 1 == mcu_width)? {
                break;
            }
        }
        self.after_row(stream, row, is_last)
    }

    /// Makes the rest of a row of MCUs grey.
    fn clear_from(&mut self, column: usize) {
        for component in &mut self.components {
            let start = column * component.horizontal_sample * 8;
            for line in component.raw_coeff.chunks_exact_mut(component.width_stride) {
                line[start..].fill(128);
            }
        }
    }

    /// Decodes a row of blocks of one component, or of MCUs of a few. They go over those of earlier scans,
    /// of which coefficients stay that are not in this one.
    pub(super) fn decode_plane_row(
        &mut self,
        row: usize,
        mcu_width: usize,
        is_last: bool,
        stream: &mut BitStream,
        planes: &mut Planes,
    ) -> Result<Next, JpegError> {
        let is_single = self.num_scans == 1;
        let columns = if is_single {
            let component = &self.components[self.z_order[0]];
            (self.width * component.horizontal_sample).div_ceil(self.h_max * 8)
        } else {
            mcu_width
        };
        for column in 0..columns {
            stream.begin_mcu();
            for k in 0..self.num_scans {
                let index = self.z_order[k];
                let component = &mut self.components[index];
                let (dc, ac) = tables(&self.dc_huffman_tables, &self.ac_huffman_tables, component)?;
                let (across, down) = match is_single {
                    true => (1, 1),
                    false => (component.horizontal_sample, component.vertical_sample),
                };
                for v in 0..down {
                    for h in 0..across {
                        let line = (row * down + v) * (component.width_stride / 8);
                        let at = (line + column * across + h) * 64;
                        let Some(place) = planes[index].get_mut(at..at + 64) else {
                            return Err(BROKEN);
                        };
                        let mut block = [0i32; 64];
                        block.copy_from_slice(place);
                        let result = stream.decode_block(
                            &mut self.stream,
                            dc,
                            ac,
                            &component.quantization_table,
                            &mut block,
                            &mut component.dc_pred,
                        );
                        if let Err(e) = result {
                            return self.after_damage(e, stream);
                        }
                        place.copy_from_slice(&block);
                    }
                }
            }
            if self.finish_mcu(stream, column + 1 >= mcu_width)? {
                break;
            }
        }
        self.after_row(stream, row, is_last)
    }

    fn after_damage(&self, e: JpegError, stream: &BitStream) -> Result<Next, JpegError> {
        self.check_pending_dnl(stream)?;
        if e.is_end_of_data() {
            return Err(e);
        }
        if self.stream.eof() { Err(JpegError::ExhaustedData) } else { Ok(Next::Stop) }
    }

    /// Counts an MCU. True means that the data has ended.
    fn finish_mcu(
        &mut self,
        stream: &mut BitStream,
        is_last_column: bool,
    ) -> Result<bool, JpegError> {
        self.check_pending_dnl(stream)?;
        self.todo = self.todo.wrapping_sub(1);
        if self.todo == 0 {
            if self.handle_restart_interval(stream)? || stream.marker != Some(Marker::Dnl) {
                return Ok(false);
            }
        } else if stream.marker != Some(Marker::Dnl) || stream.bits_left != 0 {
            return Ok(false);
        }
        if is_last_column {
            return Ok(true);
        }
        Err(JpegError::FormatStatic("DNL marker found before the end of an MCU row"))
    }

    /// Looks at the marker that the data stopped at, if any. Only restarts belong there, but others
    /// are in some files.
    fn after_row(
        &mut self,
        stream: &mut BitStream,
        row: usize,
        is_last: bool,
    ) -> Result<Next, JpegError> {
        if let Some((height, _)) = self.pending_dnl {
            return self.check_last_row(stream, row, height);
        }
        let Some(marker) = stream.marker else {
            return Ok(Next::Row);
        };
        if marker == Marker::Dnl && self.dnl_image {
            return self.dnl_after_row(stream, row);
        }
        let ends_scan = marker == Marker::Sos || marker.is_between_scans();
        if !is_last && (ends_scan || marker == Marker::Eoi) {
            return Ok(Next::Row);
        }
        match marker {
            Marker::Eoi => {
                stream.marker = None;
                // Another image may follow, which is not part of this one.
                stream.seen_eoi = true;
                Ok(Next::Row)
            }
            Marker::Rst(_) => {
                if self.todo == 0 {
                    self.handle_restart(stream);
                }
                Ok(Next::Row)
            }
            Marker::Sos => {
                stream.marker = None;
                Ok(Next::AnotherScan)
            }
            _ if ends_scan => {
                stream.marker = None;
                Ok(Next::Segment(marker))
            }
            Marker::Dnl => {
                stream.marker = None;
                let length = self.stream.read_u16()?;
                self.stream.skip(usize::from(length.saturating_sub(2)));
                stream.reset();
                Ok(Next::Stop)
            }
            _ => {
                self.parse_marker(marker)?;
                stream.reset();
                Ok(Next::Stop)
            }
        }
    }

    /// Before each scan: whether it has its Huffman tables.
    pub(super) fn check_tables(&self) -> Result<(), JpegError> {
        for index in &self.z_order[..self.num_scans] {
            let component = &self.components[*index];
            find_table(&self.dc_huffman_tables, component.dc_huff_table, "DC")?;
            find_table(&self.ac_huffman_tables, component.ac_huff_table, "AC")?;
        }
        Ok(())
    }

    /// The height is unknown, and there will be no more data that could say it.
    pub(super) fn has_lost_height(&self, stream: &BitStream) -> bool {
        self.expects_dnl && stream.is_rest_missing()
    }

    /// Keeps what was decoded so far, and makes the rest grey.
    pub(super) fn stop_early(
        &mut self,
        pixels: &mut Vec<u8>,
        is_behind: bool,
    ) -> Result<(), JpegError> {
        if self.expects_dnl {
            return Err(dnl::NO_HEIGHT);
        }
        if is_behind {
            self.write_held_lines(pixels)?;
        }
        pixels.resize(self.output_len(), 128);
        Ok(())
    }
}

pub(super) fn find_table<'t>(
    tables: &'t [Option<Box<HuffmanTable>>; 4],
    index: usize,
    kind: &str,
) -> Result<&'t HuffmanTable, JpegError> {
    match tables.get(index) {
        Some(Some(table)) => Ok(table),
        Some(None) => Err(JpegError::Format(format!(
            "{} Huffman table at index {} not initialized",
            kind, index
        ))),
        None => {
            Err(JpegError::Format(format!("No huffman table for {} component: {}", kind, index)))
        }
    }
}

fn tables<'t>(
    dc: &'t [Option<Box<HuffmanTable>>; 4],
    ac: &'t [Option<Box<HuffmanTable>>; 4],
    component: &Component,
) -> Result<(&'t HuffmanTable, &'t HuffmanTable), JpegError> {
    let dc = find_table(dc, component.dc_huff_table, "DC")?;
    Ok((dc, find_table(ac, component.ac_huff_table, "AC")?))
}
