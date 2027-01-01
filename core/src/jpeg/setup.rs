//! What has to be known of the components before any of them is decoded.

use super::JpegDecoder;
use super::components::SampleRatio;
use super::error::JpegError;
use super::huffman::{HuffmanTable, Symbols};
use super::tables::{STANDARD_AC, STANDARD_DC};

impl JpegDecoder<'_> {
    pub(super) fn setup_component_params(&mut self) {
        for component in &self.components {
            self.h_max = self.h_max.max(component.horizontal_sample);
            self.v_max = self.v_max.max(component.vertical_sample);
        }
        self.is_interleaved = self.h_max != 1 || self.v_max != 1;
        self.mcu_x = self.width.div_ceil(self.h_max * 8);
        self.mcu_y = self.possible_height().div_ceil(self.v_max * 8);
        for component in &mut self.components {
            component.width_stride = component.horizontal_sample * self.mcu_x * 8;
        }

        // For images like (2 2), (2 1), (2 1).
        let first = &self.components[0];
        if first.horizontal_sample == 2 || first.vertical_sample == 2 {
            for component in &mut self.components[1..] {
                if component.horizontal_sample != 1 || component.vertical_sample != 1 {
                    component.upsample_factor = 2;
                }
            }
        }

        // Single pictures of films leave out the tables too, and do not always say that they are ones.
        if self.is_mjpeg || matches!(self.sof, 0 | 1) {
            fill_default_tables(&mut self.dc_huffman_tables, &mut self.ac_huffman_tables);
        }
    }

    /// Before each scan: gives its components their quantization tables, which later ones with the same
    /// number do not change.
    pub(super) fn latch_quantization_tables(&mut self) -> Result<(), JpegError> {
        for index in &self.z_order[..self.num_scans] {
            let component = &mut self.components[*index];
            if component.has_quantization_table {
                continue;
            }
            let Some(table) = &self.qt_tables[component.quantization_table_number] else {
                return Err(JpegError::DqtError(format!(
                    "No quantization table for component {}",
                    ["Y", "Cb", "Cr", "Q"][*index]
                )));
            };
            component.quantization_table = *table;
            component.has_quantization_table = true;
        }
        Ok(())
    }

    pub(super) fn set_upsampling(&mut self) {
        for component in &mut self.components {
            let across = self.h_max / component.horizontal_sample;
            let down = self.v_max / component.vertical_sample;
            let width = (self.width * component.horizontal_sample).div_ceil(self.h_max);
            // Blending with the neighbours on both sides takes three samples.
            component.sample_ratio = match SampleRatio::new(across, down) {
                SampleRatio::H | SampleRatio::HV if width < 3 => SampleRatio::Generic(across, down),
                ratio => ratio,
            };
            component.setup_upsample_scanline();
        }
    }

    /// There are grey images whose only component says that it is subsampled. It is not.
    pub(super) fn reset_params(&mut self) {
        self.h_max = 1;
        self.v_max = 1;
        self.sample_ratio = SampleRatio::None;
        self.is_interleaved = false;
        self.mcu_x = self.width.div_ceil(8);
        self.mcu_y = self.possible_height().div_ceil(8);
        self.components[0].vertical_sample = 1;
        self.components[0].width_stride = self.mcu_x * 8;
        self.components[0].horizontal_sample = 1;
    }

    /// The width of the decoded lines, which are made of whole blocks.
    pub(super) fn padded_width(&self) -> usize {
        match self.sample_ratio {
            SampleRatio::None | SampleRatio::V => self.width.div_ceil(8) * 8,
            SampleRatio::H | SampleRatio::HV => self.width.div_ceil(16) * 16,
            SampleRatio::Generic(h, _) => self.width.div_ceil(h * 8) * (h * 8),
        }
    }
}

/// Those of section K.3 of the standard.
fn fill_default_tables(
    dc: &mut [Option<Box<HuffmanTable>>; 4],
    ac: &mut [Option<Box<HuffmanTable>>; 4],
) {
    let tables = [(dc, &STANDARD_DC, Symbols::Lengths(15)), (ac, &STANDARD_AC, Symbols::Runs)];
    for (tables, standard, kind) in tables {
        for (table, (counts, symbols)) in tables.iter_mut().zip(standard) {
            if table.is_none() {
                *table = HuffmanTable::new(counts, symbols, kind).ok();
            }
        }
    }
}
