//! The WebP decoder of rattle_image against image 0.25.10 with image-webp 0.2.5.

use image_webp::ColorType;
use oracle_image::images::{length, ours, picture};
use oracle_image::verdicts::{Verdicts, judge};
use oracle_image::{Random, mutate};

/// Encodes with libwebp, with every setting at random. The size says how much is worth it.
fn from_libwebp(random: &mut Random, w: u32, h: u32, alpha: bool, lossless: bool) -> Vec<u8> {
    let channels = if alpha { 4 } else { 3 };
    let pixels = picture(random, w, h, channels);
    let encoder = if alpha {
        webp::Encoder::from_rgba(&pixels, w, h)
    } else {
        webp::Encoder::from_rgb(&pixels, w, h)
    };
    let mut config = webp::WebPConfig::new().unwrap();
    let mut below = |n: u64| random.below(n) as i32;
    config.lossless = lossless.into();
    config.quality = below(101) as f32;
    config.method = below(7);
    config.segments = 1 + below(4);
    config.sns_strength = below(101);
    config.filter_strength = if below(4) == 0 { 0 } else { below(101) };
    config.filter_sharpness = below(8);
    config.filter_type = below(2);
    config.autofilter = below(2);
    config.alpha_compression = below(2);
    config.alpha_filtering = below(3);
    config.alpha_quality = if below(2) == 0 { 100 } else { below(101) };
    config.pass = 1 + below(3);
    config.preprocessing = below(8);
    config.partitions = below(4);
    config.partition_limit = below(101);
    config.near_lossless = if below(2) == 0 { 100 } else { below(101) };
    config.exact = below(2);
    config.use_sharp_yuv = i32::from(below(8) == 0);
    encoder.encode_advanced(&config).unwrap().to_vec()
}

fn from_image_webp(random: &mut Random, w: u32, h: u32) -> Vec<u8> {
    let (color, channels) =
        [(ColorType::L8, 1), (ColorType::La8, 2), (ColorType::Rgb8, 3), (ColorType::Rgba8, 4)]
            [random.below(4) as usize];
    let pixels = picture(random, w, h, channels);
    let mut out = Vec::new();
    let mut encoder = image_webp::WebPEncoder::new(&mut out);
    let mut params = image_webp::EncoderParams::default();
    params.use_predictor_transform = random.chance(2);
    encoder.set_params(params);
    encoder.encode(&pixels, w, h, color).unwrap();
    out
}

type Chunk = ([u8; 4], Vec<u8>);

fn chunks(mut bytes: &[u8]) -> Vec<Chunk> {
    let mut out = Vec::new();
    while bytes.len() >= 8 {
        let len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        out.push((bytes[..4].try_into().unwrap(), bytes[8..8 + len].to_vec()));
        bytes = &bytes[(8 + len + len % 2).min(bytes.len())..];
    }
    out
}

fn write(chunks: &[Chunk]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, body) in chunks {
        out.extend(name);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
    }
    out
}

/// The picture's own chunks: VP8, with ALPH before it or not, or VP8L.
fn content(random: &mut Random, w: u32, h: u32) -> Vec<Chunk> {
    let kind = random.below(10);
    let alpha = random.chance(2);
    let file = match kind {
        0 => from_image_webp(random, w, h),
        1..=3 => from_libwebp(random, w, h, alpha, true),
        _ => from_libwebp(random, w, h, alpha, false),
    };
    let mut content = chunks(&file[12..]);
    content.retain(|(name, _)| [b"VP8 ", b"VP8L", b"ALPH"].contains(&name));
    // An alpha channel as it is, with any filter, or missing.
    let is_lossy = content.iter().any(|(name, _)| name == b"VP8 ");
    if is_lossy && random.chance(4) {
        content.retain(|(name, _)| name != b"ALPH");
        let mut body = vec![(random.below(4) << 2 | random.below(2) << 4) as u8];
        body.extend(picture(random, w, h, 1));
        if random.chance(30) {
            body[0] = random.next() as u8;
        }
        if !random.chance(10) {
            content.insert(0, (*b"ALPH", body));
        }
    }
    content
}

fn size(w: u32, h: u32) -> Vec<u8> {
    let mut out = (w - 1).to_le_bytes()[..3].to_vec();
    out.extend(&(h - 1).to_le_bytes()[..3]);
    out
}

/// A frame of an animation, which now and then does not fit what it says.
fn frame(random: &mut Random, canvas: (u32, u32)) -> Vec<u8> {
    let (mut w, mut h) = if random.chance(3) { canvas } else { (length(random), length(random)) };
    if !random.chance(20) {
        (w, h) = (w.min(canvas.0), h.min(canvas.1));
    }
    let x = random.below(u64::from(canvas.0.saturating_sub(w) / 2 + 1)) as u32;
    let y = random.below(u64::from(canvas.1.saturating_sub(h) / 2 + 1)) as u32;
    let mut body = x.to_le_bytes()[..3].to_vec();
    body.extend(&y.to_le_bytes()[..3]);
    let content = if random.chance(12) {
        let (other_w, other_h) = (length(random), length(random));
        let mut other = content(random, other_w, other_h);
        if random.chance(2) {
            // Alpha of the right size and colours of another one.
            other.retain(|(name, _)| name != b"ALPH");
            let mut alpha = vec![(random.below(4) << 2) as u8];
            alpha.extend(picture(random, w, h, 1));
            other.insert(0, (*b"ALPH", alpha));
        }
        other
    } else {
        content(random, w, h)
    };
    body.extend(size(w, h));
    body.extend(random.bytes(3));
    body.push(random.below(4) as u8);
    body.extend(write(&content));
    body
}

/// An extended file: metadata, maybe an animation, and now and then something wrong.
fn extended(random: &mut Random, w: u32, h: u32) -> Vec<u8> {
    let (animated, alpha) = (random.chance(2), random.chance(2));
    let (icc, exif, xmp) = (random.chance(3), random.chance(2), random.chance(4));
    let mut flags = u32::from(icc) << 5
        | u32::from(alpha) << 4
        | u32::from(exif) << 3
        | u32::from(xmp) << 2
        | u32::from(animated) << 1;
    if random.chance(20) {
        flags ^= 1 << random.below(8);
    }
    let mut header = flags.to_le_bytes().to_vec();
    header.extend(if random.chance(30) { size(length(random), h) } else { size(w, h) });
    let mut out = Vec::new();
    if icc {
        let len = random.below(300) as usize;
        out.push((*b"ICCP", random.bytes(len)));
    }
    if animated {
        let len = if random.chance(30) { random.below(9) as usize } else { 6 };
        out.push((*b"ANIM", random.bytes(len)));
        for _ in 0..random.range(1, 3) {
            out.push((*b"ANMF", frame(random, (w, h))));
        }
    } else {
        out.extend(content(random, w, h));
    }
    if exif {
        let mut body = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        body.extend([random.below(10) as u8, 0, 0, 0]);
        out.push((*b"EXIF", body));
    }
    if xmp {
        out.push((*b"XMP ", random.bytes(7)));
    }
    if random.chance(8) {
        // Something unknown, repeated, out of order or missing.
        let at = random.below(out.len() as u64) as usize;
        match random.below(4) {
            0 => out.insert(at, (*b"what", random.bytes(5))),
            1 => out.insert(at, out[random.below(out.len() as u64) as usize].clone()),
            2 => out.swap(0, at),
            _ => {
                out.remove(at);
            }
        }
    }
    out.insert(0, (*b"VP8X", header));
    let mut body = b"WEBP".to_vec();
    body.extend(write(&out));
    write(&[(*b"RIFF", body)])
}

fn file(random: &mut Random) -> (Vec<u8>, String) {
    let (w, h) = (length(random), length(random));
    let alpha = random.chance(3);
    match random.below(10) {
        0..=3 => (from_libwebp(random, w, h, alpha, false), format!("{w}x{h} lossy {alpha}")),
        4 | 5 => (from_libwebp(random, w, h, alpha, true), format!("{w}x{h} lossless {alpha}")),
        6 => (from_image_webp(random, w, h), format!("{w}x{h} image-webp")),
        _ => (extended(random, w, h), format!("{w}x{h} extended")),
    }
}

/// Damages the compressed pixels only, most of which are then decoded all the same.
fn damage_pixels(random: &mut Random, bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let position = |name: &[u8]| bytes.windows(4).position(|bytes| bytes == name);
    let names: [&[u8]; 3] = [b"VP8 ", b"VP8L", b"ALPH"];
    let Some(start) = position(names[random.below(3) as usize])
        .or(position(b"VP8 "))
        .or(position(b"VP8L"))
        .map(|start| start + 18)
        .filter(|start| *start < bytes.len())
    else {
        return out;
    };
    let len = (bytes.len() - start) as u64;
    let reach = if random.chance(2) { len } else { len.min(60) };
    for _ in 0..random.range(1, 6) {
        out[start + random.below(reach) as usize] = random.next() as u8;
    }
    out
}

#[test]
fn decodes_the_same_pixels() {
    const SEED: u64 = 81;
    let files: u64 = std::env::var("FILES").map_or(30_000, |n| n.parse().unwrap());
    let mut random = Random::new(SEED);
    let mut whole = Verdicts::default();
    let mut damaged = Verdicts::default();
    let mut damaged_pixels = Verdicts::default();
    for i in 0..files {
        let (bytes, name) = file(&mut random);
        if !judge(&mut whole, &bytes) {
            // image-webp shows something even if a frame has another size than its header says.
            let refusal = ours(&bytes).err().unwrap_or_default();
            assert!(refusal.contains("Inconsistent image sizes"), "{i} {name}: {refusal}");
        }
        let broken = mutate(&mut random, &bytes);
        judge(&mut damaged, &broken);
        for _ in 0..2 {
            let broken = damage_pixels(&mut random, &bytes);
            judge(&mut damaged_pixels, &broken);
        }
    }
    println!(
        "webp, seed {SEED}, {files} files: whole {whole:?}, damaged {damaged:?}, damaged pixels {damaged_pixels:?}"
    );
}

/// Both programs have libwebp in them once, so this compares how it is called.
#[test]
fn encodes_the_same_files() {
    const SEED: u64 = 82;
    const PICTURES: u64 = 4_000;
    let mut random = Random::new(SEED);
    let mut refused = 0;
    for i in 0..PICTURES {
        let (w, h) = match i {
            0 => (16_383, 1),
            1 => (16_384, 1),
            2 => (0, 5),
            3 => (7, 0),
            _ => (length(&mut random), length(&mut random)),
        };
        let alpha = random.chance(2);
        let pixels = picture(&mut random, w, h, if alpha { 4 } else { 3 });
        let quality = match random.below(3) {
            0 => 80.0,
            1 => random.below(101) as f32,
            _ => random.below(1100) as f32 / 10.0 - 5.0,
        };
        let lossless = random.chance(6);
        let (ours, theirs) = if alpha {
            (
                rattle_image::Encoder::from_rgba(&pixels, w, h).encode_simple(lossless, quality),
                webp::Encoder::from_rgba(&pixels, w, h).encode_simple(lossless, quality),
            )
        } else {
            (
                rattle_image::Encoder::from_rgb(&pixels, w, h).encode_simple(lossless, quality),
                webp::Encoder::from_rgb(&pixels, w, h).encode_simple(lossless, quality),
            )
        };
        assert_eq!(format!("{ours:?}"), format!("{theirs:?}"), "{i} {w}x{h} {quality}");
        match (ours, theirs) {
            (Ok(ours), Ok(theirs)) => assert!(*ours == *theirs, "{i} {w}x{h} {quality}"),
            _ => refused += 1,
        }
    }
    println!("webp by libwebp, seed {SEED}: {PICTURES} pictures, {refused} refused");
}
