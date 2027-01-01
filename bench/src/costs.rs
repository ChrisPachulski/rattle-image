//! What the time and the memory of some workloads goes to: faults of pages, time in the system and in the
//! program, and the most memory that was resident. These are measurements beside the bench, not part of it.
//!
//! `bench_image costs` measures all workloads and `bench_image costs <name>` one of them, for a profiler.
//! `bench_image costs <path>` measures the memory for decoding and resizing one picture. All of it is what
//! Linux says in /proc/self.

use std::io::Cursor;
use std::time::Instant;

use rattle_image::codecs::jpeg::JpegEncoder;
use rattle_image::codecs::png::PngEncoder;
use rattle_image::codecs::webp::WebPEncoder;
use rattle_image::{
    ColorType, DynamicImage, Encoder, ExtendedColorType, ImageBuffer, ImageEncoder, ImageReader,
    Resizer, Rgb,
};

use super::pictures::photo;
use super::samples::TIFF_FLOATS;

const WIDTH: u32 = 4000;
const HEIGHT: u32 = 3000;

/// Faults without reading from a disk, and hundredths of a second in the program and in the system.
fn used() -> [u64; 3] {
    let stat = std::fs::read_to_string("/proc/self/stat").expect("reads");
    let after = stat.rfind(')').expect("has a name") + 2;
    let fields: Vec<&str> = stat[after..].split(' ').collect();
    [7usize, 11, 12].map(|i| fields[i].parse().expect("a number"))
}

fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("reads");
    let line = status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))
        .expect("has a peak");
    let number = line.split_whitespace().nth(1).expect("has a number");
    number.parse().expect("a number")
}

fn decode(file: &[u8]) -> DynamicImage {
    let reader = ImageReader::new(Cursor::new(file)).with_guessed_format();
    reader.expect("reads").decode().expect("decodes")
}

fn resize(image: &DynamicImage, width: u32) -> DynamicImage {
    let height = (image.height() * width + image.width() / 2) / image.width();
    let mut small = DynamicImage::new(width, height, image.color());
    Resizer::new()
        .resize(image, &mut small, None)
        .expect("the same type");
    small
}

/// Everything is for one time that the work is done.
fn measure<T>(name: &str, times: u32, work: impl Fn() -> T) {
    if std::env::args().nth(2).is_some_and(|wanted| wanted != name) {
        return;
    }
    let mut least = f64::MAX;
    let before = used();
    for _ in 0..times {
        let start = Instant::now();
        let made = work();
        least = least.min(start.elapsed().as_nanos() as f64 / 1e6);
        drop(made);
    }
    let after = used();
    let each = |i: usize| (after[i] - before[i]) as f64 / f64::from(times);
    println!(
        "{} times {} least_ms {:.3} faults {:.1} user_ms {:.3} system_ms {:.3}",
        name,
        times,
        least,
        each(0),
        each(1) * 10.0,
        each(2) * 10.0
    );
}

fn png(pixels: &[u8], width: u32, height: u32, color: ExtendedColorType) -> Vec<u8> {
    let mut file: Vec<u8> = Vec::new();
    PngEncoder::new(&mut file)
        .write_image(pixels, width, height, color)
        .expect("encodes");
    file
}

fn workloads() {
    let pixels = photo(WIDTH, HEIGHT);
    let mut file: Vec<u8> = Vec::new();
    JpegEncoder::new_with_quality(&mut file, 85)
        .encode(pixels.as_slice(), WIDTH, HEIGHT, ExtendedColorType::Rgb8)
        .expect("encodes");
    measure("jpeg_decode_4000x3000", 30, || decode(file.as_slice()));
    let file = png(pixels.as_slice(), WIDTH, HEIGHT, ExtendedColorType::Rgb8);
    measure("png_decode_4000x3000", 30, || decode(file.as_slice()));
    measure("png_encode_4000x3000", 10, || {
        png(pixels.as_slice(), WIDTH, HEIGHT, ExtendedColorType::Rgb8)
    });
    let small = photo(1000, 750);
    measure("webp_encode_lossless", 100, || {
        let mut file: Vec<u8> = Vec::new();
        WebPEncoder::new_lossless(&mut file)
            .encode(small.as_slice(), 1000, 750, ExtendedColorType::Rgb8)
            .expect("encodes");
        file
    });
    let file = Encoder::from_rgb(pixels.as_slice(), WIDTH, HEIGHT).encode_simple(false, 80.0);
    let file = file.expect("encodes").to_vec();
    measure("webp_decode_4000x3000", 15, || decode(file.as_slice()));

    let mut faded: Vec<u8> = Vec::new();
    for (i, pixel) in photo(1000, 1500).chunks_exact(3).enumerate() {
        faded.extend_from_slice(pixel);
        faded.push((i % 1000).min(255) as u8);
    }
    let file = png(faded.as_slice(), 1000, 1500, ExtendedColorType::Rgba8);
    measure("png_decode_alpha_1000x1500", 100, || {
        decode(file.as_slice())
    });
    measure("tiff_decode_floats", 40_000, || decode(&TIFF_FLOATS));

    let image: ImageBuffer<Rgb<u8>> =
        ImageBuffer::from_raw(WIDTH, HEIGHT, pixels).expect("has all pixels");
    let image = DynamicImage::ImageRgb8(image);
    measure("resize_4000x3000_to_780", 50, || resize(&image, 780));
    measure("resize_4000x3000_to_185", 50, || resize(&image, 185));
    measure("new_4000x3000", 100, || {
        DynamicImage::new(WIDTH, HEIGHT, ColorType::Rgb8)
    });
}

pub fn run(picture: Option<String>) {
    let Some(picture) = picture.filter(|name| name.contains('/')) else {
        return workloads();
    };
    let file = std::fs::read(picture).expect("reads");
    let start = peak();
    let image = decode(file.as_slice());
    let decoded = peak();
    let small = resize(&image, 780);
    println!(
        "{}x{} to {}x{} peak_kib start {} decoded {} resized {}",
        image.width(),
        image.height(),
        small.width(),
        small.height(),
        start,
        decoded,
        peak()
    );
}
