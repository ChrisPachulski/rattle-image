//! From samples to pixels.

use super::components::SampleRatio;
use super::error::JpegError;
use super::scan::BROKEN;
use super::upsample::upsample;
use super::{ColorSpace, JpegDecoder};
use crate::kernels;

impl JpegDecoder<'_> {
    /// Turns the samples of row `row` of the MCUs into pixels, after those already written.
    pub(super) fn post_process(
        &mut self,
        pixels: &mut Vec<u8>,
        row: usize,
        mcu_height: usize,
        padded_width: usize,
        scratch: usize,
    ) -> Result<(), JpegError> {
        if !self.is_interleaved || self.out_colorspace == ColorSpace::Luma {
            let mut lines = 8;
            if let SampleRatio::Generic(_, v) = self.sample_ratio {
                lines *= v;
            }
            return self.write_lines(pixels, lines, Samples::Raw, padded_width);
        }

        let has_vertical_sample = self
            .components
            .iter()
            .any(|c| matches!(c.sample_ratio, SampleRatio::HV | SampleRatio::V));
        for component in &mut self.components {
            upsample(component, row, mcu_height, scratch, has_vertical_sample)?;
        }
        let mut lines = 8;
        if has_vertical_sample {
            if row > 0 {
                let held = Samples::Held;
                self.write_lines(pixels, self.v_max, held, padded_width)?;
            }
            // Components that are not subsampled wait with the others.
            for component in &mut self.components {
                if component.sample_ratio != SampleRatio::H {
                    let len = component.first_row_upsample_dest.len();
                    let Some(from) = component.raw_coeff.len().checked_sub(len) else {
                        return Err(BROKEN);
                    };
                    component.first_row_upsample_dest.copy_from_slice(&component.raw_coeff[from..]);
                }
            }
            if row + 1 != mcu_height {
                lines = 7;
            }
        }
        self.write_lines(pixels, lines * self.v_max, Samples::Upsampled, padded_width)
    }

    fn write_lines(
        &self,
        pixels: &mut Vec<u8>,
        lines: usize,
        samples: Samples,
        padded_width: usize,
    ) -> Result<(), JpegError> {
        let mut planes: [&[i16]; 4] = [&[], &[], &[], &[]];
        for (plane, component) in planes.iter_mut().zip(self.components.iter()) {
            *plane = match samples {
                Samples::Held => component.first_row_upsample_dest.as_slice(),
                Samples::Upsampled if component.sample_ratio != SampleRatio::None => {
                    component.upsample_dest.as_slice()
                }
                _ => component.raw_coeff.as_slice(),
            };
        }
        let line_len = self.width * self.out_colorspace.num_components();
        let count = self.components.len();
        let missing = (self.output_len() - pixels.len()) / line_len;
        for line in 0..lines.min(missing) {
            let mut row: [&[i16]; 4] = [&[], &[], &[], &[]];
            for (row, plane) in row.iter_mut().zip(planes.iter()).take(count) {
                match plane.get(line * padded_width..(line + 1) * padded_width) {
                    Some(samples) => *row = samples,
                    None => return Err(JpegError::FormatStatic("Missing samples")),
                }
            }
            let start = pixels.len();
            pixels.resize(start + line_len, 0);
            self.convert(row, &mut pixels[start..])?;
        }
        Ok(())
    }

    /// Makes one line of pixels.
    fn convert(&self, row: [&[i16]; 4], out: &mut [u8]) -> Result<(), JpegError> {
        let count = self.out_colorspace.num_components();
        if self.input_colorspace == self.out_colorspace && (3..=4).contains(&count) {
            for (channel, samples) in row.iter().take(count).enumerate() {
                for (pixel, sample) in out.chunks_exact_mut(count).zip(*samples) {
                    pixel[channel] = *sample as u8;
                }
            }
            return Ok(());
        }
        match (self.input_colorspace, self.out_colorspace) {
            (ColorSpace::YCbCr | ColorSpace::Luma, ColorSpace::Luma) => {
                for (out, y) in out.iter_mut().zip(row[0]) {
                    *out = *y as u8;
                }
            }
            (ColorSpace::YCbCr, ColorSpace::Rgb) => ycbcr_to_rgb(row, out),
            (ColorSpace::Ycck, ColorSpace::Rgb) => {
                ycbcr_to_rgb(row, out);
                for (out, k) in out.chunks_exact_mut(3).zip(row[3]) {
                    for value in out.iter_mut() {
                        *value = blinn_8x8(255 - *value, *k as u8);
                    }
                }
            }
            (ColorSpace::Cmyk, ColorSpace::Rgb) => {
                for ((((out, c), m), y), k) in
                    out.chunks_exact_mut(3).zip(row[0]).zip(row[1]).zip(row[2]).zip(row[3])
                {
                    out[0] = blinn_8x8(*c as u8, *k as u8);
                    out[1] = blinn_8x8(*m as u8, *k as u8);
                    out[2] = blinn_8x8(*y as u8, *k as u8);
                }
            }
            // The two samples of each pixel, next to each other, and nothing in what is left.
            (ColorSpace::MultiBand(2), _) => {
                for ((out, a), b) in out.chunks_exact_mut(2).zip(row[0]).zip(row[1]) {
                    out[0] = *a as u8;
                    out[1] = *b as u8;
                }
            }
            (ColorSpace::MultiBand(n), _) => {
                return Err(JpegError::Format(format!(
                    "Unknown multiband sample ({}), please share sample",
                    n
                )));
            }
            (ColorSpace::Luma, _) => {
                for (out, y) in out.chunks_exact_mut(3).zip(row[0]) {
                    out.fill(*y as u8);
                }
            }
            (from, to) => {
                return Err(JpegError::Format(format!(
                    "Unimplemented colorspace mapping from {:?} to {:?}",
                    from, to
                )));
            }
        }
        Ok(())
    }
}

/// Which samples of the components to take.
#[derive(Clone, Copy)]
enum Samples {
    Raw,
    Upsampled,
    /// The last lines of the row before, which waited for this one.
    Held,
}

/// Multiplies two numbers that stand for 0 to 1.
fn blinn_8x8(a: u8, b: u8) -> u8 {
    let t = i32::from(a) * i32::from(b) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// The inverse of BT.601 with the full range, with 14 bits after the point.
fn ycbcr_to_rgb(row: [&[i16]; 4], out: &mut [u8]) {
    if kernels::has_avx2() {
        kernels::jpeg_to_rgb(row[0], row[1], row[2], out);
        return;
    }
    const ROUNDING: i32 = (1 << 13) - 1;
    for (((out, y), cb), cr) in out.chunks_exact_mut(3).zip(row[0]).zip(row[1]).zip(row[2]) {
        let y = i32::from(*y) * 16384 + ROUNDING;
        let cb = i32::from(*cb) - 128;
        let cr = i32::from(*cr) - 128;
        out[0] = ((y + cr * 22970) >> 14).clamp(0, 255) as u8;
        out[1] = ((y - cr * 11700 - cb * 5638) >> 14).clamp(0, 255) as u8;
        out[2] = ((y + cb * 29032) >> 14).clamp(0, 255) as u8;
    }
}
