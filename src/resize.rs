//! Resizing with the Lanczos filter: what fast_image_resize does without options.
//!
//! That crate has another version of its loops for each kind of processor. This is the one for none in
//! particular, whose results are a little different from the others' where there is transparency.

use std::f64::consts::PI;
use std::fmt;

use rattle_image_core::{DynamicImage, ImageBuffer, Pixel, Sample};

use crate::kernels::{self, RowWeights};

/// There are no options: the filter is always Lanczos, and transparent pixels do not bleed.
#[derive(Clone, Copy, Debug, Default)]
pub struct ResizeOptions {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeError {
    PixelTypesAreDifferent,
}

impl fmt::Display for ResizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pixel type of source image does not match to destination image")
    }
}

impl std::error::Error for ResizeError {}

#[derive(Clone, Debug, Default)]
pub struct Resizer {}

impl Resizer {
    pub fn new() -> Resizer {
        Resizer {}
    }

    /// Fills `dst_image` with the whole of `src_image`. Both have to have the same type of pixel.
    pub fn resize(
        &mut self,
        src_image: &DynamicImage,
        dst_image: &mut DynamicImage,
        _options: Option<&ResizeOptions>,
    ) -> Result<(), ResizeError> {
        use DynamicImage as D;
        match (src_image, dst_image) {
            (D::ImageLuma8(src), D::ImageLuma8(dst)) => resize(src, dst, false),
            (D::ImageLumaA8(src), D::ImageLumaA8(dst)) => resize(src, dst, true),
            (D::ImageRgb8(src), D::ImageRgb8(dst)) => resize(src, dst, false),
            (D::ImageRgba8(src), D::ImageRgba8(dst)) => resize(src, dst, true),
            (D::ImageLuma16(src), D::ImageLuma16(dst)) => resize(src, dst, false),
            (D::ImageLumaA16(src), D::ImageLumaA16(dst)) => resize(src, dst, true),
            (D::ImageRgb16(src), D::ImageRgb16(dst)) => resize(src, dst, false),
            (D::ImageRgba16(src), D::ImageRgba16(dst)) => resize(src, dst, true),
            (D::ImageRgb32F(src), D::ImageRgb32F(dst)) => resize(src, dst, false),
            (D::ImageRgba32F(src), D::ImageRgba32F(dst)) => resize(src, dst, true),
            _ => return Err(ResizeError::PixelTypesAreDifferent),
        }
        Ok(())
    }
}

/// How samples are weighed: small ones as whole numbers, floats as doubles.
pub trait Resample: Copy {
    /// The columns are done before the rows, because that is faster for bytes.
    const COLUMNS_FIRST: bool;
    type Weight: Copy;
    type Sum: Copy;

    /// How many bits of the weights are after the point, so that the largest one fits.
    fn precision(largest: f64) -> u32;
    fn weight(weight: f64, precision: u32) -> Self::Weight;
    /// What a sum starts with so that it is rounded in the end.
    fn start(precision: u32) -> Self::Sum;
    fn add(sum: Self::Sum, sample: Self, weight: Self::Weight) -> Self::Sum;
    fn finish(sum: Self::Sum, precision: u32) -> Self;

    fn times_alpha(self, alpha: Self) -> Self;
    fn divide_alpha(pixel: &mut [Self]);

    /// Whether the functions below can be used here. They are for some samples and processors.
    fn has_kernels() -> bool {
        false
    }

    /// Copies pixels of 4 samples and multiplies the first three with the last.
    fn alpha_kernel(_: &[Self], _: &mut [Self]) {}

    /// Does `divide_alpha` for all pixels of 4 samples.
    fn divide_alpha_kernel(_: &mut [Self]) {}

    /// Makes one row of those that `src` starts with, which have these weights.
    fn columns_kernel(_: &[Self], _: &[Self::Weight], _: u32, _: &mut [Self]) {}

    /// Resizes all rows. False means that they are too short, and nothing was done.
    fn rows_kernel(_: &[Self], _: usize, _: usize, _: &Windows<Self>, _: &mut [Self]) -> bool {
        false
    }
}

/// The most bits for which twice the largest weight, rounded, is still below `limit`, or `most`.
fn most_bits(largest: f64, limit: f64, most: u32) -> u32 {
    for bits in 0..most {
        if (largest * (1u64 << (bits + 1)) as f64).round() >= limit {
            return bits;
        }
    }
    most
}

impl Resample for u8 {
    const COLUMNS_FIRST: bool = true;
    type Weight = i16;
    type Sum = i32;

    fn precision(largest: f64) -> u32 {
        most_bits(largest, 32768.0, 21)
    }

    fn weight(weight: f64, precision: u32) -> i16 {
        (weight * (1u32 << precision) as f64).round() as i16
    }

    fn start(precision: u32) -> i32 {
        1 << (precision - 1)
    }

    fn add(sum: i32, sample: u8, weight: i16) -> i32 {
        // The precision leaves room for every sum. Not looking for overflow lets the loops use vectors.
        sum.wrapping_add(i32::from(sample).wrapping_mul(i32::from(weight)))
    }

    fn finish(sum: i32, precision: u32) -> u8 {
        (sum >> precision).clamp(0, 255) as u8
    }

    fn times_alpha(self, alpha: u8) -> u8 {
        let product = u32::from(self) * u32::from(alpha) + 128;
        ((product + (product >> 8)) >> 8) as u8
    }

    fn divide_alpha(pixel: &mut [u8]) {
        let Some((alpha, colors)) = pixel.split_last_mut() else {
            return;
        };
        let factor = match u32::from(*alpha) {
            0 => 0,
            alpha => (255 * 512 / alpha + 1) >> 1,
        };
        for color in colors {
            *color = ((u32::from(*color) * factor + 128) >> 8).min(255) as u8;
        }
    }

    fn has_kernels() -> bool {
        kernels::has_avx2()
    }

    fn alpha_kernel(src: &[u8], out: &mut [u8]) {
        kernels::times_alpha(src, out);
    }

    fn divide_alpha_kernel(pixels: &mut [u8]) {
        kernels::divide_alpha(pixels);
    }

    fn columns_kernel(src: &[u8], weights: &[i16], precision: u32, out: &mut [u8]) {
        kernels::resize_columns(src, weights, precision, out);
    }

    fn rows_kernel(
        src: &[u8],
        length: usize,
        channels: usize,
        windows: &Windows<u8>,
        out: &mut [u8],
    ) -> bool {
        let mut weights = RowWeights::new(length / channels);
        for window in &windows.windows {
            if !weights.push(window.start, window.weights.as_slice()) {
                return false;
            }
        }
        let new_length = windows.windows.len() * channels;
        for (i, out) in out.chunks_mut(new_length * 4).enumerate() {
            let (rows, count) = (&src[i * 4 * length..], out.len() / new_length);
            kernels::resize_rows(rows, count, channels, &weights, windows.precision, out);
        }
        true
    }
}

impl Resample for u16 {
    const COLUMNS_FIRST: bool = false;
    type Weight = i32;
    type Sum = i64;

    fn precision(largest: f64) -> u32 {
        most_bits(largest, 2147483648.0, 45)
    }

    fn weight(weight: f64, precision: u32) -> i32 {
        (weight * (1u64 << precision) as f64).round() as i32
    }

    fn start(precision: u32) -> i64 {
        1 << (precision - 1)
    }

    fn add(sum: i64, sample: u16, weight: i32) -> i64 {
        sum.wrapping_add(i64::from(sample).wrapping_mul(i64::from(weight)))
    }

    fn finish(sum: i64, precision: u32) -> u16 {
        (sum >> precision).clamp(0, 65535) as u16
    }

    fn times_alpha(self, alpha: u16) -> u16 {
        // This and the sum below fit in 32 bits, though barely.
        let product = u32::from(self) * u32::from(alpha) + 32768;
        ((product + (product >> 16)) >> 16) as u16
    }

    fn divide_alpha(pixel: &mut [u16]) {
        let Some((alpha, colors)) = pixel.split_last_mut() else {
            return;
        };
        let factor = match u64::from(*alpha) {
            0 => 0,
            alpha => ((65535 << 34) / alpha + 1) >> 1,
        };
        for color in colors {
            *color = ((u64::from(*color) * factor + (1 << 32)) >> 33).min(65535) as u16;
        }
    }
}

impl Resample for f32 {
    const COLUMNS_FIRST: bool = false;
    type Weight = f64;
    type Sum = f64;

    fn precision(_largest: f64) -> u32 {
        0
    }

    fn weight(weight: f64, _precision: u32) -> f64 {
        weight
    }

    fn start(_precision: u32) -> f64 {
        0.0
    }

    fn add(sum: f64, sample: f32, weight: f64) -> f64 {
        sum + f64::from(sample) * weight
    }

    fn finish(sum: f64, _precision: u32) -> f32 {
        sum as f32
    }

    fn times_alpha(self, alpha: f32) -> f32 {
        self * alpha
    }

    fn divide_alpha(pixel: &mut [f32]) {
        let alpha = pixel.last().copied().unwrap_or(0.0);
        if alpha == 0.0 {
            pixel.fill(0.0);
            return;
        }
        let factor = 1.0 / alpha;
        let colors = pixel.len() - 1;
        for color in &mut pixel[..colors] {
            *color *= factor;
        }
    }
}

/// The samples that one output pixel is made of, in one direction.
struct Window<W> {
    start: usize,
    weights: Vec<W>,
}

pub struct Windows<S: Resample> {
    precision: u32,
    windows: Vec<Window<S::Weight>>,
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 { 1.0 } else { (x * PI).sin() / (x * PI) }
}

fn lanczos(x: f64) -> f64 {
    if x >= -3.0 && x < 3.0 { sinc(x) * sinc(x / 3.0) } else { 0.0 }
}

impl<S: Resample> Windows<S> {
    fn new(from: u32, to: u32) -> Windows<S> {
        let scale = f64::from(from) / f64::from(to);
        // The filter gets wider if the image gets smaller.
        let width = scale.max(1.0);
        let radius = 3.0 * width;
        let inverse = 1.0 / width;
        let mut windows: Vec<Window<f64>> = Vec::with_capacity(to as usize);
        let mut largest = 0.0f64;
        for i in 0..to {
            let center = (f64::from(i) + 0.5) * scale;
            let mut start = (center - radius).floor().max(0.0) as u32;
            let end = (center + radius).ceil().min(f64::from(from)) as u32;
            let middle = center - 0.5;
            let mut weights: Vec<f64> = Vec::with_capacity((end - start) as usize);
            let mut sum = 0.0;
            for x in start..end {
                let weight = lanczos((f64::from(x) - middle) * inverse);
                if weights.is_empty() && weight == 0.0 {
                    start += 1;
                } else {
                    weights.push(weight);
                    sum += weight;
                }
            }
            while weights.last() == Some(&0.0) {
                weights.pop();
            }
            if sum != 0.0 {
                for weight in &mut weights {
                    *weight /= sum;
                    largest = largest.max(*weight);
                }
            }
            windows.push(Window { start: start as usize, weights });
        }

        let precision = S::precision(largest);
        let convert = |window: Window<f64>| Window {
            start: window.start,
            weights: window.weights.into_iter().map(|w| S::weight(w, precision)).collect(),
        };
        Windows { precision, windows: windows.into_iter().map(convert).collect() }
    }
}

/// Resizes to another number of rows. `length` is how many samples a row has.
fn resize_columns<S: Sample + Resample>(src: &[S], length: usize, height: u32) -> Vec<S> {
    let windows: Windows<S> = Windows::new((src.len() / length) as u32, height);
    let precision = windows.precision;
    let mut out = vec![S::default(); length * height as usize];
    if S::has_kernels() {
        for (window, out) in windows.windows.iter().zip(out.chunks_exact_mut(length)) {
            let samples = &src[window.start * length..];
            S::columns_kernel(samples, window.weights.as_slice(), precision, out);
        }
        return out;
    }
    let mut sums = vec![S::start(precision); length];
    for (window, out) in windows.windows.iter().zip(out.chunks_exact_mut(length)) {
        sums.fill(S::start(precision));
        let samples = &src[window.start * length..];
        let (rows, weights) = (samples.chunks_exact(length * 4), window.weights.chunks_exact(4));
        let mut done = window.weights.len() / 4 * 4;
        for (rows, weights) in rows.zip(weights) {
            add_4_rows(sums.as_mut_slice(), rows, weights);
        }
        if let [first, second, ..] = window.weights[done..] {
            let rows = &samples[done * length..][..length * 2];
            add_2_rows(sums.as_mut_slice(), rows, first, second);
            done += 2;
        }
        if let [weight] = window.weights[done..] {
            add_row(sums.as_mut_slice(), &samples[done * length..][..length], weight);
        }
        for (out, sum) in out.iter_mut().zip(&sums) {
            *out = S::finish(*sum, precision);
        }
    }
    out
}

/// Adds a row times its weight to the sums. This and the loops below are functions of their own because
/// compilers make better vector code of them then.
#[inline(never)]
fn add_row<S: Sample + Resample>(sums: &mut [S::Sum], row: &[S], weight: S::Weight) {
    for (sum, sample) in sums.iter_mut().zip(row) {
        *sum = S::add(*sum, *sample, weight);
    }
}

/// The same for two rows that follow each other.
#[inline(never)]
fn add_2_rows<S: Sample + Resample>(sums: &mut [S::Sum], rows: &[S], first: S::Weight, second: S::Weight) {
    let (a, b) = rows.split_at(rows.len() / 2);
    for ((sum, a), b) in sums.iter_mut().zip(a).zip(b) {
        *sum = S::add(S::add(*sum, *a, first), *b, second);
    }
}

/// The same for four, which saves most of the work of keeping the sums.
#[inline(never)]
fn add_4_rows<S: Sample + Resample>(sums: &mut [S::Sum], rows: &[S], weights: &[S::Weight]) {
    let length = rows.len() / 4;
    let (a, rest) = rows.split_at(length);
    let (b, rest) = rest.split_at(length);
    let (c, d) = rest.split_at(length);
    let (wa, wb, wc, wd) = (weights[0], weights[1], weights[2], weights[3]);
    for ((((sum, a), b), c), d) in sums.iter_mut().zip(a).zip(b).zip(c).zip(d) {
        *sum = S::add(S::add(S::add(S::add(*sum, *a, wa), *b, wb), *c, wc), *d, wd);
    }
}

/// How many rows are resized together.
const ROWS: usize = 8;

/// Resizes the rows, each of which has `length` samples.
fn resize_rows<P: Pixel>(src: &[P::Subpixel], length: usize, width: u32) -> Vec<P::Subpixel>
where
    P::Subpixel: Resample,
{
    let channels = P::CHANNEL_COUNT;
    let windows: Windows<P::Subpixel> = Windows::new((length / channels) as u32, width);
    let new_length = width as usize * channels;
    let mut out = vec![P::Subpixel::default(); src.len() / length * new_length];
    if <P::Subpixel as Resample>::has_kernels()
        && <P::Subpixel as Resample>::rows_kernel(src, length, channels, &windows, &mut out)
    {
        return out;
    }

    let mut groups = src.chunks_exact(length * ROWS);
    let mut new_groups = out.chunks_exact_mut(new_length * ROWS);
    // A single row can be as large as any image, so there is only room for more if they are there.
    let room = if src.len() / length < ROWS { 0 } else { ROWS };
    let mut turned = Turned {
        from: vec![P::Subpixel::default(); length * room],
        to: vec![P::Subpixel::default(); new_length * room],
    };
    for (rows, out) in (&mut groups).zip(&mut new_groups) {
        match channels {
            1 => resize_group::<P::Subpixel, 1, 8>(rows, &windows, &mut turned, out),
            2 => resize_group::<P::Subpixel, 2, 16>(rows, &windows, &mut turned, out),
            3 => resize_group::<P::Subpixel, 3, 24>(rows, &windows, &mut turned, out),
            _ => resize_group::<P::Subpixel, 4, 32>(rows, &windows, &mut turned, out),
        }
    }

    let precision = windows.precision;
    let start = <P::Subpixel as Resample>::start(precision);
    let rows = groups.remainder().chunks_exact(length);
    for (row, out) in rows.zip(new_groups.into_remainder().chunks_exact_mut(new_length)) {
        for (window, out) in windows.windows.iter().zip(out.chunks_exact_mut(channels)) {
            let samples = &row[window.start * channels..];
            let sums = weigh_pixels(samples, channels, window.weights.as_slice(), start);
            for (out, sum) in out.iter_mut().zip(&sums) {
                *out = <P::Subpixel as Resample>::finish(*sum, precision);
            }
        }
    }
    out
}

/// Rows with the first pixels of all of them first, then the second ones and so on, so that what has the
/// same weight is next to each other: those that are resized, and what they become.
struct Turned<S> {
    from: Vec<S>,
    to: Vec<S>,
}

/// Resizes 8 rows of pixels with `N` samples. `LANES` is `8 * N`.
fn resize_group<S: Sample + Resample, const N: usize, const LANES: usize>(
    rows: &[S],
    windows: &Windows<S>,
    turned: &mut Turned<S>,
    out: &mut [S],
) {
    for (i, row) in rows.chunks_exact(rows.len() / ROWS).enumerate() {
        turn::<S, N, LANES>(row, &mut turned.from[i * N..]);
    }
    let start = S::start(windows.precision);
    for (window, out) in windows.windows.iter().zip(turned.to.chunks_exact_mut(LANES)) {
        let samples = &turned.from[window.start * LANES..];
        let sums = weigh_lanes::<S, LANES>(samples, window.weights.as_slice(), start);
        for (out, sum) in out.iter_mut().zip(&sums) {
            *out = S::finish(*sum, windows.precision);
        }
    }
    for (i, row) in out.chunks_exact_mut(out.len() / ROWS).enumerate() {
        turn_back::<S, N, LANES>(&turned.to[i * N..], row);
    }
}

/// Spreads the pixels of a row, one in `LANES` samples.
#[inline(never)]
fn turn<S: Sample + Resample, const N: usize, const LANES: usize>(row: &[S], turned: &mut [S]) {
    for (pixel, out) in row.chunks_exact(N).zip(turned.chunks_mut(LANES)) {
        for i in 0..N {
            out[i] = pixel[i];
        }
    }
}

#[inline(never)]
fn turn_back<S: Sample + Resample, const N: usize, const LANES: usize>(turned: &[S], row: &mut [S]) {
    for (pixel, out) in turned.chunks(LANES).zip(row.chunks_exact_mut(N)) {
        for i in 0..N {
            out[i] = pixel[i];
        }
    }
}

#[inline(never)]
fn weigh_lanes<S: Sample + Resample, const LANES: usize>(
    samples: &[S],
    weights: &[S::Weight],
    start: S::Sum,
) -> [S::Sum; LANES] {
    let mut sums = [start; LANES];
    for (samples, weight) in samples.chunks_exact(LANES).zip(weights) {
        let weight = *weight;
        for (sum, sample) in sums.iter_mut().zip(samples) {
            *sum = S::add(*sum, *sample, weight);
        }
    }
    sums
}

/// The weighted sums of each channel. They are not in one array while they grow, so that they can stay
/// in registers.
fn weigh_pixels<S: Sample + Resample>(
    samples: &[S],
    channels: usize,
    weights: &[S::Weight],
    start: S::Sum,
) -> [S::Sum; 4] {
    let (mut a, mut b, mut c, mut d) = (start, start, start, start);
    match channels {
        1 => {
            for (sample, weight) in samples.iter().zip(weights) {
                a = S::add(a, *sample, *weight);
            }
        }
        2 => {
            for (pixel, weight) in samples.chunks_exact(2).zip(weights) {
                a = S::add(a, pixel[0], *weight);
                b = S::add(b, pixel[1], *weight);
            }
        }
        3 => {
            for (pixel, weight) in samples.chunks_exact(3).zip(weights) {
                a = S::add(a, pixel[0], *weight);
                b = S::add(b, pixel[1], *weight);
                c = S::add(c, pixel[2], *weight);
            }
        }
        _ => {
            for (pixel, weight) in samples.chunks_exact(4).zip(weights) {
                a = S::add(a, pixel[0], *weight);
                b = S::add(b, pixel[1], *weight);
                c = S::add(c, pixel[2], *weight);
                d = S::add(d, pixel[3], *weight);
            }
        }
    }
    [a, b, c, d]
}

fn resize<P: Pixel>(src: &ImageBuffer<P>, dst: &mut ImageBuffer<P>, alpha: bool)
where
    P::Subpixel: Resample,
{
    let (from_width, from_height) = src.dimensions();
    let (width, height) = dst.dimensions();
    if from_width == 0 || from_height == 0 || width == 0 || height == 0 {
        return;
    }
    if (from_width, from_height) == (width, height) {
        dst.samples_mut().copy_from_slice(src.samples());
        return;
    }

    let channels = P::CHANNEL_COUNT;
    let length = from_width as usize * channels;
    let new_length = width as usize * channels;
    let mut multiplied: Vec<P::Subpixel> = Vec::new();
    let mut samples = src.samples();
    if alpha {
        if channels == 4 && <P::Subpixel as Resample>::has_kernels() {
            multiplied.resize(samples.len(), P::Subpixel::default());
            <P::Subpixel as Resample>::alpha_kernel(samples, &mut multiplied);
        } else {
            multiplied.reserve_exact(samples.len());
            for pixel in samples.chunks_exact(channels) {
                let alpha = pixel[channels - 1];
                for color in &pixel[..channels - 1] {
                    multiplied.push(color.times_alpha(alpha));
                }
                multiplied.push(alpha);
            }
        }
        samples = multiplied.as_slice();
    }

    let out = if from_width == width {
        resize_columns(samples, length, height)
    } else if from_height == height {
        resize_rows::<P>(samples, length, width)
    } else if <P::Subpixel as Resample>::COLUMNS_FIRST {
        let between = resize_columns(samples, length, height);
        resize_rows::<P>(between.as_slice(), length, width)
    } else {
        let between = resize_rows::<P>(samples, length, width);
        resize_columns(between.as_slice(), new_length, height)
    };
    let dst = dst.samples_mut();
    dst.copy_from_slice(out.as_slice());
    if alpha && channels == 4 && <P::Subpixel as Resample>::has_kernels() {
        <P::Subpixel as Resample>::divide_alpha_kernel(dst);
    } else if alpha {
        for pixel in dst.chunks_exact_mut(channels) {
            <P::Subpixel as Resample>::divide_alpha(pixel);
        }
    }
}
