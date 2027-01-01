//! Every format in sizes up to 4096 by 4096, from the encoders that programs commonly use.

use std::io::Cursor;

use image::codecs::{gif, jpeg, png, webp};
use image::{ExtendedColorType, ImageEncoder};
use jpeg_encoder::SamplingFactor;
use oracle_image::images::{Counts, compare, picture};
use oracle_image::verdicts::{Verdicts, judge};
use oracle_image::{Random, mutate};

fn size(random: &mut Random, i: u64) -> (u32, u32) {
    match i {
        0 => (4096, 4096),
        1 => (1, 1),
        2 => (4096, 1),
        3 => (1, 4096),
        _ => (random.range(1, 4096) as u32, random.range(1, 4096) as u32),
    }
}

/// The file that image writes, after checking that rattle_image writes the same.
fn encode(name: &str, theirs: Vec<u8>, ours: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut out = Vec::new();
    ours(&mut out);
    assert!(out == theirs, "{name}: the files differ");
    theirs
}

fn files(random: &mut Random, w: u32, h: u32) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let rgb = picture(random, w, h, 3);
    let rgba = picture(random, w, h, 4);
    let grey = picture(random, w, h, 1);
    let mut add = |name: &str, bytes: Vec<u8>| files.push((format!("{name} {w}x{h}"), bytes));

    let quality = random.range(1, 100) as u8;
    for (name, pixels, color, our_color) in [
        ("rgb", &rgb, ExtendedColorType::Rgb8, rattle_image::ExtendedColorType::Rgb8),
        ("rgba", &rgba, ExtendedColorType::Rgba8, rattle_image::ExtendedColorType::Rgba8),
        ("grey", &grey, ExtendedColorType::L8, rattle_image::ExtendedColorType::L8),
    ] {
        use rattle_image::ImageEncoder as _;
        use rattle_image::codecs as ours;
        if name != "rgba" {
            let mut out = Vec::new();
            jpeg::JpegEncoder::new_with_quality(&mut out, quality)
                .encode(pixels, w, h, color)
                .unwrap();
            let out = encode(&format!("jpeg {name}"), out, |out| {
                ours::jpeg::JpegEncoder::new_with_quality(out, quality)
                    .encode(pixels, w, h, our_color)
                    .unwrap();
            });
            add(&format!("jpeg {name}"), out);
        }
        let mut out = Vec::new();
        png::PngEncoder::new(&mut out).write_image(pixels, w, h, color).unwrap();
        let out = encode(&format!("png {name}"), out, |out| {
            ours::png::PngEncoder::new(out).write_image(pixels, w, h, our_color).unwrap();
        });
        add(&format!("png {name}"), out);
        let mut out = Vec::new();
        webp::WebPEncoder::new_lossless(&mut out).encode(pixels, w, h, color).unwrap();
        let out = encode(&format!("lossless webp {name}"), out, |out| {
            ours::webp::WebPEncoder::new_lossless(out).encode(pixels, w, h, our_color).unwrap();
        });
        add(&format!("lossless webp {name}"), out);
        let mut out = Vec::new();
        image::codecs::bmp::BmpEncoder::new(&mut out).encode(pixels, w, h, color).unwrap();
        add(&format!("bmp {name}"), out);
        let mut out = Cursor::new(Vec::new());
        image::codecs::tiff::TiffEncoder::new(&mut out).write_image(pixels, w, h, color).unwrap();
        add(&format!("tiff {name}"), out.into_inner());
    }

    for (sampling, progressive) in [
        (SamplingFactor::F_1_1, true),
        (SamplingFactor::F_2_2, false),
        (SamplingFactor::F_2_1, true),
    ] {
        let mut out = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut out, quality);
        encoder.set_sampling_factor(sampling);
        encoder.set_progressive(progressive);
        encoder.encode(&rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
        add(&format!("jpeg {sampling:?} progressive {progressive}"), out);
    }
    let quality = quality as f32;
    let lossy = ::webp::Encoder::from_rgb(&rgb, w, h).encode_simple(false, quality).unwrap();
    let ours = rattle_image::Encoder::from_rgb(&rgb, w, h).encode_simple(false, quality).unwrap();
    assert!(lossy.to_vec() == ours.to_vec(), "lossy webp {w}x{h}: the files differ");
    add("webp", lossy.to_vec());
    let lossy = ::webp::Encoder::from_rgba(&rgba, w, h).encode_simple(false, quality).unwrap();
    add("webp with alpha", lossy.to_vec());

    let mut out = Vec::new();
    gif::GifEncoder::new_with_speed(&mut out, 30)
        .encode(&rgb, w, h, ExtendedColorType::Rgb8)
        .unwrap();
    add("gif", out);
    files
}

#[test]
fn large_pictures() {
    const SEED: u64 = 121;
    let sizes: u64 = std::env::var("SIZES").map_or(8, |n| n.parse().unwrap());
    let mut random = Random::new(SEED);
    let mut whole = Counts::default();
    let mut damaged = Counts::default();
    let mut damaged_webps = Verdicts::default();
    for i in 0..sizes {
        let (w, h) = size(&mut random, i);
        for (name, bytes) in files(&mut random, w, h) {
            compare(&mut whole, &bytes, || name.clone());
            let broken = mutate(&mut random, &bytes);
            if name.contains("webp") {
                judge(&mut damaged_webps, &broken);
            } else {
                compare(&mut damaged, &broken, || format!("damaged {name}"));
            }
        }
    }
    println!("large, seed {SEED}, {sizes} sizes: whole {whole:?}, damaged {damaged:?} and WebP {damaged_webps:?}");
}
