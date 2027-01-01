//! The alpha channel that lossy pictures have next to them, and frames that lie on others.

use super::{Input, WebpError, error, lossless};

/// An alpha channel whose values may be differences from others.
pub(super) struct Alpha {
    values: Vec<u8>,
    filter: u32,
}

impl Alpha {
    pub(super) fn decode(data: &[u8], width: u32, height: u32) -> Result<Alpha, WebpError> {
        let mut input = Input::new(data);
        let info = input.number(1)?;
        // The bits above are for smoothing, which is optional.
        if info >> 4 & 3 > 1 {
            return error("Alpha chunk preprocessing flag invalid");
        }
        let count = width as usize * height as usize;
        let values = match info & 3 {
            0 => input.take(count)?.to_vec(),
            1 => {
                let mut pixels = vec![0u8; count * 4];
                lossless::decode(input.rest(), width, height, false, pixels.as_mut_slice())?;
                pixels.chunks_exact(4).map(|pixel| pixel[1]).collect::<Vec<u8>>()
            }
            _ => return error("Invalid compression method"),
        };
        Ok(Alpha { values, filter: info >> 2 & 3 })
    }

    /// Sets the transparency of the pixels of a picture of this size, which only in damaged files is
    /// another one than that of the channel.
    pub(super) fn apply(
        mut self,
        pixels: &mut [u8],
        size: (usize, usize),
    ) -> Result<(), WebpError> {
        let count = size.0 * size.1;
        if count > self.values.len() {
            return error("Inconsistent image sizes");
        }
        let values = &mut self.values[..count];
        undo_filter(values, size.0, self.filter);
        for (pixel, value) in pixels.chunks_exact_mut(4).zip(values.iter()) {
            pixel[3] = *value;
        }
        Ok(())
    }
}

/// The values are differences from the one to the left, the one above, or a guess from both.
fn undo_filter(alpha: &mut [u8], width: usize, filter: u32) {
    if filter == 0 {
        return;
    }
    for i in 1..alpha.len() {
        let (x, y) = (i % width, i / width);
        let guess = if y == 0 || filter == 1 && x > 0 {
            alpha[i - 1]
        } else if x == 0 || filter == 2 {
            alpha[i - width]
        } else {
            let (left, above) = (i32::from(alpha[i - 1]), i32::from(alpha[i - width]));
            (left + above - i32::from(alpha[i - width - 1])).clamp(0, 255) as u8
        };
        alpha[i] = alpha[i].wrapping_add(guess);
    }
}

/// Mixes a pixel with a transparent one, in whole numbers like image-webp, so that dark ones can
/// come out a little darker.
pub(super) fn blend_with_nothing(color: [u8; 4]) -> [u8; 4] {
    let alpha = u32::from(color[3]);
    if alpha == 0 {
        return [0; 4];
    }
    let scale = (1 << 24) / alpha;
    let mix = |channel: u8| (u32::from(channel) * alpha * scale >> 24) as u8;
    [mix(color[0]), mix(color[1]), mix(color[2]), color[3]]
}
