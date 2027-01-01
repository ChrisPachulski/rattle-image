//! Pictures as large as those of a camera, and what is made of them.

use std::time::{Duration, Instant};

use rattle_image::codecs::jpeg::JpegEncoder;
use rattle_image::codecs::png::PngEncoder;
use rattle_image::codecs::webp::WebPEncoder;
use rattle_image::{
    ColorType, DynamicImage, Encoder, ExtendedColorType, ImageBuffer, ImageEncoder, ImageFormat,
    Resizer, Rgb, load_from_memory_with_format,
};

use crate::samples::{GIF, TIFF_FAX, TIFF_FLOATS, TIFF_LZW};
use crate::tools::{Checksum, Random, report};

const WIDTH: u32 = 4000;
const HEIGHT: u32 = 3000;

/// Slopes with some noise and hard edges, as RGB.
pub fn photo(width: u32, height: u32) -> Vec<u8> {
    let mut random = Random::new(4);
    let mut out = Vec::with_capacity(width as usize * height as usize * 3);
    for y in 0..height {
        for x in 0..width {
            let noise = (random.next() & 7) as u32;
            let edge = if (x / 97 + y / 61) % 5 == 0 { 90 } else { 0 };
            out.push((x / 16 + edge + noise) as u8);
            out.push((y / 12 + noise) as u8);
            out.push(((x + y) / 28 + edge) as u8);
        }
    }
    out
}

pub fn run() {
    let pixels = photo(WIDTH, HEIGHT);
    jpeg(pixels.as_slice());
    png(pixels.as_slice());
    webp(pixels.as_slice());
    decode("gif_decode", 2000, &GIF, ImageFormat::Gif);
    decode("bmp_decode", 10, bmp().as_slice(), ImageFormat::Bmp);
    decode("tiff_decode_lzw", 2000, &TIFF_LZW, ImageFormat::Tiff);
    decode("tiff_decode_floats", 2000, &TIFF_FLOATS, ImageFormat::Tiff);
    decode("tiff_decode_fax", 2000, &TIFF_FAX, ImageFormat::Tiff);
    decode("tiff_decode_cmyk", 10, cmyk_tiff().as_slice(), ImageFormat::Tiff);
    resize(pixels);
}

/// To two widths.
fn resize(pixels: Vec<u8>) {
    let image: ImageBuffer<Rgb<u8>> =
        ImageBuffer::from_raw(WIDTH, HEIGHT, pixels).expect("has all pixels");
    let image = DynamicImage::ImageRgb8(image);
    let mut spent = Duration::ZERO;
    let mut resized = Checksum::new();
    for (width, height) in [(780, 585), (185, 139)] {
        let start = Instant::now();
        let mut small = DynamicImage::new(width, height, ColorType::Rgb8);
        Resizer::new().resize(&image, &mut small, None).expect("the same type");
        spent += start.elapsed();
        resized.add_bytes(small.into_bytes().as_slice());
    }
    report("resize_4000x3000", 2, spent, resized);

    // Many sizes, because the weights come from sines that two compilers may round differently.
    let mut random = Random::new(5);
    let mut spent = Duration::ZERO;
    let mut resized = Checksum::new();
    for width in 93..1593u32 {
        let row: Vec<u8> = (0..width).map(|_| random.next() as u8).collect();
        let row = ImageBuffer::from_raw(width, 1, row).expect("has all pixels");
        let start = Instant::now();
        let mut small = DynamicImage::new(92, 1, ColorType::L8);
        let row = DynamicImage::ImageLuma8(row);
        Resizer::new().resize(&row, &mut small, None).expect("the same type");
        spent += start.elapsed();
        resized.add_bytes(small.into_bytes().as_slice());
    }
    report("resize_rows_to_92", 1500, spent, resized);
}

fn png(pixels: &[u8]) {
    let start = Instant::now();
    let mut file: Vec<u8> = Vec::new();
    PngEncoder::new(&mut file)
        .write_image(pixels, WIDTH, HEIGHT, ExtendedColorType::Rgb8)
        .expect("encodes");
    let spent = start.elapsed();
    let mut written = Checksum::new();
    written.add_bytes(file.as_slice());
    report("png_encode_4000x3000", 1, spent, written);

    decode("png_decode_4000x3000", 1, file.as_slice(), ImageFormat::Png);
}

fn jpeg(pixels: &[u8]) {
    let start = Instant::now();
    let mut file: Vec<u8> = Vec::new();
    JpegEncoder::new_with_quality(&mut file, 85)
        .encode(pixels, WIDTH, HEIGHT, ExtendedColorType::Rgb8)
        .expect("encodes");
    let mut written = Checksum::new();
    let spent = start.elapsed();
    written.add_bytes(file.as_slice());
    report("jpeg_encode_4000x3000", 1, spent, written);

    decode("jpeg_decode_4000x3000", 1, file.as_slice(), ImageFormat::Jpeg);
    decode("jpeg_decode_progressive", 2000, &PROGRESSIVE, ImageFormat::Jpeg);
}

/// Lossy, which is libwebp's work, and a smaller picture without loss.
fn webp(pixels: &[u8]) {
    let start = Instant::now();
    let file = Encoder::from_rgb(pixels, WIDTH, HEIGHT).encode_simple(false, 80.0);
    let file = file.expect("encodes").to_vec();
    let spent = start.elapsed();
    let mut written = Checksum::new();
    written.add_bytes(file.as_slice());
    report("webp_encode_4000x3000", 1, spent, written);
    decode("webp_decode_4000x3000", 1, file.as_slice(), ImageFormat::WebP);

    let pixels = photo(1000, 750);
    let start = Instant::now();
    let mut file: Vec<u8> = Vec::new();
    WebPEncoder::new_lossless(&mut file)
        .encode(pixels.as_slice(), 1000, 750, ExtendedColorType::Rgb8)
        .expect("encodes");
    let spent = start.elapsed();
    let mut written = Checksum::new();
    written.add_bytes(file.as_slice());
    report("webp_encode_lossless", 1, spent, written);
    decode("webp_decode_lossless", 1, file.as_slice(), ImageFormat::WebP);
}

/// 1001 by 749 pixels of 24 bits. The header is that of the first BMPs.
fn bmp() -> Vec<u8> {
    let mut out = b"BM".to_vec();
    for number in [0u32, 0, 26, 12, 749 << 16 | 1001, 24 << 16 | 1] {
        out.extend_from_slice(&number.to_le_bytes());
    }
    for row in photo(1001, 749).chunks_exact(1001 * 3) {
        out.extend_from_slice(row);
        out.push(0);
    }
    out
}

/// 1000 by 750 pixels of cyan, magenta, yellow and black, not compressed.
fn cmyk_tiff() -> Vec<u8> {
    let mut out = b"II*\0".to_vec();
    let entries: [[u32; 2]; 8] = [
        [256, 1000],
        [257, 750],
        [258, 8],
        [259, 1],
        [262, 5],
        [273, 8 + 2 + 8 * 12 + 4],
        [277, 4],
        [279, 3_000_000],
    ];
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    for [tag, value] in entries {
        for number in [4 << 16 | tag, 1, value] {
            out.extend_from_slice(&number.to_le_bytes());
        }
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(photo(1000, 1000).as_slice());
    out
}

fn decode(name: &str, times: usize, file: &[u8], format: ImageFormat) {
    let mut spent = Duration::ZERO;
    let mut read = Checksum::new();
    for _ in 0..times {
        let start = Instant::now();
        let image = load_from_memory_with_format(file, format).expect("decodes");
        spent += start.elapsed();
        read.add(u64::from(image.width()));
        read.add_bytes(image.into_bytes().as_slice());
    }
    report(name, times, spent, read);
}

/// 37 by 29 pixels with half as much colour both ways, in ten scans. libjpeg made it.
const PROGRESSIVE: [u8; 596] = [
    255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 255, 219, 1, 4, 16, 0,
    23, 0, 23, 0, 23, 0, 23, 0, 24, 0, 23, 0, 26, 0, 28, 0, 28, 0, 26, 0, 36, 0, 38, 0, 34, 0, 38,
    0, 36, 0, 53, 0, 48, 0, 44, 0, 44, 0, 48, 0, 53, 0, 80, 0, 57, 0, 61, 0, 57, 0, 61, 0, 57, 0,
    80, 0, 121, 0, 75, 0, 88, 0, 75, 0, 75, 0, 88, 0, 75, 0, 121, 0, 107, 0, 129, 0, 105, 0, 98, 0,
    105, 0, 129, 0, 107, 0, 192, 0, 151, 0, 133, 0, 133, 0, 151, 0, 192, 0, 222, 0, 186, 0, 176, 0,
    186, 0, 222, 1, 12, 0, 240, 0, 240, 1, 12, 1, 82, 1, 65, 1, 82, 1, 186, 1, 186, 2, 82, 17, 0,
    23, 0, 23, 0, 23, 0, 23, 0, 24, 0, 23, 0, 26, 0, 28, 0, 28, 0, 26, 0, 36, 0, 38, 0, 34, 0, 38,
    0, 36, 0, 53, 0, 48, 0, 44, 0, 44, 0, 48, 0, 53, 0, 80, 0, 57, 0, 61, 0, 57, 0, 61, 0, 57, 0,
    80, 0, 121, 0, 75, 0, 88, 0, 75, 0, 75, 0, 88, 0, 75, 0, 121, 0, 107, 0, 129, 0, 105, 0, 98, 0,
    105, 0, 129, 0, 107, 0, 192, 0, 151, 0, 133, 0, 133, 0, 151, 0, 192, 0, 222, 0, 186, 0, 176, 0,
    186, 0, 222, 1, 12, 0, 240, 0, 240, 1, 12, 1, 82, 1, 65, 1, 82, 1, 186, 1, 186, 2, 82, 255,
    194, 0, 17, 8, 0, 29, 0, 37, 3, 1, 34, 0, 2, 17, 1, 3, 17, 1, 255, 196, 0, 48, 0, 1, 1, 1, 1,
    1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 4, 0, 2, 6, 1, 0, 1, 5, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 1, 0, 2, 3, 4, 5, 6, 255, 218, 0, 12, 3, 1, 0, 2, 16, 3, 16, 0, 0, 0, 243, 110, 245, 33,
    43, 212, 143, 210, 159, 91, 153, 122, 74, 123, 120, 184, 177, 103, 104, 244, 231, 215, 97, 123,
    255, 196, 0, 27, 16, 0, 3, 1, 0, 3, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 17, 18, 33,
    49, 255, 218, 0, 8, 1, 1, 0, 1, 63, 0, 156, 201, 200, 156, 137, 196, 88, 17, 153, 25, 10, 18,
    38, 41, 139, 20, 70, 98, 142, 17, 25, 10, 27, 248, 44, 165, 25, 202, 20, 174, 199, 85, 226, 20,
    164, 145, 57, 207, 7, 255, 196, 0, 31, 17, 0, 2, 2, 2, 1, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
    2, 0, 3, 17, 18, 65, 34, 49, 50, 81, 146, 255, 218, 0, 8, 1, 2, 1, 1, 63, 0, 173, 119, 140, 41,
    83, 174, 11, 55, 161, 58, 57, 164, 125, 196, 176, 165, 25, 94, 236, 112, 12, 103, 208, 50, 140,
    128, 190, 71, 147, 21, 108, 32, 97, 43, 196, 255, 196, 0, 25, 17, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 3, 0, 1, 33, 50, 97, 255, 218, 0, 8, 1, 3, 1, 1, 63, 0, 38, 133, 182, 198,
    231, 168, 151, 176, 173, 141, 247, 111, 255, 217,
];
