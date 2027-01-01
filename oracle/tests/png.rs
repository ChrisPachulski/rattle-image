//! The PNG decoder and encoder of rattle_image against image 0.25.10 with png 0.18.1.

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use oracle_image::images::{Counts, compare, length, picture};
use oracle_image::{Random, mutate};

/// First pixel and step across, then down, of the seven passes.
const PASSES: [[u32; 4]; 7] = [
    [0, 8, 0, 8],
    [4, 8, 0, 8],
    [0, 4, 4, 8],
    [2, 4, 0, 4],
    [0, 2, 2, 4],
    [1, 2, 0, 2],
    [0, 1, 1, 2],
];

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    let mut crc = flate2::Crc::new();
    crc.update(kind);
    crc.update(body);
    out.extend_from_slice(&crc.sum().to_be_bytes());
}

fn compress(random: &mut Random, data: &[u8]) -> Vec<u8> {
    match random.below(4) {
        0 => fdeflate::compress_to_vec(data),
        n => {
            let level = Compression::new(random.below(10) as u32);
            let mut encoder = ZlibEncoder::new(Vec::new(), level);
            if n == 1 && !data.is_empty() {
                let at = random.below(data.len() as u64) as usize;
                encoder.write_all(&data[..at]).unwrap();
                encoder.flush().unwrap();
                encoder.write_all(&data[at..]).unwrap();
            } else {
                encoder.write_all(data).unwrap();
            }
            encoder.finish().unwrap()
        }
    }
}

struct Image {
    width: u32,
    height: u32,
    depth: u8,
    color: u8,
    interlaced: bool,
}

impl Image {
    fn bits(&self) -> usize {
        let samples = [1, 0, 3, 1, 2, 0, 4][usize::from(self.color)];
        samples * usize::from(self.depth)
    }

    /// The rows, filtered in random ways, of one pass or the whole image.
    fn rows(&self, random: &mut Random, width: u32, height: u32) -> Vec<u8> {
        if width == 0 {
            return Vec::new();
        }
        let length = (width as usize * self.bits()).div_ceil(8);
        let size = self.bits().div_ceil(8);
        let pixels = picture(random, length as u32, height, 1);
        let mut above = vec![0u8; length];
        let mut out = Vec::new();
        let kind = random.below(8);
        for row in pixels.chunks(length) {
            let filter = if kind < 5 { kind } else { random.below(5) } as u8;
            out.push(if random.chance(4000) { 5 } else { filter });
            for i in 0..length {
                let left = if i >= size { i32::from(row[i - size]) } else { 0 };
                let corner = if i >= size { i32::from(above[i - size]) } else { 0 };
                let up = i32::from(above[i]);
                let near = left + up - corner;
                let distances = [(near - left).abs(), (near - up).abs(), (near - corner).abs()];
                let paeth = if distances[0] <= distances[1] && distances[0] <= distances[2] {
                    left
                } else if distances[1] <= distances[2] {
                    up
                } else {
                    corner
                };
                let predicted = [0, left, up, (left + up) / 2, paeth][usize::from(filter)];
                out.push(row[i].wrapping_sub(predicted as u8));
            }
            above = row.to_vec();
        }
        out
    }

    fn data(&self, random: &mut Random) -> Vec<u8> {
        if !self.interlaced {
            return self.rows(random, self.width, self.height);
        }
        let mut out = Vec::new();
        for [x, x_step, y, y_step] in PASSES {
            let width = self.width.saturating_sub(x).div_ceil(x_step);
            let height = self.height.saturating_sub(y).div_ceil(y_step);
            out.extend(self.rows(random, width, height));
        }
        out
    }
}

/// A chunk that may come before the image data, now and then with a length that it must not have.
fn extra(random: &mut Random, image: &Image) -> (&'static [u8; 4], Vec<u8>) {
    let (kind, body): (&[u8; 4], Vec<u8>) = match random.below(20) {
        0 => (b"gAMA", random.bytes(4)),
        1 => (b"cHRM", random.bytes(32)),
        2 => (b"sRGB", vec![random.below(5) as u8]),
        3 => (b"pHYs", random.bytes(9)),
        4 => (b"sBIT", random.bytes([1, 0, 3, 3, 2, 0, 4][usize::from(image.color)])),
        5 => (b"cICP", vec![1, 2, random.chance(20).into(), random.below(2) as u8]),
        6 => (b"bKGD", random.bytes([2, 0, 6, 1, 2, 0, 6][usize::from(image.color)])),
        7 => (b"acTL", vec![0, 0, 0, 2, 0, 0, 0, 0]),
        8 | 9 => {
            let mut body = vec![0, 0, 0, random.chance(8).into()];
            body.extend(image.width.to_be_bytes());
            body.extend(image.height.to_be_bytes());
            body.extend([0, 0, 0, 0, 0, 0, 0, random.chance(8).into(), 0, 1, 0, 9]);
            body.extend([random.below(4) as u8, random.chance(5).into()]);
            (b"fcTL", body)
        }
        10 => {
            let len = random.range(0, 400) as usize;
            let mut body = b"Comment\0".to_vec();
            body.extend(random.bytes(len));
            ([b"tEXt", b"zTXt", b"iTXt"][random.below(3) as usize], body)
        }
        11..=13 => {
            let mut body = b"icc\0\0".to_vec();
            if random.chance(8) {
                body = vec![b'x'; random.range(0, 82) as usize];
                body.extend([0, random.chance(4).into()]);
            }
            let len = random.range(0, 5000) as usize;
            // Some are larger than the limit.
            let profile = match random.below(60) {
                0 => vec![0; (8 << 20) + random.below(3) as usize - 1],
                1 => vec![0; (4 << 20) + random.below(3) as usize - 1],
                _ => random.bytes(len),
            };
            let mut compressed = compress(random, &profile);
            if random.chance(4) {
                compressed = mutate(random, &compressed);
            }
            body.extend(compressed);
            (b"iCCP", body)
        }
        14 | 15 => {
            let value = random.below(10) as u8;
            let mut body = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
            body.extend([value, 0, 0, 0]);
            (b"eXIf", body)
        }
        16 => (b"tIME", random.bytes(7)),
        17 => (b"prVt", {
            let len = random.below(300) as usize;
            random.bytes(len)
        }),
        18 if random.chance(5) => (b"CRIT", Vec::new()),
        18 if random.chance(5) => (b"fdAT", random.bytes(9)),
        18 if random.chance(5) => (b"IEND", Vec::new()),
        _ => {
            let len = random.below(3) as usize + image.width as usize % 9;
            (b"tRNS", random.bytes(len))
        }
    };
    let body = if random.chance(30) { mutate(random, &body) } else { body };
    (kind, body)
}

/// A file and what it is.
fn file(random: &mut Random) -> (Vec<u8>, String) {
    let (color, depth) = [
        (0, 1),
        (0, 2),
        (0, 4),
        (0, 8),
        (0, 16),
        (2, 8),
        (2, 16),
        (3, 1),
        (3, 2),
        (3, 4),
        (3, 8),
        (4, 8),
        (4, 16),
        (6, 8),
        (6, 16),
    ][random.below(15) as usize];
    let interlaced = random.chance(3);
    let image = Image { width: length(random), height: length(random), depth, color, interlaced };
    let mut name = format!("{}x{} color {color} depth {depth}", image.width, image.height);
    name += if interlaced { " interlaced" } else { "" };

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = image.width.to_be_bytes().to_vec();
    header.extend(image.height.to_be_bytes());
    header.extend([depth, color, 0, 0, interlaced.into()]);
    if random.chance(60) {
        header = mutate(random, &header);
        name += " odd header";
    }
    chunk(&mut out, b"IHDR", &header);

    let mut extras: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
    if color == 3 && !random.chance(100) || random.chance(30) {
        let count = if random.chance(2) { 1 << depth.min(8) } else { random.range(1, 256) };
        let spare = if random.chance(60) { 1 } else { 0 };
        extras.push((b"PLTE", random.bytes(count as usize * 3 + spare)));
        if random.chance(3) {
            let len = random.range(1, count) as usize + random.chance(6) as usize;
            extras.push((b"tRNS", random.bytes(len)));
        }
    } else if random.chance(3) {
        // A colour that the picture is likely to have.
        let value = [0, 0, 0, random.below(1 << depth.min(8)) as u8];
        let len = [2, 0, 6, 0, 2, 0, 0][usize::from(color)] + random.chance(20) as usize;
        extras.push((b"tRNS", value[2..].iter().copied().cycle().take(len).collect()));
    }
    for _ in 0..random.below(4) {
        let at = random.below(extras.len() as u64 + 1) as usize;
        extras.insert(at, extra(random, &image));
    }
    for (kind, body) in &extras {
        name += &format!(" {}:{}", kind.escape_ascii(), body.len());
        chunk(&mut out, kind, body);
    }

    let mut data = image.data(random);
    match random.below(40) {
        0 => data.truncate(random.below(data.len() as u64) as usize),
        1 => data.extend(picture(random, 100, 30, 1)),
        _ => {}
    }
    let mut compressed = compress(random, &data);
    if random.chance(8) {
        compressed = mutate(random, &compressed);
        name += " damaged data";
    }
    let largest = if random.chance(2) { compressed.len().max(1) as u64 } else { 200 };
    let mut rest = compressed.as_slice();
    loop {
        let len = (random.range(0, largest) as usize).min(rest.len());
        chunk(&mut out, b"IDAT", &rest[..len]);
        rest = &rest[len..];
        if rest.is_empty() {
            break;
        }
    }
    if random.chance(20) {
        let (kind, body) = extra(random, &image);
        chunk(&mut out, kind, &body);
    }
    if !random.chance(30) {
        chunk(&mut out, b"IEND", &[]);
    }
    (out, name)
}

#[test]
fn decodes_the_same_pixels() {
    const SEED: u64 = 61;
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
    println!("png, seed {SEED}, {files} files: whole {whole:?}, damaged {damaged:?}");
}

/// Files whose chunks need about as much memory as the limit allows.
#[test]
fn keeps_to_the_limit() {
    let mut random = Random::new(62);
    let mut counts = Counts::default();
    for total in [4usize << 20, 8 << 20, (8 << 20) - 128, (4 << 20) + 128, 5 << 20] {
        for spare in [0usize, 1, 2, 3, 127, 128, 129, 1000] {
            for kinds in [vec![b"tEXt"], vec![b"tEXt", b"zTXt"], vec![b"eXIf"], vec![b"gAMA"]] {
                let image = Image { width: 9, height: 9, depth: 8, color: 2, interlaced: false };
                let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
                chunk(&mut out, b"IHDR", &[0, 0, 0, 9, 0, 0, 0, 9, 8, 2, 0, 0, 0]);
                for kind in &kinds {
                    chunk(&mut out, kind, &vec![b'a'; (total - spare) / kinds.len()]);
                }
                let cut = random.chance(3).then_some(out.len() - 5000);
                let data = image.data(&mut random);
                chunk(&mut out, b"IDAT", &fdeflate::compress_to_vec(&data));
                chunk(&mut out, b"IEND", &[]);
                out.truncate(cut.unwrap_or(out.len()));
                compare(&mut counts, &out, || format!("{total} - {spare} {}", kinds.len()));
            }
        }
    }
    println!("png limits: {counts:?}");
}
