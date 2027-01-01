//! Writes JPEGs that no encoder does: lossless ones, any order of scans, a height that comes last. And
//! damages files by whole segments.

use crate::Random;

/// A Huffman table for writing: the length and the bits of the code of each symbol.
struct Codes {
    counts: [u8; 16],
    symbols: Vec<u8>,
    codes: Vec<(u8, u32)>,
}

impl Codes {
    /// Gives these symbols codes of any length that is allowed, in any order.
    fn random(random: &mut Random, mut symbols: Vec<u8>) -> Codes {
        for i in (1..symbols.len()).rev() {
            symbols.swap(i, random.below(i as u64 + 1) as usize);
        }
        let mut counts = [0u8; 16];
        let mut left = symbols.len() as u64;
        // How many codes of the current length are free. One always stays, as no code may be all ones.
        let mut free = 1u64;
        for (i, count) in counts.iter_mut().enumerate() {
            free *= 2;
            // So many have to go on for the symbols that are left.
            let longest = 1u64 << (15 - i);
            let kept = (left / longest + 2).min(free);
            let n = if i == 15 { left } else { random.below((free - kept).min(left).min(255) + 1) };
            *count = n as u8;
            free -= n;
            left -= n;
        }
        assert_eq!(left, 0);
        let mut codes = vec![(0, 0); 256];
        let (mut code, mut next) = (0u32, symbols.iter());
        for (i, count) in counts.iter().enumerate() {
            code <<= 1;
            for symbol in next.by_ref().take(usize::from(*count)) {
                codes[usize::from(*symbol)] = (i as u8 + 1, code);
                code += 1;
            }
        }
        Codes { counts, symbols, codes }
    }

    fn segment(&self, class_and_index: u8) -> Vec<u8> {
        segment(0xc4, &[&[class_and_index], self.counts.as_slice(), &self.symbols].concat())
    }
}

fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
    [&[0xff, marker], ((body.len() + 2) as u16).to_be_bytes().as_slice(), body].concat()
}

#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    fn put(&mut self, bits: u32, count: u8) {
        self.held = self.held << count | u64::from(bits);
        self.count += u32::from(count);
        while self.count >= 8 {
            self.count -= 8;
            let byte = (self.held >> self.count) as u8;
            self.out.push(byte);
            if byte == 0xff {
                self.out.push(0);
            }
        }
    }

    fn symbol(&mut self, codes: &Codes, symbol: u8) {
        let (length, code) = codes.codes[usize::from(symbol)];
        assert_ne!(length, 0);
        self.put(code, length);
    }

    /// A number behind the symbol that says how long it is.
    fn number(&mut self, number: i32) {
        let size = size(number);
        let bits = if number < 0 { number - 1 } else { number };
        self.put(bits as u32 & ((1 << size) - 1), size);
    }

    fn pad(&mut self) {
        if self.count > 0 {
            self.put((1 << (8 - self.count)) - 1, (8 - self.count) as u8);
        }
    }

    fn restart(&mut self, n: usize) {
        self.pad();
        self.out.extend([0xff, 0xd0 + (n % 8) as u8]);
    }
}

fn size(number: i32) -> u8 {
    (32 - number.unsigned_abs().leading_zeros()) as u8
}

fn frame(kind: u8, precision: u8, w: u32, h: u32, components: &[[u8; 3]]) -> Vec<u8> {
    let mut body = vec![precision];
    body.extend((h as u16).to_be_bytes());
    body.extend((w as u16).to_be_bytes());
    body.push(components.len() as u8);
    body.extend(components.concat());
    segment(0xc0 + kind, &body)
}

/// A lossless image of samples that are next to each other. Most of them can be decoded.
pub fn lossless(random: &mut Random, samples: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (width, height) = (w as usize, h as usize);
    let count = samples.len() / width / height;
    let predictor =
        if random.chance(40) { random.below(10) as u8 } else { random.range(1, 7) as u8 };
    let shift = if random.chance(3) { random.below(8) as u32 } else { 0 };
    let rows = if random.chance(3) { random.range(1, 9) as usize } else { 0 };
    let kind = if random.chance(30) { 11 } else { 3 };
    let precision = if random.chance(30) { random.range(2, 16) as u8 } else { 8 };
    let codes = Codes::random(random, (0..=16).collect());

    let value = |c: usize, x: usize, y: usize| -> i32 {
        i32::from(samples[(y * width + x) * count + c] >> shift)
    };
    let mut bits = Bits::default();
    for y in 0..height {
        let is_start = y == 0 || (rows > 0 && y % rows == 0);
        if is_start && y > 0 {
            bits.restart(y / rows - 1);
        }
        for x in 0..width {
            for c in 0..count {
                let left = || value(c, x - 1, y);
                let above = || value(c, x, y - 1);
                let prediction = match (x, is_start) {
                    (0, true) => 1 << (7 - shift),
                    (_, true) => left(),
                    (0, _) => above(),
                    _ => {
                        let corner = value(c, x - 1, y - 1);
                        match predictor {
                            1 => left(),
                            2 => above(),
                            3 => corner,
                            4 => left() + above() - corner,
                            5 => left() + ((above() - corner) >> 1),
                            6 => above() + ((left() - corner) >> 1),
                            _ => (left() + above()) >> 1,
                        }
                    }
                };
                let difference = value(c, x, y) - prediction;
                bits.symbol(&codes, size(difference));
                bits.number(difference);
            }
        }
    }
    bits.pad();

    let mut out = vec![0xff, 0xd8];
    match random.below(4) {
        0 => out.extend(segment(0xee, b"Adobe\0\x64\0\0\0\0\0")),
        1 => out.extend(segment(0xe0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0")),
        _ => {}
    }
    let index = random.below(4) as u8;
    let factors =
        if count == 1 || random.chance(20) { random.range(1, 2) as u8 * 0x11 } else { 0x11 };
    let components: Vec<[u8; 3]> = (0..count).map(|c| [c as u8, factors, 0]).collect();
    let header = frame(kind, precision, w, h, &components);
    if random.chance(2) {
        out.extend(codes.segment(index));
        out.extend(header);
    } else {
        out.extend(header);
        out.extend(codes.segment(index));
    }
    if rows > 0 {
        out.extend(segment(0xdd, &((rows * width) as u16).to_be_bytes()));
    }
    let mut scan = vec![count as u8];
    for c in 0..count {
        scan.extend([c as u8, index << 4]);
    }
    scan.extend([predictor, 0, shift as u8]);
    out.extend(segment(0xda, &scan));
    out.extend(bits.out);
    if random.chance(4) {
        out.extend(segment(0xfe, b"behind the data"));
    }
    out.extend([0xff, 0xd9]);
    out
}

/// What to do about the height.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Height {
    InFrame,
    BeforeScan,
    AfterScan,
}

/// A component and its place among the blocks of a scan.
struct Part {
    index: usize,
    across: usize,
    down: usize,
    last_dc: i32,
}

/// A baseline image of random coefficients, whose scans have any components in any order.
pub fn sequential(random: &mut Random, w: u32, h: u32, count: usize) -> Vec<u8> {
    let is_plain = random.chance(3);
    let factors: Vec<(usize, usize)> = (0..count)
        .map(|c| match random.below(3) {
            _ if is_plain => (1, 1),
            0 if c > 0 => (1, 1),
            1 => ([1, 2, 4][random.below(3) as usize], random.range(1, 4) as usize),
            _ => (random.range(1, 2) as usize, random.range(1, 2) as usize),
        })
        .collect();
    let (h_max, v_max) =
        (factors.iter().map(|f| f.0).max().unwrap(), factors.iter().map(|f| f.1).max().unwrap());
    let height = match random.below(8) {
        0 => Height::BeforeScan,
        1 => Height::AfterScan,
        _ => Height::InFrame,
    };
    let dnl = segment(0xdc, &(h as u16).to_be_bytes());
    let dc = Codes::random(random, (0..12).collect());
    let ac = Codes::random(random, (0..=255).collect());
    let is_sparse = random.chance(2);
    let mut interval = 0;

    let mut out = vec![0xff, 0xd8];
    let steps: Vec<u8> = (0..64).map(|i| (i / 4 + random.below(20)) as u8).collect();
    out.extend(segment(0xdb, &[&[0], steps.as_slice()].concat()));
    out.extend(dc.segment(0));
    out.extend(ac.segment(0x10));
    let components: Vec<[u8; 3]> = factors
        .iter()
        .enumerate()
        .map(|(c, (across, down))| [c as u8 + 1, (across << 4 | down) as u8, 0])
        .collect();
    let kind = random.below(2) as u8;
    out.extend(frame(kind, 8, w, if height == Height::InFrame { h } else { 0 }, &components));
    if height == Height::BeforeScan {
        out.extend(&dnl);
    }

    let mut order: Vec<usize> = (0..count).collect();
    if random.chance(2) {
        order.swap(0, random.below(count as u64) as usize);
    }
    if random.chance(6) {
        // Once more, or one that is left out.
        order.push(random.below(count as u64) as usize);
    } else if random.chance(12) {
        order.pop();
    }
    while !order.is_empty() {
        let is_all = random.chance(2);
        let mut n = if is_all { order.len() } else { random.range(1, order.len() as u64) as usize };
        let mut indices: Vec<usize> = order[..n].to_vec();
        indices.dedup();
        while (1..indices.len()).any(|i| indices[..i].contains(&indices[i])) {
            indices.pop();
            n = indices.len();
        }
        order.drain(..n);
        if random.chance(4) {
            interval = random.below(9) as usize;
            out.extend(segment(0xdd, &(interval as u16).to_be_bytes()));
        }
        if random.chance(8) {
            out.extend(segment(0xfe, b"between"));
        }
        let mut scan = vec![indices.len() as u8];
        for index in &indices {
            scan.extend([*index as u8 + 1, 0]);
        }
        scan.extend([0, 63, 0]);
        out.extend(segment(0xda, &scan));

        let is_single = indices.len() == 1;
        let (columns, rows) = if is_single {
            let (across, down) = factors[indices[0]];
            ((w as usize * across).div_ceil(h_max * 8), (h as usize * down).div_ceil(v_max * 8))
        } else {
            ((w as usize).div_ceil(h_max * 8), (h as usize).div_ceil(v_max * 8))
        };
        let mut parts: Vec<Part> = indices
            .iter()
            .map(|index| {
                let (across, down) = if is_single { (1, 1) } else { factors[*index] };
                Part { index: *index, across, down, last_dc: 0 }
            })
            .collect();
        let mut bits = Bits::default();
        for mcu in 0..columns * rows {
            if interval > 0 && mcu > 0 && mcu % interval == 0 {
                bits.restart(mcu / interval - 1);
                parts.iter_mut().for_each(|part| part.last_dc = 0);
            }
            for part in &mut parts {
                for _ in 0..part.across * part.down {
                    let next = random.below(200) as i32 - 100 + 10 * part.index as i32;
                    bits.symbol(&dc, size(next - part.last_dc));
                    bits.number(next - part.last_dc);
                    part.last_dc = next;
                    coefficients(random, &mut bits, &ac, is_sparse);
                }
            }
        }
        bits.pad();
        out.extend(bits.out);
    }
    if height == Height::AfterScan {
        out.extend(&dnl);
    }
    if random.chance(8) {
        out.extend(segment(0xe5, b"at the end"));
    }
    out.extend([0xff, 0xd9]);
    out
}

/// All of a block but the first. Now and then there are more of them than fit.
fn coefficients(random: &mut Random, bits: &mut Bits, codes: &Codes, is_sparse: bool) {
    let mut position = 1;
    while position < 64 {
        if random.chance(if is_sparse { 2 } else { 30 }) {
            return bits.symbol(codes, 0);
        }
        if random.chance(40) {
            bits.symbol(codes, 0xf0);
            position += 16;
            continue;
        }
        let run = random.below(if is_sparse { 12 } else { 3 }) as usize;
        if position + run > 63 && !random.chance(50) {
            return bits.symbol(codes, 0);
        }
        let limit = [3, 3, 40, 300][random.below(4) as usize];
        let number = random.range(1, limit) as i32 * if random.chance(2) { 1 } else { -1 };
        bits.symbol(codes, (run << 4) as u8 | size(number));
        bits.number(number);
        position += run + 1;
    }
}

/// The file with one or two whole segments left out, repeated, moved, or of another kind. A scan and its
/// data are one.
pub fn damage_segments(random: &mut Random, bytes: &[u8]) -> Vec<u8> {
    let mut segments: Vec<Vec<u8>> = Vec::new();
    let mut start = 0;
    let mut at = 2;
    while at + 1 < bytes.len() {
        if bytes[at] == 0xff && !matches!(bytes[at + 1], 0 | 0xd0..=0xd7 | 0xff) {
            segments.push(bytes[start..at].to_vec());
            start = at;
            let has_body = bytes[at + 1] != 0xd9 && at + 3 < bytes.len();
            let len = if has_body { u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) } else { 0 };
            at += 2 + usize::from(len);
        } else {
            at += 1;
        }
    }
    segments.push(bytes[start.min(bytes.len())..].to_vec());
    for _ in 0..random.range(1, 2) {
        let i = random.below(segments.len() as u64) as usize;
        let j = random.below(segments.len() as u64) as usize;
        match random.below(5) {
            0 if segments.len() > 1 => drop(segments.remove(i)),
            1 => segments.insert(j, segments[i].clone()),
            2 => segments.swap(i, j),
            3 if segments[i].len() > 1 => {
                let kinds = [
                    0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc8, 0xc9, 0xca, 0xcb, 0xcc, 0xcd, 0xd0,
                    0xd8, 0xd9, 0xda, 0xdb, 0xdc, 0xdd, 0xde, 0xe0, 0xe1, 0xe2, 0xee, 0xfe, 0x01,
                ];
                segments[i][1] = kinds[random.below(kinds.len() as u64) as usize];
            }
            _ => {
                let height = (random.below(40) as u16).to_be_bytes();
                let new = match random.below(4) {
                    0 => segment(0xdc, &height),
                    1 => segment(0xdd, &height),
                    2 => segment(0xcc, &[0, 16]),
                    _ => segment(0xfe, &[0xff, 0xd9, 0xff, 0xda]),
                };
                segments.insert(j, new);
            }
        }
    }
    segments.concat()
}
