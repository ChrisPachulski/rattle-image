//! From samples to lines of pixels.

use super::JpegDecoder;
use super::components::SampleRatio;
use super::error::JpegError;
use super::upsample::{upsample, upsample_held_line};

/// Which samples of the components to take.
#[derive(Clone, Copy)]
enum Samples {
    Raw,
    Upsampled,
    /// The last lines of the row before, which waited for this one.
    Held,
}

impl JpegDecoder<'_> {
    fn has_vertical_sample(&self) -> bool {
        let mut ratios = self.components.iter().map(|c| c.sample_ratio);
        ratios.any(|ratio| matches!(ratio, SampleRatio::HV | SampleRatio::V))
    }

    /// Turns the samples of row `row` of the MCUs into pixels, after those already written.
    pub(super) fn post_process(
        &mut self,
        pixels: &mut Vec<u8>,
        row: usize,
        mcu_height: usize,
    ) -> Result<(), JpegError> {
        self.repeat_edges(row);
        if !self.is_interleaved {
            return self.write_lines(pixels, 8, Samples::Raw);
        }
        let has_vertical_sample = self.has_vertical_sample();
        for component in &mut self.components {
            upsample(component, row, mcu_height, has_vertical_sample)?;
        }
        let mut lines = 8;
        if has_vertical_sample {
            if row > 0 {
                self.write_lines(pixels, self.v_max, Samples::Held)?;
            }
            // Components that are not subsampled wait with the others.
            for component in &mut self.components {
                if component.sample_ratio == SampleRatio::None {
                    let held = &mut component.first_row_upsample_dest;
                    let from = component.raw_coeff.len() - held.len();
                    held.copy_from_slice(&component.raw_coeff[from..]);
                }
            }
            if row + 1 != mcu_height {
                lines = 7;
            }
        }
        self.write_lines(pixels, lines * self.v_max, Samples::Upsampled)
    }

    /// Blocks can be larger than the image, and encoders put anything there. Since subsampled components are
    /// blended with their neighbours, the last samples in the image go there instead.
    fn repeat_edges(&mut self, row: usize) {
        for component in &mut self.components {
            let stride = component.width_stride;
            let width = (self.width * component.horizontal_sample).div_ceil(self.h_max);
            let lines = component.vertical_sample * 8;
            let mut inside = lines;
            if !self.expects_dnl {
                let height = (self.height * component.vertical_sample).div_ceil(self.v_max);
                inside = height.saturating_sub(row * lines).min(lines);
            }
            if inside == 0 {
                continue;
            }
            if width < stride {
                for line in component.raw_coeff.chunks_exact_mut(stride).take(inside) {
                    let last = line[width - 1];
                    line[width..].fill(last);
                }
            }
            let (samples, below) = component.raw_coeff.split_at_mut(inside * stride);
            for line in below.chunks_exact_mut(stride) {
                line.copy_from_slice(&samples[(inside - 1) * stride..]);
            }
        }
    }

    /// Writes the lines that still wait, if no data comes for those below them.
    pub(super) fn write_held_lines(&mut self, pixels: &mut Vec<u8>) -> Result<(), JpegError> {
        if !self.is_interleaved || !self.has_vertical_sample() {
            return Ok(());
        }
        for component in &mut self.components {
            upsample_held_line(component)?;
        }
        self.write_lines(pixels, self.v_max, Samples::Held)
    }

    fn write_lines(
        &self,
        pixels: &mut Vec<u8>,
        lines: usize,
        samples: Samples,
    ) -> Result<(), JpegError> {
        let padded_width = self.padded_width();
        let line_len = self.width * self.out_colorspace.num_components();
        let missing = self.max_lines.saturating_sub(pixels.len() / line_len);
        for line in 0..lines.min(missing) {
            let mut row: [&[i16]; 4] = [&[], &[], &[], &[]];
            for (row, component) in row.iter_mut().zip(self.components.iter()) {
                let plane = match samples {
                    Samples::Held => &component.first_row_upsample_dest,
                    Samples::Upsampled if component.sample_ratio != SampleRatio::None => {
                        &component.upsample_dest
                    }
                    _ => &component.raw_coeff,
                };
                let Some(samples) = plane.get(line * padded_width..(line + 1) * padded_width)
                else {
                    return Err(JpegError::FormatStatic("Missing samples"));
                };
                *row = samples;
            }
            let start = pixels.len();
            pixels.resize(start + line_len, 0);
            self.convert(row, &mut pixels[start..])?;
        }
        Ok(())
    }

    /// Fills what is missing with the colour that blocks without data have.
    pub(super) fn fill_neutral(&self, pixels: &mut Vec<u8>) -> Result<(), JpegError> {
        let sample: &[i16] = &[128];
        let count = self.out_colorspace.num_components();
        let mut pixel = [0u8; 4];
        self.convert([sample; 4], &mut pixel[..count])?;
        // It is a grey in every colour space.
        pixels.resize(self.output_len(), pixel[0]);
        Ok(())
    }
}
