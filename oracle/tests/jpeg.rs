//! The JPEG decoder of rattle_image against image 0.25.10 with zune-jpeg 0.5.19.

use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use oracle_image::images::{Counts, compare, guarded, length, picture};
use oracle_image::jpegs::{damage_segments, lossless, sequential};
use oracle_image::{Random, mutate};

/// A TIFF header with one entry: the orientation.
fn exif(random: &mut Random) -> Vec<u8> {
    let value = random.below(10) as u8;
    if random.chance(2) {
        [b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".as_slice(), &[value, 0, 0, 0]].concat()
    } else {
        [b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".as_slice(), &[0, value, 0, 0]].concat()
    }
}

/// From the jpeg-encoder crate: every colour space, restart intervals, metadata.
fn by_jpeg_encoder(random: &mut Random) -> (Vec<u8>, String) {
    let (w, h) = (length(random), length(random));
    let (color, channels) = [
        (ColorType::Luma, 1),
        (ColorType::Rgb, 3),
        (ColorType::Ycbcr, 3),
        (ColorType::Cmyk, 4),
        (ColorType::CmykAsYcck, 4),
        (ColorType::Ycck, 4),
    ][random.below(6) as usize];
    let sampling = [
        SamplingFactor::F_1_1,
        SamplingFactor::F_2_1,
        SamplingFactor::F_1_2,
        SamplingFactor::F_2_2,
        SamplingFactor::F_4_1,
        SamplingFactor::F_4_2,
        SamplingFactor::F_1_4,
        SamplingFactor::F_2_4,
    ][random.below(8) as usize];
    let quality = random.range(1, 100) as u8;
    let progressive = random.chance(3);
    let restart = if random.chance(3) { random.range(1, 12) as u16 } else { 0 };
    let mut name = format!("jpeg-encoder {w}x{h} {color:?} {sampling:?} quality {quality}");
    name += &format!(" progressive {progressive} restart {restart}");

    let pixels = picture(random, w, h, channels);
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, quality);
    encoder.set_sampling_factor(sampling);
    encoder.set_optimized_huffman_tables(random.chance(2));
    encoder.set_progressive(progressive);
    if progressive {
        encoder.set_progressive_scans(random.range(2, 64) as u8);
    }
    if restart > 0 {
        encoder.set_restart_interval(restart);
    }
    if random.chance(3) {
        encoder.add_exif_metadata(&exif(random)).unwrap();
    }
    if random.chance(4) {
        let len = random.range(1, 300) as usize;
        encoder.add_icc_profile(&random.bytes(len)).unwrap();
    }
    encoder.encode(&pixels, w as u16, h as u16, color).unwrap();
    (out, name)
}

/// From mozjpeg, which is libjpeg: scans that refine earlier ones, and any sampling factors.
fn by_mozjpeg(random: &mut Random) -> Option<(Vec<u8>, String)> {
    use mozjpeg::{ColorSpace, Compress, ScanMode};
    let (w, h) = (length(random), length(random));
    let (from, to, channels) = [
        (ColorSpace::JCS_GRAYSCALE, ColorSpace::JCS_GRAYSCALE, 1),
        (ColorSpace::JCS_RGB, ColorSpace::JCS_RGB, 3),
        (ColorSpace::JCS_RGB, ColorSpace::JCS_YCbCr, 3),
        (ColorSpace::JCS_RGB, ColorSpace::JCS_YCbCr, 3),
        (ColorSpace::JCS_RGB, ColorSpace::JCS_YCbCr, 3),
        (ColorSpace::JCS_CMYK, ColorSpace::JCS_CMYK, 4),
        (ColorSpace::JCS_CMYK, ColorSpace::JCS_YCCK, 4),
    ][random.below(7) as usize];
    let common = random.chance(2);
    let factors: Vec<(i32, i32)> = (0..channels)
        .map(|c| match (common, c) {
            (true, 0 | 3) => (2, 2),
            (true, _) => (1, 1),
            _ => (random.range(1, 4) as i32, random.range(1, 4) as i32),
        })
        .collect();
    let mode = random.below(4);
    let quality = random.range(1, 100);
    let pixels = picture(random, w, h, channels);
    let name = format!("mozjpeg {w}x{h} {to:?} {factors:?} mode {mode} quality {quality}");
    let out = guarded(|| {
        let mut encoder = Compress::new(from);
        match mode {
            0 => encoder.set_fastest_defaults(),
            1 => encoder.set_scan_optimization_mode(ScanMode::ScanPerComponent),
            2 => encoder.set_scan_optimization_mode(ScanMode::Auto),
            _ => {}
        }
        encoder.set_size(w as usize, h as usize);
        encoder.set_color_space(to);
        encoder.set_quality(quality as f32);
        if mode > 0 {
            encoder.set_progressive_mode();
        }
        for (component, (across, down)) in encoder.components_mut().iter_mut().zip(&factors) {
            component.h_samp_factor = *across;
            component.v_samp_factor = *down;
        }
        let mut encoder = encoder.start_compress(Vec::new()).unwrap();
        encoder.write_scanlines(&pixels).unwrap();
        encoder.finish().unwrap()
    })?;
    Some((out, name))
}

/// From image's own encoder.
fn by_image(random: &mut Random) -> (Vec<u8>, String) {
    let (w, h) = (length(random), length(random));
    let (color, channels) =
        [(image::ExtendedColorType::L8, 1), (image::ExtendedColorType::Rgb8, 3)]
            [random.below(2) as usize];
    let quality = random.range(1, 100) as u8;
    let pixels = picture(random, w, h, channels);
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode(&pixels, w, h, color)
        .unwrap();
    (out, format!("image {w}x{h} {color:?} quality {quality}"))
}

fn file(random: &mut Random) -> (Vec<u8>, String) {
    loop {
        match random.below(5) {
            0 | 1 => return by_jpeg_encoder(random),
            2 => return by_image(random),
            _ => {
                if let Some(file) = by_mozjpeg(random) {
                    return file;
                }
            }
        }
    }
}

fn damage(random: &mut Random, bytes: &[u8]) -> Vec<u8> {
    let mut broken = match random.below(4) {
        0 => damage_segments(random, bytes),
        _ => mutate(random, bytes),
    };
    if random.chance(4) {
        broken = mutate(random, &broken);
    }
    broken
}

/// Kinds of files that no encoder makes, and what is left of them after damage.
fn test_written_files(seed: u64, name: &str, write: impl Fn(&mut Random) -> Vec<u8>) {
    let files: u64 = std::env::var("FILES").map_or(30_000, |n| n.parse().unwrap());
    let mut random = Random::new(seed);
    let mut whole = Counts::default();
    let mut damaged = Counts::default();
    for i in 0..files {
        let bytes = write(&mut random);
        compare(&mut whole, &bytes, || format!("{i} {name}"));
        for _ in 0..3 {
            let broken = damage(&mut random, &bytes);
            compare(&mut damaged, &broken, || format!("{i} damaged {name}"));
        }
    }
    println!("{name}, seed {seed}, {files} files: whole {whole:?}, damaged {damaged:?}");
    assert!(whole.accepted > files / 2);
}

#[test]
fn lossless_files() {
    test_written_files(43, "lossless", |random| {
        let (w, h) = (length(random), length(random));
        let channels = if random.chance(2) { 1 } else { 3 };
        let samples = picture(random, w, h, channels);
        lossless(random, &samples, w, h)
    });
}

#[test]
fn any_order_of_scans() {
    test_written_files(44, "sequential", |random| {
        let (w, h) = (length(random), length(random));
        let count = [1, 2, 3, 3, 3, 4][random.below(6) as usize];
        sequential(random, w, h, count)
    });
}

/// Small files cut after every byte, with and without a marker for the end.
#[test]
fn files_cut_anywhere() {
    const SEED: u64 = 45;
    let files: u64 = std::env::var("FILES").map_or(30_000, |n| n.parse().unwrap()) / 100;
    let mut random = Random::new(SEED);
    let mut counts = Counts::default();
    for i in 0..files {
        let (bytes, name) = match random.below(4) {
            0 => {
                let (w, h) = (random.range(1, 40) as u32, random.range(1, 40) as u32);
                (sequential(&mut random, w, h, 3), "sequential".to_owned())
            }
            _ => file(&mut random),
        };
        // Of large files only some places.
        let step = bytes.len() / 1500 + 1;
        for len in (0..bytes.len()).step_by(step) {
            let mut cut = bytes[..len].to_vec();
            compare(&mut counts, &cut, || format!("{i} {name} cut after {len}"));
            cut.extend([0xff, 0xd9]);
            compare(&mut counts, &cut, || format!("{i} {name} ended after {len}"));
        }
    }
    println!("cut, seed {SEED}, {files} files: {counts:?}");
}

#[test]
fn decodes_the_same_pixels() {
    const SEED: u64 = 41;
    let files: u64 = std::env::var("FILES").map_or(30_000, |n| n.parse().unwrap());
    let mut random = Random::new(SEED);
    let mut whole = Counts::default();
    let mut damaged = Counts::default();
    for i in 0..files {
        let (bytes, name) = file(&mut random);
        compare(&mut whole, &bytes, || format!("{i} {name}"));
        for _ in 0..3 {
            let broken = damage(&mut random, &bytes);
            compare(&mut damaged, &broken, || format!("{i} damaged {name}"));
        }
    }
    println!("jpeg, seed {SEED}, {files} files: whole {whole:?}, damaged {damaged:?}");
}
