//! From the colours in the file to those of the output.

use super::error::JpegError;
#[cfg(feature = "rattle")]
use super::vectors::groups_to_rgb;
use super::{ColorSpace, JpegDecoder};

impl JpegDecoder<'_> {
    /// Makes one line of pixels. The samples are from 0 to 255.
    pub(super) fn convert(&self, row: [&[i16]; 4], out: &mut [u8]) -> Result<(), JpegError> {
        let count = self.out_colorspace.num_components();
        if self.input_colorspace == self.out_colorspace {
            for (channel, samples) in row.iter().take(count).enumerate() {
                for (pixel, sample) in out.chunks_exact_mut(count).zip(*samples) {
                    pixel[channel] = *sample as u8;
                }
            }
            return Ok(());
        }
        match (self.input_colorspace, self.out_colorspace) {
            (ColorSpace::YCbCr, ColorSpace::Rgb) => ycbcr_to_rgb(row[0], row[1], row[2], out),
            (ColorSpace::Ycck, ColorSpace::Rgb) => {
                ycbcr_to_rgb(row[0], row[1], row[2], out);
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
            _ => {
                return Err(JpegError::Format(format!(
                    "Unimplemented colorspace mapping from MultiBand({}) to RGB",
                    self.components.len()
                )));
            }
        }
        Ok(())
    }
}

/// Multiplies two numbers that stand for 0 to 1.
fn blinn_8x8(a: u8, b: u8) -> u8 {
    let t = i32::from(a) * i32::from(b) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// How many pixels are converted together.
const GROUP: usize = 16;

fn ycbcr_to_rgb(y: &[i16], cb: &[i16], cr: &[i16], out: &mut [u8]) {
    let done = groups_to_rgb(y, cb, cr, out);
    let left = out.len() / 3 - done;
    if left > 0 {
        let mut group = [[0i16; GROUP]; 3];
        for (group, samples) in group.iter_mut().zip([y, cb, cr]) {
            for (place, sample) in group.iter_mut().zip(samples.iter().skip(done)) {
                *place = *sample;
            }
        }
        let mut pixels = [0u8; GROUP * 3];
        groups_to_rgb(&group[0], &group[1], &group[2], &mut pixels);
        out[done * 3..].copy_from_slice(&pixels[..left * 3]);
    }
}

/// Converts as many pixels as it can in whole groups, and says how many that were.
#[cfg(not(feature = "rattle"))]
fn groups_to_rgb(y: &[i16], cb: &[i16], cr: &[i16], out: &mut [u8]) -> usize {
    let samples = y.chunks_exact(GROUP).zip(cb.chunks_exact(GROUP)).zip(cr.chunks_exact(GROUP));
    let mut done = 0;
    for (((y, cb), cr), out) in samples.zip(out.chunks_exact_mut(GROUP * 3)) {
        let mut group = [[0i16; GROUP]; 3];
        group[0].copy_from_slice(y);
        group[1].copy_from_slice(cb);
        group[2].copy_from_slice(cr);
        out.copy_from_slice(&group_to_rgb(&group));
        done += GROUP;
    }
    done
}

/// The product of `a` and `b` without its lower 16 bits, which processors have an instruction for.
#[inline(always)]
fn high_product(a: i16, b: i16) -> i16 {
    ((i32::from(a) * i32::from(b)) >> 16) as i16
}

/// Red for a grey of 0: 1.402 times `cr`, rounded as in libjpeg. `cr` is from -128 to 127.
#[inline(always)]
fn red(cr: i16) -> i16 {
    cr + high_product(cr * 4 + 5, 6587)
}

/// The same for blue: 1.772 times `cb`.
#[inline(always)]
fn blue(cb: i16) -> i16 {
    cb * 2 + high_product(cb * 5 - 11, -2988)
}

/// The same for green, which takes both.
#[inline(always)]
fn green(cb: i16, cr: i16) -> i16 {
    ((i32::from(cr) * -23401 + i32::from(cb) * -11277 + 16384) >> 15) as i16
}

/// The inverse of BT.601 with the full range, for brightness, blueness and redness of a few pixels.
#[cfg(not(feature = "rattle"))]
fn group_to_rgb(group: &[[i16; GROUP]; 3]) -> [u8; GROUP * 3] {
    let mut channels = [[0u8; GROUP]; 3];
    for i in 0..GROUP {
        // Whatever it is, so that the sums below fit.
        let centred = |sample: i16| (sample & 255) - 128;
        let (y, cb, cr) = (group[0][i] & 255, centred(group[1][i]), centred(group[2][i]));
        channels[0][i] = (y + red(cr)).clamp(0, 255) as u8;
        channels[1][i] = (y + green(cb, cr)).clamp(0, 255) as u8;
        channels[2][i] = (y + blue(cb)).clamp(0, 255) as u8;
    }
    let mut out = [0u8; GROUP * 3];
    for i in 0..GROUP {
        for (c, channel) in channels.iter().enumerate() {
            out[i * 3 + c] = channel[i];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn products_are_rounded_as_in_libjpeg() {
        for n in -128i16..128 {
            let product = |factor: i32| ((i32::from(n) * factor + 32768) >> 16) as i16;
            assert_eq!(red(n), product(91881), "red of {}", n);
            assert_eq!(blue(n), product(116130), "blue of {}", n);
            for m in -128i16..128 {
                let sum = i32::from(n) * -22554 + i32::from(m) * -46802 + 32768;
                assert_eq!(green(n, m), (sum >> 16) as i16);
            }
        }
    }

    /// Every blueness with every redness, and a brightness that changes with both.
    #[test]
    fn all_colours() {
        for cr in 0i16..256 {
            let cb: Vec<i16> = (0i16..256).collect();
            let y: Vec<i16> = cb.iter().map(|cb: &i16| (cb * 7 + cr * 3) % 256).collect();
            let mut out = vec![0u8; 256 * 3];
            ycbcr_to_rgb(&y, &cb, &[cr; 256], &mut out);
            for (i, pixel) in out.chunks_exact(3).enumerate() {
                let (cb, cr) = (cb[i] - 128, cr - 128);
                let expected = [red(cr), green(cb, cr), blue(cb)]
                    .map(|offset: i16| (y[i] + offset).clamp(0, 255) as u8);
                assert_eq!(pixel, expected, "blue {} and red {}", cb, cr);
            }
        }
    }

    /// Lines of any length, with the pixels at their ends.
    #[test]
    fn lines() {
        for length in 1..70usize {
            let line = |step: usize| -> Vec<i16> {
                (0..length + 8).map(|i: usize| (i * step % 256) as i16).collect()
            };
            let (y, cb, cr) = (line(37), line(91), line(53));
            let mut out = vec![0u8; length * 3];
            ycbcr_to_rgb(&y, &cb, &cr, &mut out);
            for (i, pixel) in out.chunks_exact(3).enumerate() {
                let (cb, cr) = (cb[i] - 128, cr[i] - 128);
                let expected = [red(cr), green(cb, cr), blue(cb)]
                    .map(|offset: i16| (y[i] + offset).clamp(0, 255) as u8);
                assert_eq!(pixel, expected, "pixel {} of {}", i, length);
            }
        }
    }
}
