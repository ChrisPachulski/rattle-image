//! Resizing against fast_image_resize 6.1.0: exactly its version without SIMD, and how far off that is
//! from the version that it takes on this processor.

use fast_image_resize::{CpuExtensions, Resizer};
use oracle_image::Random;
use oracle_image::images::picture;

/// Widths that pictures are commonly served in.
const WIDTHS: [u32; 7] = [92, 185, 342, 500, 780, 1280, 1920];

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
            let size = w as usize * h as usize;
            let eight = |n: usize| bytes[..size * n].to_vec();
            let sixteen = |n: usize| -> Vec<u16> {
                bytes[..size * n * 2].chunks(2).map(|b| u16::from_ne_bytes([b[0], b[1]])).collect()
            };
            let float = |n: usize| floats[..size * n].to_vec();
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

/// For each kind of sample, how much the version for this processor differs at most, and how many
/// samples do.
#[derive(Default)]
struct Differences {
    largest: [f64; 3],
    different: [u64; 3],
    samples: [u64; 3],
}

impl Differences {
    fn add(&mut self, color: usize, a: &[u8], b: &[u8]) {
        let kind = if color < 4 { 0 } else { color / 8 + 1 };
        let values = |bytes: &[u8]| -> Vec<f64> {
            match kind {
                0 => bytes.iter().map(|b| f64::from(*b)).collect(),
                1 => bytes.chunks(2).map(|b| u16::from_ne_bytes([b[0], b[1]]).into()).collect(),
                _ => bytes
                    .chunks(4)
                    .map(|b| f32::from_ne_bytes(b.try_into().unwrap()).into())
                    .collect(),
            }
        };
        for (a, b) in values(a).into_iter().zip(values(b)) {
            self.samples[kind] += 1;
            if a != b && !(a.is_nan() && b.is_nan()) {
                self.different[kind] += 1;
                let scale = if kind == 2 { a.abs().max(b.abs()).max(1.0) } else { 1.0 };
                self.largest[kind] = self.largest[kind].max((a - b).abs() / scale);
            }
        }
    }
}

fn check(
    random: &mut Random,
    color: usize,
    (w, h): (u32, u32),
    (to_w, to_h): (u32, u32),
    differences: &mut Differences,
) {
    let bytes = picture(random, w, h, [1, 2, 3, 4, 2, 4, 6, 8, 1, 1][color]);
    let count = if color < 8 { 0 } else { w as usize * h as usize * 4 };
    let alpha = random.below(3);
    let mut floats: Vec<f32> =
        (0..count).map(|_| random.below(1 << 24) as f32 / 16_000_000.0 - 0.02).collect();
    if alpha == 0 {
        floats.iter_mut().skip(3).step_by(4).for_each(|a| *a = 0.0);
    }
    let our_picture = ours(color, w, h, &bytes, &floats);
    let their_picture = theirs(color, w, h, &bytes, &floats);
    let kind = their_picture.color();
    let mut our_small = rattle_image::DynamicImage::new(to_w, to_h, our_picture.color());
    rattle_image::Resizer::new().resize(&our_picture, &mut our_small, None).unwrap();
    let our_small = our_small.into_bytes();

    let mut plain = Resizer::new();
    // SAFETY: every processor can do without extensions.
    unsafe { plain.set_cpu_extensions(CpuExtensions::None) };
    let mut their_small = image::DynamicImage::new(to_w, to_h, kind);
    plain.resize(&their_picture, &mut their_small, None).unwrap();
    if our_small != their_small.as_bytes() {
        let at = our_small.iter().zip(their_small.as_bytes()).position(|(a, b)| a != b);
        panic!("{kind:?} {w}x{h} to {to_w}x{to_h}: differs at byte {at:?}");
    }

    let mut usual = image::DynamicImage::new(to_w, to_h, kind);
    Resizer::new().resize(&their_picture, &mut usual, None).unwrap();
    differences.add(color, &our_small, usual.as_bytes());
}

#[test]
fn random_sizes() {
    const SEED: u64 = 71;
    const PICTURES: usize = 100_000;
    let mut random = Random::new(SEED);
    let mut differences = Differences::default();
    for _ in 0..PICTURES {
        let mut length = || {
            let most = [4, 40, 40, 90, 200][random.below(5) as usize];
            random.range(1, most) as u32
        };
        let mut from = (length(), length());
        let mut to = (length(), length());
        match random.below(12) {
            0 => to.0 = from.0,
            1 => to.1 = from.1,
            2 => from.0 = random.range(1, 3000) as u32,
            3 => from.1 = random.range(1, 3000) as u32,
            _ => {}
        }
        let color = random.below(10) as usize;
        check(&mut random, color, from, to, &mut differences);
    }
    report("random sizes", SEED, PICTURES, &differences);
}

#[test]
fn common_sizes() {
    const SEED: u64 = 72;
    let mut random = Random::new(SEED);
    let mut differences = Differences::default();
    let mut count = 0;
    for (w, h) in [(2000, 3000), (3840, 2160), (1000, 1500), (640, 480), (1400, 1400), (4000, 3000)]
    {
        for width in WIDTHS {
            if width >= w {
                continue;
            }
            // The nearest height that keeps the shape.
            let height = ((f64::from(h) * f64::from(width) / f64::from(w)).round() as u32).max(1);
            for color in 0..10 {
                if color > 3 && w > 1500 {
                    continue;
                }
                check(&mut random, color, (w, h), (width, height), &mut differences);
                count += 1;
            }
        }
    }
    report("common sizes", SEED, count, &differences);
}

fn report(name: &str, seed: u64, pictures: usize, differences: &Differences) {
    println!("resize, {name}, seed {seed}: {pictures} pictures equal to the version without SIMD");
    let kinds = ["8 bits", "16 bits", "floats (relative)"];
    for (i, kind) in kinds.iter().enumerate() {
        println!(
            "  this processor's version, {kind}: {} of {} samples differ, by {} at most",
            differences.different[i], differences.samples[i], differences.largest[i]
        );
    }
}
