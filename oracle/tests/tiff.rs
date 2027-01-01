//! The TIFF decoder of rattle_image against image 0.25.10 with tiff 0.11.3.
//!
//! The files are put together here, because no encoder writes all that there is: strips and tiles,
//! planes, BigTIFF, both byte orders, extra samples and values of odd types. Only the pixels are
//! compressed by real encoders.

use std::io::Write;

use jpeg_encoder::{Encoder, SamplingFactor};
use oracle_image::images::{Counts, compare, length, picture};
use oracle_image::jpegs::{damage_segments, lossless, sequential};
use oracle_image::{Random, mutate};

struct Entry {
    tag: u16,
    kind: u16,
    count: u64,
    bytes: Vec<u8>,
}

struct File {
    big_endian: bool,
    bigtiff: bool,
    /// Everything but the header and the directory.
    data: Vec<u8>,
    entries: Vec<Entry>,
}

impl File {
    fn number(&self, value: u64, len: usize) -> Vec<u8> {
        if self.big_endian {
            value.to_be_bytes()[8 - len..].to_vec()
        } else {
            value.to_le_bytes()[..len].to_vec()
        }
    }

    fn start(&self) -> u64 {
        if self.bigtiff { 16 } else { 8 }
    }

    /// Adds a tag whose numbers have the type `kind`.
    fn tag(&mut self, tag: u16, kind: u16, values: &[u64]) {
        let len = match kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            _ => 8,
        };
        let bytes = values.iter().flat_map(|value| self.number(*value, len)).collect();
        self.entries.push(Entry { tag, kind, count: values.len() as u64, bytes });
    }

    /// The same with a type that fits, or rarely with any.
    fn numbers(&mut self, random: &mut Random, tag: u16, values: &[u64]) {
        let max = values.iter().copied().max().unwrap_or(0);
        let kind = if random.chance(150) {
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16, 17, 18][random.below(16) as usize]
        } else if max < 256 && random.chance(12) {
            1
        } else if max < 65536 && !random.chance(25) {
            3
        } else {
            [4, 4, 4, 4, 13, 16, 18][random.below(7) as usize]
        };
        self.tag(tag, kind, values);
    }

    fn finish(mut self, random: &mut Random) -> Vec<u8> {
        let offset_len = if self.bigtiff { 8 } else { 4 };
        if !random.chance(10) {
            self.entries.sort_by_key(|entry| entry.tag);
        }
        let mut directory =
            self.number(self.entries.len() as u64, if self.bigtiff { 8 } else { 2 });
        for entry in std::mem::take(&mut self.entries) {
            directory.extend(self.number(entry.tag.into(), 2));
            directory.extend(self.number(entry.kind.into(), 2));
            directory.extend(self.number(entry.count, offset_len));
            let mut field = entry.bytes;
            if field.len() > offset_len {
                let offset = self.start() + self.data.len() as u64;
                self.data.extend(field);
                field = self.number(offset, offset_len);
            }
            field.resize(offset_len, 0);
            directory.extend(field);
        }
        let place = self.start() + self.data.len() as u64;
        // Another directory does not matter, unless it is this one.
        let next = if random.chance(100) { place } else { [0, 0, 8][random.below(3) as usize] };
        directory.extend(self.number(next, offset_len));

        let mut out = if self.big_endian { b"MM".to_vec() } else { b"II".to_vec() };
        if self.bigtiff {
            out.extend(self.number(43, 2));
            out.extend(self.number(8, 2));
            out.extend(self.number(0, 2));
        } else {
            out.extend(self.number(42, 2));
        }
        out.extend(self.number(place, offset_len));
        out.extend(self.data);
        out.extend(directory);
        out
    }
}

fn pack_bits(random: &mut Random, mut bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        if random.chance(30) {
            out.push(128);
        }
        let run = bytes.iter().take(128).take_while(|byte| **byte == bytes[0]).count();
        let len = if run > 1 {
            out.extend([(257 - run) as u8, bytes[0]]);
            run
        } else {
            let len = (random.range(1, 128) as usize).min(bytes.len());
            out.push(len as u8 - 1);
            out.extend(&bytes[..len]);
            len
        };
        bytes = &bytes[len..];
    }
    out
}

fn fax4(bytes: &[u8], width: u32) -> Vec<u8> {
    let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
    for row in bytes.chunks_exact(width.div_ceil(8) as usize) {
        let pixels = (0..width as usize).map(|x| {
            if row[x / 8] >> (7 - x % 8) & 1 == 1 { fax::Color::Black } else { fax::Color::White }
        });
        encoder.encode_line(pixels, width as u16).unwrap();
    }
    encoder.finish().unwrap().finish()
}

/// A JPEG of a kind that no encoder writes: here, the height can also come after the data.
fn written_jpeg(random: &mut Random, size: (u32, u32), channels: usize) -> Vec<u8> {
    let bytes = if channels % 2 == 1 && random.chance(3) {
        let samples = picture(random, size.0, size.1, channels);
        lossless(random, &samples, size.0, size.1)
    } else {
        sequential(random, size.0, size.1, channels)
    };
    match random.below(8) {
        0 => damage_segments(random, &bytes),
        1 => mutate(random, &bytes),
        _ => bytes,
    }
}

/// A JPEG of the pixels, and its tables apart if they are to be shared.
fn jpeg(random: &mut Random, size: (u32, u32), channels: usize, tables: bool) -> [Vec<u8>; 2] {
    use jpeg_encoder::ColorType;
    if channels == 2 || (!tables && random.chance(4)) {
        return [written_jpeg(random, size, channels), b"\xff\xd8\xff\xd9".to_vec()];
    }
    let color = match channels {
        1 => ColorType::Luma,
        3 => [ColorType::Rgb, ColorType::Ycbcr][random.below(2) as usize],
        _ => [ColorType::Cmyk, ColorType::CmykAsYcck, ColorType::Ycck][random.below(3) as usize],
    };
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, random.range(1, 100) as u8);
    let factor = [SamplingFactor::F_1_1, SamplingFactor::F_2_1, SamplingFactor::F_2_2];
    encoder.set_sampling_factor(factor[random.below(3) as usize]);
    encoder.set_progressive(!tables && random.chance(4));
    let pixels = picture(random, size.0, size.1, channels);
    encoder.encode(&pixels, size.0 as u16, size.1 as u16, color).unwrap();
    if !tables {
        return [out, Vec::new()];
    }
    let mut image = out[..2].to_vec();
    let mut shared = out[..2].to_vec();
    let mut at = 2;
    while out[at + 1] != 0xda {
        let len = 2 + usize::from(u16::from_be_bytes([out[at + 2], out[at + 3]]));
        let to = if [0xdb, 0xc4].contains(&out[at + 1]) { &mut shared } else { &mut image };
        to.extend(&out[at..at + len]);
        at += len;
    }
    image.extend(&out[at..]);
    shared.extend([0xff, 0xd9]);
    [image, shared]
}

struct Kind {
    interpretation: u64,
    samples: u64,
    extra: Vec<u64>,
    bits: u64,
    format: Option<u64>,
}

fn kind(random: &mut Random) -> Kind {
    let (interpretation, mut samples, bits) = match random.below(24) {
        0..=2 => (random.below(2), 1, 1),
        3..=5 => (random.below(2), 1, 8),
        6 | 7 => (random.below(2), 1, 16),
        8..=11 => (2, 3, 8),
        12 | 13 => (2, 3, 16),
        14 | 15 => (2, 3, 32),
        16 => (2, 4, [8, 16, 32][random.below(3) as usize]),
        17 | 18 => (5, 4, 8),
        19 => (5, 4, 16),
        20 => (6, 3, 8),
        // Mostly refused.
        _ => (
            random.below(11),
            random.range(1, 5),
            [1, 2, 4, 8, 12, 16, 24, 32, 64][random.below(9) as usize],
        ),
    };
    let mut extra = Vec::new();
    if interpretation > 1 && random.chance(4) {
        for _ in 0..random.range(1, 2) {
            extra.push(random.below(4));
            samples += 1;
        }
    }
    let format = match (bits, random.below(30)) {
        (_, 0) => Some(random.below(6)),
        (32, 1..=24) => Some(3),
        (_, 1..=15) => Some(1),
        _ => None,
    };
    Kind { interpretation, samples, extra, bits, format }
}

/// `size` is the width and height.
fn file(random: &mut Random, size: (u32, u32)) -> (Vec<u8>, String) {
    let Kind { interpretation, samples, extra, bits, format } = kind(random);
    let (width, height) = size;
    let planar = random.chance(5);
    let tiled = random.chance(3);
    let (piece_width, piece_height) = if tiled {
        let step = if random.chance(5) { 1 } else { 16 };
        let side = |random: &mut Random| {
            let most = if random.chance(3) { 20 } else { 5 };
            (step * random.range(1, most)) as u32
        };
        (side(random), side(random))
    } else {
        let rows = match random.below(4) {
            0 => height,
            1 => random.range(1, 8) as u32,
            2 => random.range(1, u64::from(height) + 3) as u32,
            _ => height.div_ceil(random.range(1, 4) as u32),
        };
        (width, rows)
    };
    let stored_samples = if planar { 1 } else { samples };
    let planes = if planar { samples } else { 1 };
    let (across, down) = (width.div_ceil(piece_width), height.div_ceil(piece_height));
    let row = (u64::from(piece_width) * bits * stored_samples).div_ceil(8) as u32;

    let can_be_jpeg = bits == 8 && stored_samples < 5;
    let compression = match random.below(14) {
        0..=2 => 1,
        3 | 4 => 5,
        5 | 6 => 8,
        7 => 0x80b2,
        8 | 9 => 0x8005,
        10 | 11 if can_be_jpeg => 7,
        10..=12 if bits == 1 && stored_samples == 1 => 4,
        13 if random.chance(4) => [2, 3, 6, 7, 0xc350, 0xc351, 99][random.below(7) as usize],
        _ => [1, 5, 8][random.below(3) as usize],
    };
    let predictor = match random.below(8) {
        _ if compression == 7 || bits < 8 && !random.chance(30) => 1,
        0..=2 => 2,
        3..=5 if bits == 32 => 3,
        6 if random.chance(20) => random.below(5),
        _ => 1,
    };
    let mut name = format!(
        "{width}x{height} interpretation {interpretation} samples {samples} extra {extra:?} bits \
         {bits} format {format:?} planar {planar} tiled {tiled} pieces {piece_width}x{piece_height} \
         compression {compression} predictor {predictor}"
    );

    let bigtiff = random.chance(8);
    let mut out =
        File { big_endian: random.chance(2), bigtiff, data: Vec::new(), entries: Vec::new() };
    name += &format!(" big endian {} bigtiff {bigtiff}", out.big_endian);
    let has_tables = compression == 7 && random.chance(2);
    let mut tables = Vec::new();
    let mut offsets = Vec::new();
    let mut lengths = Vec::new();
    for piece in 0..u64::from(across) * u64::from(down) * planes {
        let y = (piece / u64::from(across)) as u32 % down;
        let rows = if tiled { piece_height } else { piece_height.min(height - y * piece_height) };
        let bytes = if compression == 7 && can_be_jpeg {
            let size = (piece_width, rows);
            // One table for all, so the pictures get different quality than they were made with.
            let [image, shared] = jpeg(random, size, stored_samples as usize, has_tables);
            tables = shared;
            image
        } else {
            let pixels = picture(random, row, rows, 1);
            match compression {
                4 => fax4(&pixels, piece_width),
                5 => weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8)
                    .encode(&pixels)
                    .unwrap(),
                8 | 0x80b2 => {
                    let level = flate2::Compression::new(random.below(10) as u32);
                    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), level);
                    encoder.write_all(&pixels).unwrap();
                    encoder.finish().unwrap()
                }
                0x8005 => pack_bits(random, &pixels),
                _ => pixels,
            }
        };
        let gap = random.below(4) as usize;
        out.data.extend(random.bytes(gap));
        offsets.push(out.start() + out.data.len() as u64);
        lengths.push(bytes.len() as u64);
        out.data.extend(bytes);
    }

    out.numbers(random, 256, &[width.into()]);
    out.numbers(random, 257, &[height.into()]);
    let count = if random.chance(6) { 1 } else { samples };
    out.numbers(random, 258, &vec![bits; count as usize]);
    if compression != 1 || random.chance(2) {
        out.numbers(random, 259, &[compression]);
    }
    out.numbers(random, 262, &[interpretation]);
    if samples != 1 || random.chance(2) {
        out.numbers(random, 277, &[samples]);
    }
    if tiled {
        out.numbers(random, 322, &[piece_width.into()]);
        out.numbers(random, 323, &[piece_height.into()]);
        out.numbers(random, 324, &offsets);
        out.numbers(random, 325, &lengths);
    } else {
        out.numbers(random, 273, &offsets);
        if piece_height < height || random.chance(2) {
            out.numbers(random, 278, &[piece_height.into()]);
        }
        out.numbers(random, 279, &lengths);
    }
    if planar || random.chance(2) {
        out.numbers(random, 284, &[1 + u64::from(planar)]);
    }
    if predictor != 1 || random.chance(4) {
        out.numbers(random, 317, &[predictor]);
    }
    if !extra.is_empty() {
        out.numbers(random, 338, &extra);
    }
    if let Some(format) = format {
        let count = if random.chance(6) { 1 } else { samples };
        out.numbers(random, 339, &vec![format; count as usize]);
    }
    if has_tables {
        let tables: Vec<u64> = tables.iter().map(|byte| u64::from(*byte)).collect();
        out.tag(347, if random.chance(8) { 1 } else { 7 }, &tables);
    }
    if random.chance(4) {
        let value = random.below(11);
        out.numbers(random, 274, &[value]);
    }
    if random.chance(4) {
        // Often around the length from which on it is too long for the image.
        let most = if random.chance(2) { 8 } else { 600 };
        let count = random.range(0, most) as usize;
        let profile: Vec<u64> = random.bytes(count).iter().map(|b| u64::from(*b)).collect();
        out.tag(34675, if random.chance(4) { 1 } else { 7 }, &profile);
    }
    if random.chance(8) {
        let subsampling = [random.range(1, 2), random.range(1, 2)];
        out.numbers(random, 530, &subsampling);
    }
    if random.chance(8) {
        // Something that is not known, of a type that may not be known either.
        let (tag, kind) = (random.range(33000, 33010) as u16, random.below(20) as u16);
        out.tag(tag, kind, &[random.next()]);
    }
    (out.finish(random), name)
}

/// Changes an entry of the directory, which `mutate` rarely hits.
fn break_entry(random: &mut Random, bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let big_endian = bytes[0] == b'M';
    let number = |bytes: &[u8]| {
        bytes.iter().enumerate().fold(0usize, |sum, (i, byte)| {
            let place = if big_endian { bytes.len() - 1 - i } else { i };
            sum | usize::from(*byte) << (8 * place)
        })
    };
    let bigtiff = number(&bytes[2..4]) == 43;
    let (len, start, first) =
        if bigtiff { (20, number(&bytes[8..16]), 8) } else { (12, number(&bytes[4..8]), 2) };
    let count = number(&bytes[start..start + first]);
    let entry = start + first + len * random.below(count as u64) as usize;
    let field = if bigtiff { 12 } else { 8 };
    let at = match random.below(6) {
        0 => entry + random.below(2) as usize,
        1 => entry + 2 + usize::from(big_endian),
        2 => entry + 4 + random.below(field - 4) as usize,
        _ => entry + field as usize + random.below(len as u64 - field) as usize,
    };
    out[at] = match random.below(4) {
        0 => random.below(20) as u8,
        1 => out[at] ^ (1 << random.below(8)),
        2 => out[at].wrapping_add(1),
        _ => random.next() as u8,
    };
    out
}

#[test]
fn decodes_the_same_pixels() {
    const SEED: u64 = 111;
    let files: u64 = std::env::var("FILES").map_or(60_000, |n| n.parse().unwrap());
    let mut random = Random::new(SEED);
    let mut whole = Counts::default();
    let mut damaged = Counts::default();
    for i in 0..files {
        let size = (length(&mut random), length(&mut random));
        let (bytes, name) = file(&mut random, size);
        compare(&mut whole, &bytes, || format!("{i} {name}"));
        let broken = mutate(&mut random, &bytes);
        compare(&mut damaged, &broken, || format!("{i} damaged {name}"));
        let broken = break_entry(&mut random, &bytes);
        compare(&mut damaged, &broken, || format!("{i} with a broken entry {name}"));
    }
    println!("tiff, seed {SEED}, {files} files: whole {whole:?}, damaged {damaged:?}");
}

/// Pieces of many times the 32 KiB that the decompressors take in and hand out at once.
#[test]
fn decodes_the_same_large_pieces() {
    const SEED: u64 = 112;
    let files: u64 = std::env::var("FILES").map_or(60_000, |n| n.parse().unwrap()) / 60;
    let mut random = Random::new(SEED);
    let mut whole = Counts::default();
    let mut damaged = Counts::default();
    for i in 0..files {
        let size = (random.range(200, 1500) as u32, random.range(200, 1200) as u32);
        let (bytes, name) = file(&mut random, size);
        compare(&mut whole, &bytes, || format!("{i} {name}"));
        for _ in 0..4 {
            let broken = mutate(&mut random, &bytes);
            compare(&mut damaged, &broken, || format!("{i} damaged {name}"));
        }
    }
    println!("large tiff, seed {SEED}, {files} files: whole {whole:?}, damaged {damaged:?}");
}
