//! A fast way to make small images: each pixel is the average of those it covers.

use crate::buffer::ImageBuffer;
use crate::color::Pixel;
use crate::sample::{Sample, SampleSum};

/// The largest size with the same shape that fits in `max_width` by `max_height`. It can be larger than
/// the image.
pub(crate) fn fit(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let width = f64::from(width);
    let height = f64::from(height);
    let ratio = (f64::from(max_width) / width).min(f64::from(max_height) / height);
    let scaled = |length: f64| ((length * ratio).round() as u64).max(1) as u32;
    (scaled(width), scaled(height))
}

/// The pixels that one output pixel covers in one direction: from `start` to `end`, or if there are
/// none, a point between `end - 1` and `end`.
struct Span {
    start: u32,
    end: u32,
    fraction: f32,
}

impl Span {
    fn new(at: u32, ratio: f32, len: u32) -> Span {
        let from = at as f32 * ratio;
        let to = from + ratio;
        let start = (from.ceil() as u32).min(len - 1);
        let end = (to.ceil() as u32).clamp(start, len);
        Span { start, end, fraction: (from.fract() + to.fract()) / 2.0 }
    }

    fn len(&self) -> u32 {
        self.end - self.start
    }
}

/// The sum of a block of pixels, for each of their samples.
fn sum<P: Pixel>(image: &ImageBuffer<P>, xs: (u32, u32), ys: (u32, u32)) -> [SampleSum; 4] {
    let mut sums = [SampleSum::default(); 4];
    let len = (xs.1 - xs.0) as usize * P::CHANNEL_COUNT;
    for y in ys.0..ys.1 {
        let start = (y as usize * image.width() as usize + xs.0 as usize) * P::CHANNEL_COUNT;
        for pixel in image.samples()[start..start + len].chunks_exact(P::CHANNEL_COUNT) {
            for (sample, sum) in pixel.iter().zip(sums.iter_mut()) {
                sample.add_to(sum);
            }
        }
    }
    sums
}

pub(crate) fn thumbnail<P: Pixel>(
    image: &ImageBuffer<P>,
    new_width: u32,
    new_height: u32,
) -> ImageBuffer<P> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return ImageBuffer::new(new_width, new_height);
    }
    let x_ratio = width as f32 / new_width as f32;
    let y_ratio = height as f32 / new_height as f32;

    ImageBuffer::from_fn(new_width, new_height, |out_x, out_y| {
        let xs = Span::new(out_x, x_ratio, width);
        let ys = Span::new(out_y, y_ratio, height);
        let mut pixel = [P::Subpixel::default(); 4];
        match (xs.len(), ys.len()) {
            (0, 0) => {
                let (x, y) = (xs.end - 1, ys.end - 1);
                let corners = [
                    ((1.0 - ys.fraction) * xs.fraction, image.at(x + 1, y)),
                    (ys.fraction * xs.fraction, image.at(x + 1, y + 1)),
                    ((1.0 - ys.fraction) * (1.0 - xs.fraction), image.at(x, y)),
                    (ys.fraction * (1.0 - xs.fraction), image.at(x, y + 1)),
                ];
                for (channel, sample) in pixel.iter_mut().enumerate().take(P::CHANNEL_COUNT) {
                    let mut value = corners[0].0 * corners[0].1[channel].to_f32();
                    for (weight, corner) in &corners[1..] {
                        value += *weight * corner[channel].to_f32();
                    }
                    *sample = P::Subpixel::from_f32(value);
                }
            }
            (0, count) => {
                let left = sum(image, (xs.end - 1, xs.end), (ys.start, ys.end));
                let right = sum(image, (xs.end, xs.end + 1), (ys.start, ys.end));
                mix(&mut pixel, left, right, xs.fraction, count);
            }
            (count, 0) => {
                let above = sum(image, (xs.start, xs.end), (ys.end - 1, ys.end));
                let below = sum(image, (xs.start, xs.end), (ys.end, ys.end + 1));
                mix(&mut pixel, above, below, ys.fraction, count);
            }
            (across, down) => {
                let sums = sum(image, (xs.start, xs.end), (ys.start, ys.end));
                for (sample, sum) in pixel.iter_mut().zip(sums) {
                    *sample = P::Subpixel::average(sum, across * down);
                }
            }
        }
        P::from_samples(&pixel)
    })
}

/// The average of two lines of `count` samples, at `fraction` of the way to the second.
fn mix<S: Sample>(
    pixel: &mut [S; 4],
    first: [SampleSum; 4],
    second: [SampleSum; 4],
    fraction: f32,
    count: u32,
) {
    let to_second = fraction / count as f32;
    let to_first = (1.0 - fraction) / count as f32;
    for ((sample, first), second) in pixel.iter_mut().zip(first).zip(second) {
        *sample = S::from_f32(to_first * first.to_f32() + to_second * second.to_f32());
    }
}
