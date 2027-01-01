//! What a program does that serves pictures in several widths, one stage at a time, on the files of a
//! folder. Only runs if the bench is given that folder: oracle/examples/timing.rs makes the files,
//! and has these same stages for the crates that rattle_image replaces, which is why nothing here names it.

use std::time::{Duration, Instant};

use super::crates::{DynamicImage, Encoder, ImageReader, Resizer};
use super::tools::{Checksum, report};

/// The widths that it makes.
const WIDTHS: [u32; 7] = [92, 185, 342, 500, 780, 1280, 1920];
const TIMES: usize = 7;

/// The shortest time that it takes, and what comes out.
fn time<T>(work: impl Fn() -> T) -> (Duration, T) {
    let mut least = Duration::MAX;
    let mut last = None;
    for _ in 0..TIMES {
        // The result before is freed first, as it would be if this was done once.
        drop(last.take());
        let start = Instant::now();
        let result = work();
        least = least.min(start.elapsed());
        last = Some(result);
    }
    (least, last.expect("ran"))
}

fn decode(file: &[u8]) -> DynamicImage {
    let reader = ImageReader::new(std::io::Cursor::new(file)).with_guessed_format();
    reader.expect("reads").decode().expect("decodes")
}

fn show(name: &str, stage: &str, spent: Duration, bytes: &[u8]) {
    let mut checksum = Checksum::new();
    checksum.add_bytes(bytes);
    report(&format!("{}:{}", name, stage), 1, spent, checksum);
}

pub fn run(folder: &str) {
    let mut names: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(folder).expect("a folder") {
        names.push(
            entry
                .expect("a file")
                .file_name()
                .into_string()
                .expect("a plain name"),
        );
    }
    names.sort();
    for name in names {
        let file = std::fs::read(format!("{}/{}", folder, name)).expect("reads");
        let name = name.as_str();
        let (spent, image) = time(|| decode(file.as_slice()));
        show(name, "decode", spent, image.clone().into_bytes().as_slice());
        let (mut resizing, mut encoding, mut decoding) =
            (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        let has_alpha = image.color().has_alpha();
        for width in WIDTHS {
            if width > image.width() {
                break;
            }
            let height = (image.height() * width + image.width() / 2) / image.width();
            let (spent, small) = time(|| {
                let mut small = DynamicImage::new(width, height, image.color());
                Resizer::new()
                    .resize(&image, &mut small, None)
                    .expect("the same type");
                small
            });
            resizing += spent;
            let small = if has_alpha {
                small.into_rgba8().into_raw()
            } else {
                small.into_rgb8().into_raw()
            };
            show(name, &format!("resize_{}", width), spent, small.as_slice());
            let (spent, webp) = time(|| {
                let encoder = if has_alpha {
                    Encoder::from_rgba(small.as_slice(), width, height)
                } else {
                    Encoder::from_rgb(small.as_slice(), width, height)
                };
                encoder
                    .encode_simple(false, 80.0)
                    .expect("encodes")
                    .to_vec()
            });
            encoding += spent;
            show(
                name,
                &format!("webp_encode_{}", width),
                spent,
                webp.as_slice(),
            );
            let (spent, back) = time(|| decode(webp.as_slice()));
            decoding += spent;
            show(
                name,
                &format!("webp_decode_{}", width),
                spent,
                back.into_bytes().as_slice(),
            );
        }
        show(name, "all_resizes", resizing, &[]);
        show(name, "all_webp_encodes", encoding, &[]);
        show(name, "all_webp_decodes", decoding, &[]);
    }
}
