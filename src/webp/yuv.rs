//! From brightness and two halved planes of colour to RGB.

/// Makes pixels of `N` bytes, of which only the first three are written.
#[inline(never)]
fn convert<const N: usize>(out: &mut [u8], y: &[u8], u: &[u8], v: &[u8]) {
    let scale = |value: u8, factor: u32| (u32::from(value).wrapping_mul(factor) >> 8) as i32;
    let clamp = |value: i32| (value >> 6).clamp(0, 255) as u8;
    for (((out, y), u), v) in out.chunks_exact_mut(N).zip(y).zip(u).zip(v) {
        // Nothing here gets near to what 32 bits can hold.
        let y = scale(*y, 19077);
        let red = y.wrapping_add(scale(*v, 26149)).wrapping_sub(14234);
        let green = y.wrapping_sub(scale(*u, 6419)).wrapping_sub(scale(*v, 13320));
        let blue = y.wrapping_add(scale(*u, 33050)).wrapping_sub(17685);
        out[0] = clamp(red);
        out[1] = clamp(green.wrapping_add(8708));
        out[2] = clamp(blue);
    }
}

/// Makes a value of colour for each pixel of a row, each of the 4 closest ones weighed. `near` is the
/// row of values that it lies in, and `far` the one it is next to.
fn widen(near: &[u8], far: &[u8], out: &mut [u8]) {
    let ends = |i: usize| ((u32::from(near[i]) * 12 + u32::from(far[i]) * 4 + 8) / 16) as u8;
    out[0] = ends(0);
    if out.len() % 2 == 0 {
        let last = out.len() - 1;
        out[last] = ends(last / 2);
    }
    widen_middle(near, far, &mut out[1..]);
}

#[inline(never)]
fn widen_middle(near: &[u8], far: &[u8], out: &mut [u8]) {
    let mix = |a: u8, b: u8, c: u8, d: u8| {
        let sum = u16::from(a).wrapping_mul(9).wrapping_add(u16::from(d));
        let others = u16::from(b).wrapping_add(u16::from(c)).wrapping_mul(3);
        (sum.wrapping_add(others).wrapping_add(8) >> 4) as u8
    };
    let near = near.iter().zip(&near[1..]);
    let far = far.iter().zip(&far[1..]);
    for ((out, (near, near_right)), (far, far_right)) in out.chunks_exact_mut(2).zip(near).zip(far)
    {
        out[0] = mix(*near, *near_right, *far, *far_right);
        out[1] = mix(*near_right, *near, *far_right, *far);
    }
}

/// Rows of the planes for a row of the picture: the brightness, and of `u` and `v` the row it lies
/// in and the one it is next to.
pub(super) struct Rows<'a> {
    pub(super) y: &'a [u8],
    pub(super) u: [&'a [u8]; 2],
    pub(super) v: [&'a [u8]; 2],
}

/// A picture that gets its rows from top to bottom.
pub(super) struct Picture {
    pub(super) width: usize,
    pub(super) height: usize,
    pixel_len: usize,
    /// What the fourth byte of a pixel becomes, if there is one.
    alpha: u8,
    pub(super) pixels: Vec<u8>,
    /// Room for the colours of a row.
    u: Vec<u8>,
    v: Vec<u8>,
}

impl Picture {
    /// `pixel_len` is 3 or 4.
    pub(super) fn new(width: usize, height: usize, pixel_len: usize, alpha: u8) -> Picture {
        Picture {
            width,
            height,
            pixel_len,
            alpha,
            pixels: Vec::with_capacity(width * height * pixel_len),
            u: vec![0u8; width],
            v: vec![0u8; width],
        }
    }

    pub(super) fn add(&mut self, rows: &Rows) {
        widen(rows.u[0], rows.u[1], &mut self.u);
        widen(rows.v[0], rows.v[1], &mut self.v);
        let start = self.pixels.len();
        self.pixels.resize(start + rows.y.len() * self.pixel_len, self.alpha);
        let convert = if self.pixel_len == 3 { convert::<3> } else { convert::<4> };
        convert(&mut self.pixels[start..], rows.y, &self.u, &self.v);
    }

    /// The pixels in `len` bytes for a picture of maybe another size, which animations can say that a frame
    /// has. Like image-webp, this keeps what fits then, or returns `None` where that panics.
    pub(super) fn fit(self, len: usize) -> Option<Vec<u8>> {
        let size = self.pixel_len;
        let row_len = self.width * size;
        if len < row_len {
            return None;
        }
        if self.pixels.len() == len {
            return Some(self.pixels);
        }
        let mut out = vec![0u8; len];
        // The rows after the first one come in pairs. What is left after those is for the last row.
        let room = (len - row_len) / (2 * row_len);
        let end = row_len * (1 + 2 * room.min((self.height - 1) / 2));
        out[..end].copy_from_slice(&self.pixels[..end]);
        let last = &mut out[row_len * (1 + 2 * room)..];
        if last.is_empty() {
            return Some(out);
        }
        if self.height % 2 == 1 {
            return None;
        }
        let row = &self.pixels[self.pixels.len() - row_len..];
        let room = last.len() / size;
        if room == self.width {
            last.copy_from_slice(row);
            return Some(out);
        }
        // So do the pixels after the first one, and only whole pairs are written.
        let whole = ((room.min(self.width) - 1) / 2 * 2 + 1) * size;
        last[..whole].copy_from_slice(&row[..whole]);
        if self.width % 2 == 0 {
            // The last one goes where a pixel is left after all pairs that there is room for.
            if room % 2 == 1 {
                return None;
            }
            last[(room - 1) * size..room * size].copy_from_slice(&row[row_len - size..]);
        }
        Some(out)
    }
}
