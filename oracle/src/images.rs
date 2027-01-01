//! Pictures to encode, and everything that a caller can learn from an image file.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;

use crate::Random;

/// Decoded images of more bytes than this are not decoded.
pub const LARGEST: u64 = 64 << 20;

/// What a file is: a description, and the bytes of its pixels.
pub type Outcome = Result<(String, Vec<u8>), String>;

/// Opens a file as a program does that limits how much memory a picture may take.
macro_rules! open {
    ($(#[$doc:meta])* $name:ident, $image:ident) => {
        $(#[$doc])*
        pub fn $name(bytes: &[u8]) -> Outcome {
            use $image::ImageDecoder;
            let mut reader = $image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| format!("guess: {e}"))?;
            // The image crate reads these, but does not recognise them.
            if bytes.starts_with(b"II+\0") || bytes.starts_with(b"MM\0+") {
                reader.set_format($image::ImageFormat::Tiff);
            }
            let mut limits = $image::Limits::default();
            limits.max_alloc = Some(8 << 20);
            reader.limits(limits.clone());
            let error = |at: &str, e: $image::ImageError| {
                let kind = match &e {
                    $image::ImageError::Decoding(_) => "Decoding",
                    $image::ImageError::Encoding(_) => "Encoding",
                    $image::ImageError::Parameter(_) => "Parameter",
                    $image::ImageError::Limits(_) => "Limits",
                    $image::ImageError::Unsupported(_) => "Unsupported",
                    $image::ImageError::IoError(_) => "IoError",
                };
                format!("{at}: {kind}: {e}")
            };
            let mut decoder = reader.into_decoder().map_err(|e| error("header", e))?;
            let total = decoder.total_bytes();
            let mut about =
                format!("{:?} {:?} {total}", decoder.dimensions(), decoder.color_type());
            let fail = |about: &str, e| format!("{about}: {}", error("image", e));
            let orientation = decoder.orientation().map_err(|e| fail(&about, e))?;
            about += &format!(" {orientation:?}");
            match decoder.icc_profile() {
                Ok(icc) => about += &format!(" icc {icc:?}"),
                Err(e) => about += &error("icc", e),
            }
            match decoder.exif_metadata() {
                Ok(exif) => about += &format!(" exif {exif:?}"),
                Err(e) => about += &error("exif", e),
            }
            if total > LARGEST {
                return Ok((about, Vec::new()));
            }
            limits.max_alloc = Some((8 << 20) + total);
            decoder.set_limits(limits).map_err(|e| fail(&about, e))?;
            let image = $image::DynamicImage::from_decoder(decoder).map_err(|e| fail(&about, e))?;
            about += &format!(" {}x{} {:?}", image.width(), image.height(), image.color());
            Ok((about, image.into_bytes()))
        }
    };
}
open!(ours, rattle_image);
open!(theirs_unguarded, image);

thread_local! {
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// Runs code that may panic, and is quiet about it.
pub fn guarded<T>(f: impl FnOnce() -> T) -> Option<T> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !QUIET.with(Cell::get) {
                usual(info);
            }
        }));
    });
    QUIET.with(|quiet| quiet.set(true));
    let result = catch_unwind(AssertUnwindSafe(f)).ok();
    QUIET.with(|quiet| quiet.set(false));
    result
}

/// `None` if the real crate panicked.
pub fn theirs(bytes: &[u8]) -> Option<Outcome> {
    guarded(|| theirs_unguarded(bytes))
}

/// How many files each came to nothing or something.
#[derive(Default, Debug)]
pub struct Counts {
    pub accepted: u64,
    pub refused: u64,
    pub panicked: u64,
}

/// Compares the two on one file. `name` says where the file came from.
pub fn compare(counts: &mut Counts, bytes: &[u8], name: impl Fn() -> String) {
    let ours = ours(bytes);
    let Some(theirs) = theirs(bytes) else {
        counts.panicked += 1;
        assert!(ours.is_err(), "{}: the real crate panicked, ours accepts", name());
        return;
    };
    match &theirs {
        Ok(_) => counts.accepted += 1,
        Err(_) => counts.refused += 1,
    }
    if ours == theirs {
        return;
    }
    let path = std::env::temp_dir().join("media-oracle-failure");
    std::fs::write(&path, bytes).unwrap();
    match (&ours, &theirs) {
        (Ok(a), Ok(b)) if a.0 == b.0 => {
            let at = a.1.iter().zip(&b.1).position(|(a, b)| a != b);
            let differ = a.1.iter().zip(&b.1).filter(|(a, b)| a != b).count();
            panic!(
                "{}: {} bytes differ of {}, first at {at:?}\n{:.300}\nsaved as {path:?}",
                name(),
                differ,
                a.1.len(),
                a.0
            );
        }
        _ => {
            let show = |outcome: &Outcome| match outcome {
                Ok(o) => format!("Ok({:.600})", o.0),
                Err(e) => format!("Err({e:.900})"),
            };
            panic!(
                "{}\n  ours: {}\ntheirs: {}\nsaved as {path:?}",
                name(),
                show(&ours),
                show(&theirs)
            );
        }
    }
}

/// A width or height, mostly small.
pub fn length(random: &mut Random) -> u32 {
    match random.below(20) {
        0..=5 => random.range(1, 20) as u32,
        6..=17 => random.range(1, 80) as u32,
        _ => random.range(1, 300) as u32,
    }
}

/// The samples of a picture that is noise, flat, a gradient, blocks, or a mixture.
pub fn picture(random: &mut Random, width: u32, height: u32, channels: usize) -> Vec<u8> {
    let kind = random.below(6);
    let steps: Vec<u64> = (0..channels * 2).map(|_| random.below(9)).collect();
    let base = random.bytes(channels);
    let block = random.range(1, 24) as u32;
    let mut out = Vec::with_capacity(width as usize * height as usize * channels);
    let mut colors = vec![0u8; channels];
    for y in 0..height {
        for x in 0..width {
            if kind == 3 && x % block == 0 {
                colors.fill_with(|| random.next() as u8);
            }
            for c in 0..channels {
                let slope = (u64::from(x) * steps[c * 2] + u64::from(y) * steps[c * 2 + 1]) / 4;
                let gradient = base[c].wrapping_add(slope as u8);
                out.push(match kind {
                    0 => random.next() as u8,
                    1 => base[c],
                    2 => gradient,
                    3 => colors[c],
                    4 => gradient.saturating_add((random.next() % 12) as u8),
                    _ if (x / block + y / block) % 2 == 0 => 255 - gradient,
                    _ => gradient,
                });
            }
        }
    }
    out
}
