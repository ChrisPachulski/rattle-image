//! What rattle_image does with pixels, against image 0.25.10: conversions, thumbnails, turning and JPEG
//! encoding.

use oracle_image::Random;
use oracle_image::images::{length, picture};

const COLORS: usize = 10;

/// The same picture for each crate, of any type.
macro_rules! build {
    ($name:ident, $image:ident) => {
        fn $name(
            color: usize,
            w: u32,
            h: u32,
            bytes: &[u8],
            floats: &[f32],
        ) -> $image::DynamicImage {
            use $image::{DynamicImage as D, ImageBuffer};
            let eight = |n: usize| bytes[..w as usize * h as usize * n].to_vec();
            let sixteen = |n: usize| -> Vec<u16> {
                let len = w as usize * h as usize * n * 2;
                bytes[..len].chunks(2).map(|b| u16::from_ne_bytes([b[0], b[1]])).collect()
            };
            let float = |n: usize| floats[..w as usize * h as usize * n].to_vec();
            match color {
                0 => D::ImageLuma8(ImageBuffer::from_raw(w, h, eight(1)).unwrap()),
                1 => D::ImageLumaA8(ImageBuffer::from_raw(w, h, eight(2)).unwrap()),
                2 => D::ImageRgb8(ImageBuffer::from_raw(w, h, eight(3)).unwrap()),
                3 => D::ImageRgba8(ImageBuffer::from_raw(w, h, eight(4)).unwrap()),
                4 => D::ImageLuma16(ImageBuffer::from_raw(w, h, sixteen(1)).unwrap()),
                5 => D::ImageLumaA16(ImageBuffer::from_raw(w, h, sixteen(2)).unwrap()),
                6 => D::ImageRgb16(ImageBuffer::from_raw(w, h, sixteen(3)).unwrap()),
                7 => D::ImageRgba16(ImageBuffer::from_raw(w, h, sixteen(4)).unwrap()),
                8 => D::ImageRgb32F(ImageBuffer::from_raw(w, h, float(3)).unwrap()),
                _ => D::ImageRgba32F(ImageBuffer::from_raw(w, h, float(4)).unwrap()),
            }
        }
    };
}
build!(ours, rattle_image);
build!(theirs, image);

struct Pictures {
    random: Random,
}

impl Pictures {
    fn next(&mut self) -> (rattle_image::DynamicImage, image::DynamicImage, String) {
        let random = &mut self.random;
        let (w, h) = (length(random), length(random));
        let color = random.below(COLORS as u64) as usize;
        let bytes = picture(random, w, h, 8);
        let floats: Vec<f32> = (0..w as usize * h as usize * 4)
            .map(|_| match random.below(200) {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => -0.5,
                3 => f32::from_bits(random.next() as u32),
                4 => 1.0,
                _ => random.below(1 << 20) as f32 / 1_000_000.0,
            })
            .collect();
        let ours = ours(color, w, h, &bytes, &floats);
        let theirs = theirs(color, w, h, &bytes, &floats);
        let name = format!("{:?} {w}x{h}", theirs.color());
        (ours, theirs, name)
    }
}

#[track_caller]
fn same(ours: rattle_image::DynamicImage, theirs: image::DynamicImage, name: &str) {
    assert_eq!((ours.width(), ours.height()), (theirs.width(), theirs.height()), "{name}");
    assert_eq!(format!("{:?}", ours.color()), format!("{:?}", theirs.color()), "{name}");
    let floats = format!("{:?}", ours.color()).ends_with("32F");
    let (ours, theirs) = (ours.into_bytes(), theirs.into_bytes());
    if ours == theirs {
        return;
    }
    assert!(floats, "{name}: the pixels differ");
    // Which bits a sum with NaN has depends on what the compiler made of it.
    for (i, (a, b)) in ours.chunks(4).zip(theirs.chunks(4)).enumerate() {
        let (x, y) =
            (f32::from_ne_bytes(a.try_into().unwrap()), f32::from_ne_bytes(b.try_into().unwrap()));
        assert!(a == b || x.is_nan() && y.is_nan(), "{name}: sample {i} is {x:?}, not {y:?}");
    }
}

#[test]
fn conversions_thumbnails_and_turning() {
    const SEED: u64 = 51;
    const PICTURES: usize = 20_000;
    let mut pictures = Pictures { random: Random::new(SEED) };
    for _ in 0..PICTURES {
        let (ours, theirs, name) = pictures.next();
        assert_eq!(ours.to_rgb8().into_raw(), theirs.to_rgb8().into_raw(), "{name} to rgb8");
        assert_eq!(ours.to_rgba8().into_raw(), theirs.to_rgba8().into_raw(), "{name} to rgba8");

        let random = &mut pictures.random;
        let (w, h) = if random.chance(2) {
            (32, 32)
        } else {
            (random.range(1, 100) as u32, random.range(1, 100) as u32)
        };
        same(ours.thumbnail(w, h), theirs.thumbnail(w, h), &format!("{name} thumbnail {w}x{h}"));

        for value in 0..10 {
            let turn = image::metadata::Orientation::from_exif(value);
            let our_turn = rattle_image::metadata::Orientation::from_exif(value);
            assert_eq!(format!("{turn:?}"), format!("{our_turn:?}"));
            if let (Some(turn), Some(our_turn)) = (turn, our_turn) {
                let (mut ours, mut theirs) = (ours.clone(), theirs.clone());
                ours.apply_orientation(our_turn);
                theirs.apply_orientation(turn);
                same(ours, theirs, &format!("{name} {turn:?}"));
            }
        }
    }
    println!("pictures, seed {SEED}: {PICTURES}");
}

#[test]
fn writes_the_same_png() {
    use rattle_image::ImageEncoder as _;
    const SEED: u64 = 53;
    const PICTURES: usize = 20_000;
    let mut pictures = Pictures { random: Random::new(SEED) };
    for _ in 0..PICTURES {
        let (ours, theirs, name) = pictures.next();
        let mut a = std::io::Cursor::new(Vec::new());
        let mut b = std::io::Cursor::new(Vec::new());
        let a_result = ours.write_to(&mut a, rattle_image::ImageFormat::Png);
        let b_result = theirs.write_to(&mut b, image::ImageFormat::Png);
        let (a_result, b_result) =
            (a_result.map_err(|e| e.to_string()), b_result.map_err(|e| e.to_string()));
        assert_eq!(a_result, b_result, "{name}");
        assert!(a.into_inner() == b.into_inner(), "{name}");

        // A profile is compressed differently, but has to be read back.
        let random = &mut pictures.random;
        let len = random.range(1, 3000) as usize;
        let (icc, exif) = (random.bytes(len), random.bytes(len % 50));
        let mut file = Vec::new();
        let mut encoder = rattle_image::codecs::png::PngEncoder::new(&mut file);
        encoder.set_icc_profile(icc.clone()).unwrap();
        encoder.set_exif_metadata(exif.clone()).unwrap();
        encoder.write_image(&[1, 2, 3], 1, 1, rattle_image::ExtendedColorType::Rgb8).unwrap();
        let mut decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&file)).unwrap();
        assert_eq!(image::ImageDecoder::icc_profile(&mut decoder).unwrap(), Some(icc));
        let read = image::ImageDecoder::exif_metadata(&mut decoder).unwrap();
        assert_eq!(read, Some(exif).filter(|exif| !exif.is_empty()));
    }
    println!("png encoder, seed {SEED}: {PICTURES} pictures");
}

#[test]
fn writes_the_same_webp() {
    use rattle_image::ImageEncoder as _;
    use image::ImageEncoder as _;
    const SEED: u64 = 54;
    const PICTURES: usize = 20_000;
    let mut pictures = Pictures { random: Random::new(SEED) };
    for i in 0..PICTURES {
        let (ours, theirs, name) = pictures.next();
        let mut a = std::io::Cursor::new(Vec::new());
        let mut b = std::io::Cursor::new(Vec::new());
        ours.write_to(&mut a, rattle_image::ImageFormat::WebP).unwrap();
        theirs.write_to(&mut b, image::ImageFormat::WebP).unwrap();
        assert!(a.into_inner() == b.into_inner(), "{name}");

        // Differences from the pixel above of which each is half as common as the one before, which
        // makes codes that are too long at first.
        let random = &mut pictures.random;
        let (w, h) = (random.range(1, 400) as u32, random.range(1, 400) as u32);
        let channels = random.range(1, 4) as usize;
        let row = w as usize * channels;
        let mut pixels = vec![0u8; row * h as usize];
        for at in 0..pixels.len() {
            let above = if at >= row { pixels[at - row] } else { 0 };
            let noise = channels == 4 && at % channels == 3 && w % 2 == 0;
            let difference =
                if noise { random.next() } else { u64::from(random.next().trailing_zeros()) * 37 };
            pixels[at] = above.wrapping_add(difference as u8);
        }
        if channels > 2 {
            for pixel in pixels.chunks_mut(channels) {
                pixel[0] = pixel[0].wrapping_add(pixel[1]);
                pixel[2] = pixel[2].wrapping_add(pixel[1]);
            }
        }
        let (icc, exif) = if i % 3 == 0 {
            (random.bytes(i % 7), random.bytes(i % 5))
        } else {
            (Vec::new(), Vec::new())
        };
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let mut encoder = rattle_image::codecs::webp::WebPEncoder::new_lossless(&mut a);
        encoder.set_icc_profile(icc.clone()).unwrap();
        encoder.set_exif_metadata(exif.clone()).unwrap();
        let color = [
            rattle_image::ExtendedColorType::L8,
            rattle_image::ExtendedColorType::La8,
            rattle_image::ExtendedColorType::Rgb8,
            rattle_image::ExtendedColorType::Rgba8,
        ][channels - 1];
        encoder.write_image(&pixels, w, h, color).unwrap();
        let mut encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut b);
        encoder.set_icc_profile(icc).unwrap();
        encoder.set_exif_metadata(exif).unwrap();
        let color = [
            image::ExtendedColorType::L8,
            image::ExtendedColorType::La8,
            image::ExtendedColorType::Rgb8,
            image::ExtendedColorType::Rgba8,
        ][channels - 1];
        encoder.write_image(&pixels, w, h, color).unwrap();
        assert!(a == b, "{w}x{h} with {channels} channels and few colours");
    }
    println!("webp encoder, seed {SEED}: {PICTURES} pictures twice");
}

#[test]
fn writes_the_same_jpeg() {
    use rattle_image::ImageEncoder as _;
    use image::ImageEncoder as _;
    const SEED: u64 = 52;
    const PICTURES: usize = 20_000;
    let mut pictures = Pictures { random: Random::new(SEED) };
    for i in 0..PICTURES {
        let (ours, theirs, name) = pictures.next();
        let mut a = std::io::Cursor::new(Vec::new());
        let mut b = std::io::Cursor::new(Vec::new());
        ours.write_to(&mut a, rattle_image::ImageFormat::Jpeg).unwrap();
        theirs.write_to(&mut b, image::ImageFormat::Jpeg).unwrap();
        assert!(a.into_inner() == b.into_inner(), "{name}");

        let random = &mut pictures.random;
        let quality = random.range(0, 101) as u8;
        let len = if i % 100 == 0 { random.range(1, 200_000) } else { random.range(0, 50) };
        let (icc, exif) = (random.bytes(len as usize), random.bytes(len as usize % 60_000));
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let mut encoder = rattle_image::codecs::jpeg::JpegEncoder::new_with_quality(&mut a, quality);
        encoder.set_icc_profile(icc.clone()).unwrap();
        encoder.set_exif_metadata(exif.clone()).unwrap();
        let (w, h) = (ours.width(), ours.height());
        let pixels = ours.into_rgb8().into_raw();
        encoder.write_image(&pixels, w, h, rattle_image::ExtendedColorType::Rgb8).unwrap();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut b, quality);
        encoder.set_icc_profile(icc).unwrap();
        encoder.set_exif_metadata(exif).unwrap();
        encoder.write_image(&pixels, w, h, image::ExtendedColorType::Rgb8).unwrap();
        assert!(a == b, "{name} quality {quality} metadata {len}");
    }
    println!("jpeg encoder, seed {SEED}: {PICTURES} pictures twice");
}
