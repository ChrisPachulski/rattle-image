//! The BMP decoder of rattle_image against image 0.25.10.

use oracle_image::images::{Counts, compare, length, picture};
use oracle_image::{Random, mutate};

/// Instructions for runs, most of which make sense.
fn runs(random: &mut Random, width: u32, height: u32, is_small: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut y = 0;
    let careless = random.chance(4);
    while y < height {
        let mut left = u64::from(width);
        while left > 0 && !random.chance(20) {
            let most = if careless { 255 } else { left.min(255) };
            match random.below(12) {
                0..=5 => out.extend([random.range(1, most) as u8, random.next() as u8]),
                6..=8 if most > 2 => {
                    let count = random.range(3, most);
                    let len = if is_small { count.div_ceil(2) } else { count };
                    out.extend([0, count as u8]);
                    out.extend(random.bytes((len + len % 2) as usize));
                    left = left.saturating_sub(count);
                    continue;
                }
                9 if random.chance(4) => {
                    let right = random.below(left + 1).min(255) as u8;
                    let down = random.below(3) as u8;
                    out.extend([0, 2, right, down]);
                    y += u32::from(down);
                    left -= u64::from(right).min(left);
                    continue;
                }
                _ => {
                    out.extend([1, random.next() as u8]);
                    left -= 1;
                    continue;
                }
            }
            left = left.saturating_sub(u64::from(out[out.len() - 2]));
        }
        out.extend([0, 0]);
        y += 1;
    }
    if random.chance(2) {
        out.extend([0, 1]);
    }
    out
}

fn mask(random: &mut Random, shift: &mut u32, bits: u32) -> u32 {
    let len = random.range(1, 10) as u32;
    let mask = ((1u64 << len) - 1) << *shift;
    *shift = (*shift + len) % bits;
    mask as u32
}

fn file(random: &mut Random) -> (Vec<u8>, String) {
    let (width, height) = (length(random), length(random));
    let header_len = [12u32, 40, 40, 52, 56, 108, 124][random.below(7) as usize];
    let core = header_len == 12;
    let (compression, bits) = if core {
        (0, [1u16, 4, 8, 24][random.below(4) as usize])
    } else {
        [
            (0u32, 1u16),
            (0, 2),
            (0, 4),
            (0, 8),
            (0, 16),
            (0, 24),
            (0, 32),
            (1, 8),
            (1, 8),
            (2, 4),
            (2, 4),
            (3, 16),
            (3, 32),
            (3, 32),
        ][random.below(14) as usize]
    };
    let has_runs = compression == 1 || compression == 2;
    let top_down = !core && random.chance(3) && (!has_runs || random.chance(20));
    let most_colors = if bits <= 8 { 1u32 << bits } else { 0 };
    let spare = u64::from(random.chance(20));
    let colors_used = if bits > 8 || random.chance(2) {
        0
    } else {
        random.range(1, u64::from(most_colors) + spare) as u32
    };

    let mut header = header_len.to_le_bytes().to_vec();
    if core {
        header.extend((width as u16).to_le_bytes());
        header.extend((height as u16).to_le_bytes());
    } else {
        header.extend(width.to_le_bytes());
        header.extend((if top_down { -(height as i32) } else { height as i32 }).to_le_bytes());
    }
    header.extend([1, 0]);
    header.extend(bits.to_le_bytes());
    if !core {
        header.extend(compression.to_le_bytes());
        header.extend(random.bytes(12));
        header.extend(colors_used.to_le_bytes());
        header.extend(random.bytes(4));
    }
    let mut masks = if bits == 16 {
        [0xf800, 0x07e0, 0x001f, 0]
    } else {
        [0x00ff_0000, 0xff00, 0xff, [0, 0xff00_0000][random.below(2) as usize]]
    };
    match random.below(4) {
        0 if bits == 32 => masks = [0xff00_0000, 0x00ff_0000, 0xff00, 0],
        1 | 2 => {
            let mut shift = random.below(4) as u32;
            for i in 0..4 {
                let wanted = i < 3 || random.chance(2);
                masks[i] = if wanted { mask(random, &mut shift, bits.into()) } else { 0 };
            }
        }
        _ => {}
    }
    for mask in masks {
        header.extend(mask.to_le_bytes());
    }
    // Masks after a header without room for them are part of the file.
    let mut end = header_len as usize;
    if compression == 3 && [40, 108, 124].contains(&header_len) {
        end += 12;
    }
    header.resize(end.max(header.len().min(end)), 0);
    header.truncate(end);
    if bits <= 8 {
        let count = if colors_used == 0 { most_colors } else { colors_used };
        header.extend(random.bytes(count as usize * if core { 3 } else { 4 }));
    }
    let gap = [0, 0, 0, 5][random.below(4) as usize];
    header.extend(random.bytes(gap));

    let mut out = b"BM".to_vec();
    out.extend(random.bytes(8));
    out.extend((14 + header.len() as u32).to_le_bytes());
    out.extend(header);
    let mut pixels = if has_runs {
        runs(random, width, height, bits == 4)
    } else {
        picture(random, (width * u32::from(bits)).div_ceil(32) * 4, height, 1)
    };
    if random.chance(20) {
        pixels.truncate(random.below(pixels.len() as u64 + 1) as usize);
    }
    out.extend(pixels);
    (out, format!("{width}x{height} header {header_len} compression {compression} bits {bits}"))
}

#[test]
fn decodes_the_same_pixels() {
    const SEED: u64 = 101;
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
    println!("bmp, seed {SEED}, {files} files: whole {whole:?}, damaged {damaged:?}");
}
