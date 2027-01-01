//! What the samples of a pixel can be: 8 or 16 bits, or a float.

use std::fmt::Debug;

use crate::resize::Resample;

pub trait Sample: Resample + Debug + PartialEq + Default {
    /// Makes samples of the bytes that a decoder wrote.
    fn from_bytes(bytes: Vec<u8>) -> Vec<Self>;
    /// Adds this sample's bytes in the machine's order.
    fn write_bytes(self, out: &mut Vec<u8>);

    /// The nearest number of 8 bits.
    fn to_u8(self) -> u8;
    /// The same by way of a float between 0 and 1, which rounds some numbers of 16 bits differently.
    /// The image crate does this for grey samples that become coloured ones.
    fn grey_to_u8(self) -> u8;

    fn to_f32(self) -> f32;
    /// The sample of this value, without what comes after the point.
    fn from_f32(value: f32) -> Self;

    fn add_to(self, sum: &mut SampleSum);
    /// The rounded average of a block of `count` samples with this sum.
    fn average(sum: SampleSum, count: u32) -> Self;
}

/// A sum of samples: `whole` for integers, which wraps around, and `float` for floats.
#[derive(Clone, Copy, Default)]
pub struct SampleSum {
    pub(crate) whole: u32,
    pub(crate) float: f64,
}

impl SampleSum {
    /// The sum as a float. The part that is not used is zero.
    pub(crate) fn to_f32(self) -> f32 {
        if self.float != 0.0 { self.float as f32 } else { self.whole as f32 }
    }
}

fn whole_average(sum: u32, count: u32) -> u32 {
    sum.wrapping_add(count / 2) / count
}

impl Sample for u8 {
    fn from_bytes(bytes: Vec<u8>) -> Vec<u8> {
        bytes
    }

    fn write_bytes(self, out: &mut Vec<u8>) {
        out.push(self);
    }

    fn to_u8(self) -> u8 {
        self
    }

    fn grey_to_u8(self) -> u8 {
        self
    }

    fn to_f32(self) -> f32 {
        f32::from(self)
    }

    fn from_f32(value: f32) -> u8 {
        value as u8
    }

    fn add_to(self, sum: &mut SampleSum) {
        sum.whole = sum.whole.wrapping_add(u32::from(self));
    }

    fn average(sum: SampleSum, count: u32) -> u8 {
        whole_average(sum.whole, count).min(255) as u8
    }
}

impl Sample for u16 {
    fn from_bytes(bytes: Vec<u8>) -> Vec<u16> {
        bytes.chunks_exact(2).map(|b| u16::from_ne_bytes([b[0], b[1]])).collect()
    }

    fn write_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_ne_bytes());
    }

    fn to_u8(self) -> u8 {
        ((u32::from(self) + 128) / 257) as u8
    }

    fn grey_to_u8(self) -> u8 {
        const SCALE: f32 = 1.0 / 65535.0;
        (f32::from(self) * SCALE * 255.0).round() as u8
    }

    fn to_f32(self) -> f32 {
        f32::from(self)
    }

    fn from_f32(value: f32) -> u16 {
        value as u16
    }

    fn add_to(self, sum: &mut SampleSum) {
        sum.whole = sum.whole.wrapping_add(u32::from(self));
    }

    fn average(sum: SampleSum, count: u32) -> u16 {
        whole_average(sum.whole, count).min(65535) as u16
    }
}

impl Sample for f32 {
    fn from_bytes(bytes: Vec<u8>) -> Vec<f32> {
        bytes.chunks_exact(4).map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]])).collect()
    }

    fn write_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_ne_bytes());
    }

    /// Anything that is not a number becomes white.
    fn to_u8(self) -> u8 {
        let clamped = if self < 1.0 { self.max(0.0) } else { 1.0 };
        (clamped * 255.0).round() as u8
    }

    fn grey_to_u8(self) -> u8 {
        (self * 255.0).round() as u8
    }

    fn to_f32(self) -> f32 {
        self
    }

    fn from_f32(value: f32) -> f32 {
        value
    }

    fn add_to(self, sum: &mut SampleSum) {
        sum.float += f64::from(self);
    }

    /// This is half too much, which only makes sense for integers. The image crate does the same.
    fn average(sum: SampleSum, count: u32) -> f32 {
        let count = f64::from(count);
        let average = (sum.float + count / 2.0) / count;
        if average > f64::from(f32::MAX) {
            f32::MAX
        } else if average < f64::from(f32::MIN) {
            f32::MIN
        } else {
            average as f32
        }
    }
}
