//! How long each stage of the artwork takes with rattle_image and with the crates it replaces.
//!
//!     cargo run --release --example timing -- <folder>
//!
//! Makes the pictures in the folder if it does not exist. `bench_image <folder>` then times the same
//! stages with rattle_image in what another compiler built.

use std::path::Path;

use jpeg_encoder::{ColorType, SamplingFactor};
use oracle_image::Random;

#[path = "."]
mod ours {
    pub mod crates {
        pub use rattle_image::{DynamicImage, Encoder, ImageReader, Resizer};
    }
    #[path = "../../bench/src/artwork.rs"]
    pub mod artwork;
    #[path = "../../bench/src/tools.rs"]
    #[allow(dead_code)]
    pub mod tools;
}

#[path = "."]
mod theirs {
    pub mod crates {
        pub use fast_image_resize::Resizer;
        pub use image::{DynamicImage, ImageReader};
        pub use webp::Encoder;
    }
    #[path = "../../bench/src/artwork.rs"]
    pub mod artwork;
    #[path = "../../bench/src/tools.rs"]
    #[allow(dead_code)]
    pub mod tools;
}

/// Smooth shapes with some grain and hard edges, which come to about as many bytes as a poster does.
fn poster(w: u32, h: u32) -> Vec<u8> {
    let mut random = Random::new(9);
    let mut out = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (f64::from(x) / f64::from(w), f64::from(y) / f64::from(h));
            let light = 90.0 + 70.0 * (u * 9.0 + (v * 5.0).sin() * 2.0).sin() * (v * 7.0).cos();
            let edge = if (x / 97 + y / 61) % 7 == 0 { 60.0 } else { 0.0 };
            let grain = random.below(9) as f64 - 4.0;
            for shade in [1.0, 0.8, 0.55 + 0.4 * u] {
                out.push((light * shade + edge + grain).clamp(0.0, 255.0) as u8);
            }
        }
    }
    out
}

fn jpeg(pixels: &[u8], w: u32, h: u32, progressive: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut out, 88);
    encoder.set_sampling_factor(SamplingFactor::F_2_2);
    encoder.set_progressive(progressive);
    encoder.encode(pixels, w as u16, h as u16, ColorType::Rgb).unwrap();
    out
}

fn make(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(folder.join(name), bytes).unwrap();
    let pixels = poster(2000, 3000);
    write("baseline.jpg", &jpeg(&pixels, 2000, 3000, false));
    write("progressive.jpg", &jpeg(&pixels, 2000, 3000, true));
    let pixels = poster(1280, 1920);
    let webp = webp::Encoder::from_rgb(&pixels, 1280, 1920).encode_simple(false, 80.0).unwrap();
    write("cover.webp", &webp);
    let pixels = poster(1000, 1500);
    let mut png = std::io::Cursor::new(Vec::new());
    let encoder = image::codecs::png::PngEncoder::new(&mut png);
    image::ImageEncoder::write_image(encoder, &pixels, 1000, 1500, image::ExtendedColorType::Rgb8)
        .unwrap();
    write("logo.png", png.get_ref());
    // The same with an edge that fades out, as real logos have.
    let mut faded = Vec::with_capacity(1000 * 1500 * 4);
    for (i, pixel) in pixels.chunks_exact(3).enumerate() {
        faded.extend_from_slice(pixel);
        faded.push((i % 1000).min(255) as u8);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    let encoder = image::codecs::png::PngEncoder::new(&mut png);
    image::ImageEncoder::write_image(encoder, &faded, 1000, 1500, image::ExtendedColorType::Rgba8)
        .unwrap();
    write("logo_alpha.png", png.get_ref());
}

fn main() {
    let folder = std::env::args().nth(1).expect("which folder?");
    if !Path::new(&folder).exists() {
        make(Path::new(&folder));
    }
    println!("theirs");
    theirs::artwork::run(&folder);
    println!("ours");
    ours::artwork::run(&folder);
}
