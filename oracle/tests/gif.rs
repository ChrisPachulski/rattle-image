//! The GIF decoder of rattle_image against image 0.25.10 with gif 0.14.2 and weezl 0.1.12.

use oracle_image::images::{Counts, compare, length, picture};
use oracle_image::{Random, mutate};

/// Data in blocks, which are mostly as long as they can be.
fn blocks(random: &mut Random, out: &mut Vec<u8>, data: &[u8]) {
    let longest = if random.chance(3) { random.range(1, 255) } else { 255 };
    let mut rest = data;
    while !rest.is_empty() {
        let len = if longest == 255 { 255 } else { random.range(1, longest) as usize };
        let len = len.min(rest.len());
        out.push(len as u8);
        out.extend(&rest[..len]);
        rest = &rest[len..];
    }
    if !random.chance(60) {
        out.push(0);
    }
}

fn extension(random: &mut Random, out: &mut Vec<u8>) {
    out.push(0x21);
    match random.below(12) {
        0..=5 => {
            let len = if random.chance(60) { random.below(7) as u8 } else { 4 };
            out.extend([0xf9, len]);
            let mut body = random.bytes(usize::from(len));
            if let Some(transparent) = body.get_mut(3).filter(|_| random.chance(2)) {
                *transparent = random.below(4) as u8;
            }
            out.extend(body);
            out.push(0);
        }
        6 | 7 => {
            out.extend(b"\xff\x0bICCRGBG1012");
            let len = random.below(800) as usize;
            let body = random.bytes(len);
            blocks(random, out, &body);
        }
        8 => out.extend(b"\xff\x0bNETSCAPE2.0\x03\x01\0\0\0"),
        9 => {
            out.push(0xfe);
            let len = random.below(600) as usize;
            let body = random.bytes(len);
            blocks(random, out, &body);
        }
        10 => out.extend([[0x01, 0xff, 0xfe, 0xf9][random.below(4) as usize], 0]),
        _ => {
            let kind = if random.chance(4) { random.next() as u8 } else { 0x01 };
            out.push(kind);
            let body = random.bytes(20);
            blocks(random, out, &body);
        }
    }
}

fn frame(random: &mut Random, out: &mut Vec<u8>, screen: (u32, u32), has_palette: bool) {
    let (mut left, mut top) = (0, 0);
    let (mut w, mut h) = screen;
    match random.below(6) {
        0 => {
            (w, h) = (length(random), length(random));
            (left, top) = (random.below(40) as u32, random.below(40) as u32);
        }
        1 => {
            h = random.range(0, u64::from(h)) as u32;
            top = random.below(u64::from(screen.1 - h + 1)) as u32;
        }
        _ => {}
    }
    out.push(0x2c);
    for number in [left, top, w, h] {
        out.extend(&number.to_le_bytes()[..2]);
    }
    let own_palette = !has_palette && !random.chance(30) || random.chance(4);
    let palette_bits = random.below(8) as u8;
    let interlaced = random.chance(3);
    out.push(u8::from(own_palette) << 7 | u8::from(interlaced) << 6 | palette_bits);
    if own_palette {
        out.extend(random.bytes(6 << palette_bits));
    }

    let size = if random.chance(3) { random.range(2, 11) } else { u64::from(palette_bits).max(2) };
    let mut count = w as usize * h as usize;
    match random.below(20) {
        0 => count = random.below(count as u64 + 1) as usize,
        1 => count += random.below(500) as usize,
        _ => {}
    }
    let mut pixels = picture(random, w.max(1), h.max(1), 1);
    pixels.resize(count, 1);
    for pixel in &mut pixels {
        *pixel &= ((1u32 << size.min(8)) - 1) as u8;
    }
    let order = weezl::BitOrder::Lsb;
    let mut data = weezl::encode::Encoder::new(order, size as u8).encode(&pixels).unwrap();
    if random.chance(8) {
        data = mutate(random, &data);
    }
    out.push(if random.chance(100) { random.below(20) as u8 } else { size as u8 });
    blocks(random, out, &data);
}

fn file(random: &mut Random) -> (Vec<u8>, String) {
    let screen = (length(random), length(random));
    let mut out = if random.chance(2) { b"GIF89a".to_vec() } else { b"GIF87a".to_vec() };
    out.extend(&screen.0.to_le_bytes()[..2]);
    out.extend(&screen.1.to_le_bytes()[..2]);
    let has_palette = !random.chance(4);
    let palette_bits = random.below(8) as u8;
    out.extend([u8::from(has_palette) << 7 | palette_bits, random.next() as u8, 0]);
    if has_palette {
        out.extend(random.bytes(6 << palette_bits));
    }
    for _ in 0..random.below(3) {
        extension(random, &mut out);
    }
    for _ in 0..random.range(1, 2) {
        if !random.chance(60) {
            frame(random, &mut out, screen, has_palette);
        }
        if random.chance(5) {
            extension(random, &mut out);
        }
    }
    if !random.chance(10) {
        out.push(0x3b);
    }
    (out, format!("{}x{}", screen.0, screen.1))
}

#[test]
fn decodes_the_same_pixels() {
    const SEED: u64 = 91;
    let files: u64 = std::env::var("FILES").map_or(60_000, |n| n.parse().unwrap());
    let mut random = Random::new(SEED);
    let mut whole = Counts::default();
    let mut damaged = Counts::default();
    for i in 0..files {
        let (bytes, name) = file(&mut random);
        compare(&mut whole, &bytes, || format!("{i} {name}"));
        let broken = mutate(&mut random, &bytes);
        compare(&mut damaged, &broken, || format!("{i} damaged {name}"));
    }
    println!("gif, seed {SEED}, {files} files: whole {whole:?}, damaged {damaged:?}");
}
