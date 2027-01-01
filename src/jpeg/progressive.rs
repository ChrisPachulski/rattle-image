//! Progressive images: scans that each add to the coefficients of the whole image.

use super::bits::BitStream;
use super::error::JpegError;
use super::huffman::HuffmanTable;
use super::idct::idct;
use super::marker::Marker;
use super::scan::{BROKEN, get_marker};
use super::{ColorSpace, JpegDecoder};
use crate::kernels;

const MAX_SCANS: usize = 100;

impl JpegDecoder<'_> {
    pub(super) fn decode_progressive(&mut self, pixels: &mut Vec<u8>) -> Result<(), JpegError> {
        self.setup_component_params()?;
        if self.input_colorspace == ColorSpace::Luma && self.is_interleaved {
            self.reset_params();
        }
        let (mut mcu_width, mut mcu_height) = (self.width.div_ceil(8), self.height.div_ceil(8));
        if self.is_interleaved {
            self.set_upsampling();
            mcu_width = self.mcu_x;
            mcu_height = self.mcu_y;
        }

        let mut planes: [Vec<i16>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let count = self.input_colorspace.num_components();
        for (component, plane) in self.components.iter().zip(planes.iter_mut()).take(count) {
            let blocks = component.vertical_sample * component.horizontal_sample;
            *plane = vec![0; mcu_width * mcu_height * blocks * 64];
        }

        let mut stream = BitStream::new(self.succ_low, self.spec_start, self.spec_end);
        // Whatever goes wrong in the data, what there is becomes the image.
        if self.decode_scan(&mut stream, &mut planes).is_ok() {
            let Some(marker) = stream.marker.take() else {
                return Err(JpegError::FormatStatic("Marker missing where expected"));
            };
            self.decode_later_scans(marker, &mut stream, &mut planes)?;
        }
        self.finish_progressive(&planes, pixels)
    }

    fn decode_later_scans(
        &mut self,
        mut marker: Marker,
        stream: &mut BitStream,
        planes: &mut [Vec<i16>; 4],
    ) -> Result<(), JpegError> {
        let mut seen_scans = 1;
        while marker != Marker::Eoi {
            let was_scan = marker == Marker::Sos;
            match marker {
                Marker::Sos => {
                    self.parse_sos()?;
                    stream.update_progressive_params(self.succ_low, self.spec_start, self.spec_end);
                    if self.decode_scan(stream, planes).is_err() {
                        break;
                    }
                }
                Marker::Rst(_) => self.handle_restart(stream),
                _ => self.parse_marker(marker)?,
            }
            match get_marker(&mut self.stream, stream) {
                Ok(next) => marker = next,
                Err(_) => break,
            }
            if was_scan {
                seen_scans += 1;
                if seen_scans > MAX_SCANS {
                    return Err(JpegError::Format(format!(
                        "Too many scans, exceeded limit of {}",
                        MAX_SCANS
                    )));
                }
                stream.reset();
            }
        }
        Ok(())
    }

    fn decode_scan(
        &mut self,
        stream: &mut BitStream,
        planes: &mut [Vec<i16>; 4],
    ) -> Result<(), JpegError> {
        stream.reset();
        for component in &mut self.components {
            component.dc_pred = 0;
        }
        self.todo = if self.restart_interval != 0 { self.restart_interval } else { usize::MAX };

        if self.num_scans > self.input_colorspace.num_components() {
            return Err(JpegError::FormatStatic("more scans than components"));
        }
        if self.num_scans == 1 {
            if self.spec_end != 0 && self.spec_start == 0 {
                return Err(JpegError::FormatStatic("Can't merge DC and AC corrupt jpeg"));
            }
            self.decode_plane_scan(stream, planes)
        } else {
            if self.spec_end != 0 {
                return Err(JpegError::FormatStatic("Can't merge dc and AC corrupt jpeg"));
            }
            self.decode_interleaved_scan(stream, planes)
        }
    }

    /// A scan of one component, which has only the blocks that are in the image.
    fn decode_plane_scan(
        &mut self,
        stream: &mut BitStream,
        planes: &mut [Vec<i16>; 4],
    ) -> Result<(), JpegError> {
        let k = self.z_order[0];
        let component = &self.components[k];
        let columns = (self.width * component.horizontal_sample).div_ceil(self.h_max * 8);
        let rows = (self.height * component.vertical_sample).div_ceil(self.v_max * 8);
        let stride = component.width_stride / 8;
        let is_first = self.succ_high == 0;
        for row in 0..rows {
            for column in 0..columns {
                if self.spec_start != 0 && is_first && stream.eob_run > 0 {
                    stream.eob_run -= 1;
                } else {
                    let start = 64 * (column + row * stride);
                    let Some(block) = planes[k].get_mut(start..start + 64) else {
                        return Err(JpegError::FormatStatic("Slice to Small"));
                    };
                    let component = &mut self.components[k];
                    if self.spec_start == 0 {
                        let table = table(&self.dc_huffman_tables, component.dc_huff_table & 3)?;
                        if is_first {
                            stream.decode_prog_dc_first(
                                &mut self.stream,
                                table,
                                &mut block[0],
                                &mut component.dc_pred,
                            )?;
                        } else {
                            stream.decode_prog_dc_refine(&mut self.stream, &mut block[0])?;
                        }
                    } else {
                        let table = table(&self.ac_huffman_tables, component.ac_huff_table)?;
                        if is_first {
                            stream.decode_mcu_ac_first(&mut self.stream, table, block)?;
                        } else {
                            stream.decode_mcu_ac_refine(&mut self.stream, table, block)?;
                        }
                    }
                }
                self.todo = self.todo.wrapping_sub(1);
                self.handle_restart_interval(stream)?;
            }
        }
        Ok(())
    }

    /// A scan of the DC coefficients of some components.
    fn decode_interleaved_scan(
        &mut self,
        stream: &mut BitStream,
        planes: &mut [Vec<i16>; 4],
    ) -> Result<(), JpegError> {
        for k in &self.z_order[..self.num_scans] {
            table(&self.dc_huffman_tables, self.components[*k].dc_huff_table)?;
        }
        for row in 0..self.mcu_y {
            for column in 0..self.mcu_x {
                for i in 0..self.num_scans {
                    let k = self.z_order[i];
                    let component = &mut self.components[k];
                    let table = table(&self.dc_huffman_tables, component.dc_huff_table)?;
                    for v in 0..component.vertical_sample {
                        for h in 0..component.horizontal_sample {
                            let x = column * component.horizontal_sample + h;
                            let y = row * component.vertical_sample + v;
                            let position = 64 * (x + y * component.width_stride / 8);
                            let Some(coefficient) = planes[k].get_mut(position) else {
                                return Err(JpegError::FormatStatic("Invalid image"));
                            };
                            if self.succ_high == 0 {
                                stream.decode_prog_dc_first(
                                    &mut self.stream,
                                    table,
                                    coefficient,
                                    &mut component.dc_pred,
                                )?;
                            } else {
                                stream.decode_prog_dc_refine(&mut self.stream, coefficient)?;
                            }
                        }
                    }
                }
                self.todo = self.todo.wrapping_sub(1);
                self.handle_restart_interval(stream)?;
            }
        }
        Ok(())
    }

    /// Makes pixels of the coefficients, one row of MCUs at a time.
    fn finish_progressive(
        &mut self,
        planes: &[Vec<i16>; 4],
        pixels: &mut Vec<u8>,
    ) -> Result<(), JpegError> {
        let mcu_height = if self.is_interleaved { self.mcu_y } else { self.height.div_ceil(8) };
        let padded_width = self.padded_width();
        let scratch = self.components[0].width_stride;
        self.set_needed();
        for component in &mut self.components {
            if component.needed {
                component.raw_coeff =
                    vec![0; component.width_stride * component.vertical_sample * 8];
            }
        }

        for row in 0..mcu_height {
            for (component, plane) in self.components.iter_mut().zip(planes.iter()) {
                if !component.needed {
                    continue;
                }
                let step = plane.len() / mcu_height;
                let plane = &plane[row * step..(row + 1) * step];
                let stride = component.width_stride;
                for v in 0..component.vertical_sample {
                    let (start, end) = (v * 8 * stride, (v + 1) * 8 * stride);
                    let Some(coefficients) = plane.get(start..end) else {
                        return Err(BROKEN);
                    };
                    let Some(out) = component.raw_coeff.get_mut(start..end) else {
                        return Err(BROKEN);
                    };
                    block_row(coefficients, &component.quantization_table, out, stride);
                }
            }
            self.post_process(pixels, row, mcu_height, padded_width, scratch)?;
        }
        Ok(())
    }
}

/// Makes 8 lines of samples, which are as long as `stride` and a multiple of 8, of blocks that are next to
/// each other.
fn block_row(coefficients: &[i16], table: &[i32; 64], out: &mut [i16], stride: usize) {
    if kernels::has_avx2() {
        kernels::jpeg_block_row(coefficients, table, out, stride);
        return;
    }
    for (column, coefficients) in coefficients.chunks_exact(64).enumerate() {
        let mut block = [0i32; 64];
        dequantize(&mut block, coefficients, table);
        idct(&mut block, &mut out[column * 8..], stride);
    }
}

/// The products always fit, since both factors have 16 bits.
fn dequantize(block: &mut [i32; 64], coefficients: &[i16], table: &[i32; 64]) {
    for ((out, coefficient), step) in block.iter_mut().zip(coefficients).zip(table) {
        *out = i32::from(*coefficient).wrapping_mul(*step);
    }
}

fn table(
    tables: &[Option<Box<HuffmanTable>>; 4],
    index: usize,
) -> Result<&HuffmanTable, JpegError> {
    match tables.get(index) {
        Some(Some(table)) => Ok(table),
        _ => Err(JpegError::FormatStatic("No huffman table for component")),
    }
}
