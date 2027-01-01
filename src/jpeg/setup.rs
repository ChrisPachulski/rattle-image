//! What has to be known of the components before any of them is decoded.

use super::components::SampleRatio;
use super::error::JpegError;
use super::huffman::HuffmanTable;
use super::tables::{STANDARD_AC, STANDARD_DC};
use super::{ColorSpace, JpegDecoder};

impl JpegDecoder<'_> {
    pub(super) fn setup_component_params(&mut self) -> Result<(), JpegError> {
        // Adobe's marker says 0 for CMYK, but also for RGB if there are three components.
        if self.components.len() == 3 && self.input_colorspace == ColorSpace::Cmyk {
            self.input_colorspace = ColorSpace::Rgb;
        }
        for component in &mut self.components {
            // These are the largest factors up to this component only, as in zune-jpeg.
            self.h_max = self.h_max.max(component.horizontal_sample);
            self.v_max = self.v_max.max(component.vertical_sample);
            self.mcu_x = self.width.div_ceil(self.h_max * 8);
            self.mcu_y = self.height.div_ceil(self.v_max * 8);
            if self.h_max != 1 || self.v_max != 1 {
                self.is_interleaved = true;
            }
            component.quantization_table =
                match &self.qt_tables[component.quantization_table_number] {
                    Some(table) => *table,
                    None => {
                        return Err(JpegError::DqtError(format!(
                            "No quantization table for component {}",
                            component.name()
                        )));
                    }
                };
            component.width_stride *= self.mcu_x * 8;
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

        if self.is_mjpeg {
            fill_default_mjpeg_tables(&mut self.dc_huffman_tables, &mut self.ac_huffman_tables)?;
        }

        if self.input_colorspace.num_components() > self.components.len() {
            self.input_colorspace = if self.input_colorspace == ColorSpace::Ycck {
                ColorSpace::YCbCr
            } else {
                ColorSpace::MultiBand(self.components.len())
            };
        }
        Ok(())
    }

    pub(super) fn set_upsampling(&mut self) {
        if self.h_max == 1 && self.v_max == 1 {
            return;
        }
        for component in &mut self.components {
            component.sample_ratio = SampleRatio::new(
                self.h_max / component.horizontal_sample,
                self.v_max / component.vertical_sample,
            );
            component.setup_upsample_scanline();
        }
    }

    /// There are grey images whose only component says that it is subsampled. It is not.
    pub(super) fn reset_params(&mut self) {
        self.h_max = 1;
        self.v_max = 1;
        self.sample_ratio = SampleRatio::None;
        self.is_interleaved = false;
        self.components[0].vertical_sample = 1;
        self.components[0].width_stride = self.width.div_ceil(8) * 8;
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

/// The frames of an MJPEG film leave out the Huffman tables, which are always the ones of section K.3
/// of the standard.
fn fill_default_mjpeg_tables(
    dc: &mut [Option<Box<HuffmanTable>>; 4],
    ac: &mut [Option<Box<HuffmanTable>>; 4],
) -> Result<(), JpegError> {
    for (tables, standard, is_dc) in [(dc, &STANDARD_DC, true), (ac, &STANDARD_AC, false)] {
        for (table, (counts, symbols)) in tables.iter_mut().zip(standard) {
            if table.is_none() {
                *table = Some(HuffmanTable::new(counts, symbols, is_dc)?);
            }
        }
    }
    Ok(())
}
