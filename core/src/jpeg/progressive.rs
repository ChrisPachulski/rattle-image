//! Progressive images: scans that each add to the coefficients of the whole image.

use super::between::{MAX_SCANS, get_marker, too_many_scans};
use super::bits::BitStream;
use super::error::JpegError;
use super::idct::{write_any_block, write_block};
use super::marker::Marker;
use super::row::{BROKEN, find_table};
use super::smoothing::{Smoothing, can_smooth};
use super::{ColorSpace, JpegDecoder};

/// The coefficients of a component.
#[derive(Default)]
struct Plane {
    blocks: Vec<i16>,
    /// For each block, a bit for each AC coefficient that is not zero, in zigzag order.
    nonzero: Vec<u64>,
}

impl Plane {
    fn block(&mut self, at: usize) -> Result<(&mut [i16; 64], &mut u64), JpegError> {
        const TOO_SMALL: JpegError = JpegError::FormatStatic("Slice to Small");
        let Some(block) = self.blocks.get_mut(at * 64..at * 64 + 64) else {
            return Err(TOO_SMALL);
        };
        match (block.try_into(), self.nonzero.get_mut(at)) {
            (Ok(block), Some(nonzero)) => Ok((block, nonzero)),
            _ => Err(TOO_SMALL),
        }
    }
}

impl JpegDecoder<'_> {
    pub(super) fn decode_progressive(&mut self, pixels: &mut Vec<u8>) -> Result<(), JpegError> {
        self.setup_component_params();
        if self.is_interleaved {
            if self.input_colorspace == ColorSpace::Luma {
                self.reset_params();
            } else {
                self.set_upsampling();
            }
        }
        let mut planes: [Plane; 4] = Default::default();
        for (component, plane) in self.components.iter().zip(planes.iter_mut()) {
            let blocks = component.width_stride / 8 * component.vertical_sample * self.mcu_y;
            plane.blocks = vec![0; blocks * 64];
            plane.nonzero = vec![0; blocks];
        }
        // The last row of MCUs that the last scan had data for, and whether it was the first.
        let mut good = Good { row: 0, is_first_scan: true };
        self.decode_all_scans(&mut planes, &mut good)?;
        self.finish_progressive(&planes, &good, pixels)
    }

    /// Whatever goes wrong in the data, what there is becomes the image.
    fn decode_all_scans(
        &mut self,
        planes: &mut [Plane; 4],
        good: &mut Good,
    ) -> Result<(), JpegError> {
        let mut stream = BitStream::progressive();
        let mut scans = 0;
        let mut marker = Marker::Sos;
        while marker != Marker::Eoi {
            match marker {
                Marker::Sos => {
                    // The headers end with the first one.
                    if scans > 0 && self.parse_sos().is_err() {
                        break;
                    }
                    self.latch_quantization_tables()?;
                    let is_whole = self.decode_scan(&mut stream, planes, good).is_ok();
                    self.count_bits(good);
                    if !is_whole || stream.overread_by > 0 {
                        break;
                    }
                    scans += 1;
                    if scans > MAX_SCANS {
                        return Err(too_many_scans());
                    }
                }
                Marker::Rst(_) => self.handle_restart(&mut stream),
                _ => {
                    if self.parse_marker(marker).is_err() {
                        break;
                    }
                }
            }
            let Ok(next) = get_marker(&mut self.stream, &mut stream) else {
                break;
            };
            if marker == Marker::Sos && scans > 1 {
                stream.reset();
            }
            marker = next;
        }
        Ok(())
    }

    /// Notes which bits of the coefficients are there now.
    fn count_bits(&mut self, good: &mut Good) {
        good.is_first_scan =
            self.components.iter().all(|c| c.last_bits.iter().all(|bits| *bits == -1));
        let (start, end) = (usize::from(self.spec_start), usize::from(self.spec_end));
        for index in &self.z_order[..self.num_scans] {
            let component = &mut self.components[*index];
            if good.is_first_scan {
                component.bits_before = [0; 10];
            } else {
                component.bits_before.copy_from_slice(&component.last_bits[..10]);
            }
            if let Some(bits) = component.last_bits.get_mut(start..=end) {
                bits.fill(self.succ_low as i8);
            }
        }
    }

    fn decode_scan(
        &mut self,
        stream: &mut BitStream,
        planes: &mut [Plane; 4],
        good: &mut Good,
    ) -> Result<(), JpegError> {
        good.row = 0;
        stream.reset();
        stream.successive_low_mask = 1i16 << self.succ_low;
        stream.spec_start = self.spec_start;
        stream.spec_end = self.spec_end;
        for component in &mut self.components {
            component.dc_pred = 0;
        }
        self.todo = if self.restart_interval != 0 { self.restart_interval } else { usize::MAX };

        if self.spec_end != 0 && (self.spec_start == 0 || self.num_scans > 1) {
            return Err(JpegError::FormatStatic("Can't merge DC and AC corrupt jpeg"));
        }
        if self.num_scans > 1 {
            self.decode_interleaved_scan(stream, planes, good)
        } else if self.spec_start == 0 {
            self.decode_dc_scan(stream, planes, good)
        } else {
            self.decode_ac_scan(stream, planes, good)
        }
    }

    /// How many blocks a scan of only this component has, across and down: just those in the image.
    fn size_in_blocks(&self, index: usize) -> (usize, usize) {
        let component = &self.components[index];
        (
            (self.width * component.horizontal_sample).div_ceil(self.h_max * 8),
            (self.height * component.vertical_sample).div_ceil(self.v_max * 8),
        )
    }

    fn count_mcu(&mut self, stream: &mut BitStream) -> Result<(), JpegError> {
        self.todo = self.todo.wrapping_sub(1);
        if self.todo == 0 {
            self.handle_restart_interval(stream)?;
        }
        Ok(())
    }

    /// A scan of the DC coefficients of one component.
    fn decode_dc_scan(
        &mut self,
        stream: &mut BitStream,
        planes: &mut [Plane; 4],
        good: &mut Good,
    ) -> Result<(), JpegError> {
        let k = self.z_order[0];
        let (columns, rows) = self.size_in_blocks(k);
        let stride = self.components[k].width_stride / 8;
        for row in 0..rows {
            if has_input(stream) {
                good.row = row / self.components[k].vertical_sample;
            }
            for column in 0..columns {
                if self.succ_high == 0 && !has_input(stream) {
                    return Ok(());
                }
                self.decode_dc(stream, k, &mut planes[k], column + row * stride)?;
                self.count_mcu(stream)?;
            }
        }
        Ok(())
    }

    /// A scan of the DC coefficients of some components.
    fn decode_interleaved_scan(
        &mut self,
        stream: &mut BitStream,
        planes: &mut [Plane; 4],
        good: &mut Good,
    ) -> Result<(), JpegError> {
        for k in &self.z_order[..self.num_scans] {
            find_table(&self.dc_huffman_tables, self.components[*k].dc_huff_table, "DC")?;
        }
        for row in 0..self.mcu_y {
            if has_input(stream) {
                good.row = row;
            }
            for column in 0..self.mcu_x {
                for i in 0..self.num_scans {
                    let k = self.z_order[i];
                    let component = &self.components[k];
                    let (across, down) = (component.horizontal_sample, component.vertical_sample);
                    let stride = component.width_stride / 8;
                    for v in 0..down {
                        for h in 0..across {
                            let at = (row * down + v) * stride + column * across + h;
                            self.decode_dc(stream, k, &mut planes[k], at)?;
                        }
                    }
                }
                self.count_mcu(stream)?;
            }
        }
        Ok(())
    }

    fn decode_dc(
        &mut self,
        stream: &mut BitStream,
        index: usize,
        plane: &mut Plane,
        at: usize,
    ) -> Result<(), JpegError> {
        let (block, _) = plane.block(at)?;
        if self.succ_high != 0 {
            return stream.decode_dc_refine(&mut self.stream, &mut block[0]);
        }
        let component = &mut self.components[index];
        // Only the number in a scan of one component can be larger.
        let table = find_table(&self.dc_huffman_tables, component.dc_huff_table % 4, "DC")?;
        stream.decode_dc_first(&mut self.stream, table, &mut block[0], &mut component.dc_pred)
    }

    fn decode_ac_scan(
        &mut self,
        stream: &mut BitStream,
        planes: &mut [Plane; 4],
        good: &mut Good,
    ) -> Result<(), JpegError> {
        let k = self.z_order[0];
        let (columns, rows) = self.size_in_blocks(k);
        let component = &self.components[k];
        let (stride, down) = (component.width_stride / 8, component.vertical_sample);
        let table = component.ac_huff_table;
        for row in 0..rows {
            if has_input(stream) {
                good.row = row / down;
            }
            for column in 0..columns {
                if self.succ_high == 0 && stream.eob_run > 0 {
                    stream.eob_run -= 1;
                } else {
                    let (block, nonzero) = planes[k].block(column + row * stride)?;
                    let table = find_table(&self.ac_huffman_tables, table, "AC")?;
                    if self.succ_high == 0 {
                        stream.decode_ac_first(&mut self.stream, table, block, nonzero)?;
                    } else {
                        stream.decode_ac_refine(&mut self.stream, table, block, nonzero)?;
                    }
                }
                self.count_mcu(stream)?;
            }
        }
        Ok(())
    }

    /// Makes pixels of the coefficients, one row of MCUs at a time.
    fn finish_progressive(
        &mut self,
        planes: &[Plane; 4],
        good: &Good,
        pixels: &mut Vec<u8>,
    ) -> Result<(), JpegError> {
        let smooths = can_smooth(&self.components);
        for component in &mut self.components {
            component.raw_coeff = vec![0; component.width_stride * component.vertical_sample * 8];
        }
        for row in 0..self.mcu_y {
            for index in 0..self.components.len() {
                let plane = &planes[index];
                let (width, height) = self.size_in_blocks(index);
                let component = &mut self.components[index];
                let stride = component.width_stride;
                let down = component.vertical_sample;
                let smoothing = if smooths {
                    Some(Smoothing {
                        blocks: &plane.blocks,
                        stride: stride / 8,
                        width,
                        height,
                        vertical_sample: down,
                        mcu_rows: self.mcu_y,
                        bits: match (row > good.row, good.is_first_scan) {
                            (true, true) => [-1; 10],
                            (true, false) => component.bits_before,
                            _ => {
                                let mut bits = [0i8; 10];
                                bits.copy_from_slice(&component.last_bits[..10]);
                                bits
                            }
                        },
                        steps: &component.quantization_table,
                    })
                } else {
                    None
                };
                for (v, out) in component.raw_coeff.chunks_exact_mut(stride * 8).enumerate() {
                    let line = row * down + v;
                    let start = line * (stride / 8);
                    for column in 0..stride / 8 {
                        let at = start + column;
                        let Some(block) = plane.blocks.get(at * 64..at * 64 + 64) else {
                            return Err(BROKEN);
                        };
                        let out = &mut out[column * 8..];
                        let steps = &component.quantization_table;
                        if smoothing.is_none() && plane.nonzero[at] == 0 {
                            let mut flat = [0i32; 64];
                            flat[0] = i32::from(block[0]).wrapping_mul(steps[0]);
                            write_block(&flat, 1, out, stride);
                            continue;
                        }
                        let mut block = dequantized(block, steps);
                        if let Some(smoothing) = &smoothing {
                            smoothing.apply(column, line, &mut block);
                        }
                        write_any_block(&block, out, stride);
                    }
                }
            }
            self.post_process(pixels, row, self.mcu_y)?;
        }
        Ok(())
    }
}

struct Good {
    row: usize,
    is_first_scan: bool,
}

/// Whether there are bits left that are not for bytes past the end of the file.
fn has_input(stream: &BitStream) -> bool {
    usize::from(stream.bits_left) >= stream.overread_by.saturating_mul(8)
}

/// The products always fit, since both factors have 16 bits.
fn dequantized(coefficients: &[i16], steps: &[i32; 64]) -> [i32; 64] {
    let mut block = [0i32; 64];
    for ((out, coefficient), step) in block.iter_mut().zip(coefficients).zip(steps) {
        *out = i32::from(*coefficient).wrapping_mul(*step);
    }
    block
}
