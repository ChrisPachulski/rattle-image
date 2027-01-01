//! The JPEG encoder of the image crate: baseline, with as much colour as brightness.

use super::bits::un_zig_zag;
use super::fdct::fdct;
use super::tables::{CodeTable, STANDARD_AC, STANDARD_DC};

const LUMA_QUANTIZATION: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const CHROMA_QUANTIZATION: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// The most of an ICC profile that fits in one segment.
const ICC_CHUNK: usize = 65533 - 14;

/// The length and the bits of the code for each symbol.
type Codes = [(u8, u16); 256];

fn codes((counts, symbols): &CodeTable) -> Codes {
    let mut codes = [(0u8, 0u16); 256];
    let mut symbols = symbols.iter();
    let mut code = 0u16;
    for (length, count) in counts.iter().enumerate().skip(1) {
        code <<= 1;
        for symbol in symbols.by_ref().take(usize::from(*count)) {
            codes[usize::from(*symbol)] = (length as u8, code);
            code += 1;
        }
    }
    codes
}

struct Component {
    quantization: [u8; 64],
    dc_codes: Codes,
    ac_codes: Codes,
    last_dc: i32,
}

struct BitWriter {
    out: Vec<u8>,
    accumulator: u32,
    count: u8,
}

impl BitWriter {
    fn write_bits(&mut self, bits: u16, count: u8) {
        if count == 0 {
            return;
        }
        self.count += count;
        self.accumulator |= u32::from(bits) << (32 - self.count);
        while self.count >= 8 {
            let byte = (self.accumulator >> 24) as u8;
            self.out.push(byte);
            if byte == 0xff {
                self.out.push(0);
            }
            self.count -= 8;
            self.accumulator <<= 8;
        }
    }

    fn write_code(&mut self, symbol: u8, codes: &Codes) {
        let (length, code) = codes[usize::from(symbol)];
        self.write_bits(code, length);
    }

    /// Transforms and writes one block of samples.
    fn write_block(&mut self, samples: &[u8; 64], component: &mut Component) {
        let mut block = [0i32; 64];
        fdct(samples, &mut block);
        for (coefficient, step) in block.iter_mut().zip(component.quantization) {
            *coefficient = ((*coefficient / 8) as f32 / f32::from(step)).round() as i32;
        }

        let (length, bits) = split(block[0] - component.last_dc);
        component.last_dc = block[0];
        self.write_code(length, &component.dc_codes);
        self.write_bits(bits, length);

        let mut zeros = 0u8;
        for position in 1..64 {
            let coefficient = block[un_zig_zag(position)];
            if coefficient == 0 {
                zeros += 1;
                continue;
            }
            while zeros > 15 {
                self.write_code(0xf0, &component.ac_codes);
                zeros -= 16;
            }
            let (length, bits) = split(coefficient);
            self.write_code((zeros << 4) | length, &component.ac_codes);
            self.write_bits(bits, length);
            zeros = 0;
        }
        if zeros > 0 {
            self.write_code(0, &component.ac_codes);
        }
    }
}

/// How many bits a number takes, and those bits. Negative ones are written as one less.
fn split(number: i32) -> (u8, u16) {
    let length = 16 - (number.unsigned_abs() as u16).leading_zeros();
    let mask = (1u32 << length) - 1;
    let bits = if number < 0 { number - 1 } else { number };
    (length as u8, (bits as u32 & mask) as u16)
}

fn segment(out: &mut Vec<u8>, marker: u8, parts: &[&[u8]]) {
    let length: usize = parts.iter().map(|part| part.len()).sum();
    out.extend_from_slice(&[0xff, marker]);
    out.extend_from_slice(&(length as u16).wrapping_add(2).to_be_bytes());
    for part in parts {
        out.extend_from_slice(part);
    }
}

pub(crate) struct Encoder<'a> {
    pub(crate) width: u16,
    pub(crate) height: u16,
    /// One sample to a pixel, or RGB.
    pub(crate) is_grey: bool,
    /// From 1 to 100.
    pub(crate) quality: u8,
    pub(crate) exif: &'a [u8],
    pub(crate) icc_profile: &'a [u8],
}

impl Encoder<'_> {
    /// The whole file. There must be as many samples as the size says. `None` if the ICC profile is too
    /// large.
    pub(crate) fn encode(&self, samples: &[u8]) -> Option<Vec<u8>> {
        let scale = match u32::from(self.quality.clamp(1, 100)) {
            quality if quality < 50 => 5000 / quality,
            quality => 200 - quality * 2,
        };
        let table = |mut quantization: [u8; 64], which: usize| {
            for step in &mut quantization {
                *step = ((u32::from(*step) * scale + 50) / 100).clamp(1, 255) as u8;
            }
            Component {
                quantization,
                dc_codes: codes(&STANDARD_DC[which]),
                ac_codes: codes(&STANDARD_AC[which]),
                last_dc: 0,
            }
        };
        let mut components = vec![table(LUMA_QUANTIZATION, 0)];
        if !self.is_grey {
            components.push(table(CHROMA_QUANTIZATION, 1));
            components.push(table(CHROMA_QUANTIZATION, 1));
        }

        let mut out = vec![0xff, 0xd8];
        self.write_headers(&mut out, components.as_slice())?;
        let mut writer = BitWriter { out, accumulator: 0, count: 0 };
        self.write_blocks(&mut writer, samples, components.as_mut_slice());
        writer.write_bits(0x7f, 7);
        writer.out.extend_from_slice(&[0xff, 0xd9]);
        Some(writer.out)
    }

    fn write_headers(&self, out: &mut Vec<u8>, components: &[Component]) -> Option<()> {
        segment(out, 0xe0, &[b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0"]);
        if !self.exif.is_empty() {
            segment(out, 0xe1, &[b"Exif\0\0", self.exif]);
        }
        let chunks = self.icc_profile.chunks(ICC_CHUNK);
        let count = u8::try_from(chunks.len()).ok()?;
        for (i, chunk) in chunks.enumerate() {
            segment(out, 0xe2, &[b"ICC_PROFILE\0", &[i as u8 + 1, count], chunk]);
        }

        let mut frame = vec![8u8];
        frame.extend_from_slice(&self.height.to_be_bytes());
        frame.extend_from_slice(&self.width.to_be_bytes());
        frame.push(components.len() as u8);
        let mut scan = vec![components.len() as u8];
        for i in 0..components.len() as u8 {
            let table = i.min(1);
            frame.extend_from_slice(&[i + 1, 0x11, table]);
            scan.extend_from_slice(&[i + 1, table << 4 | table]);
        }
        scan.extend_from_slice(&[0, 63, 0]);
        segment(out, 0xc0, &[frame.as_slice()]);

        for (i, component) in components.iter().take(2).enumerate() {
            let mut table = vec![i as u8];
            for position in 0..64 {
                table.push(component.quantization[un_zig_zag(position)]);
            }
            segment(out, 0xdb, &[table.as_slice()]);
        }
        for i in 0..components.len().min(2) {
            for (class, (counts, symbols)) in [(0, &STANDARD_DC[i]), (0x10, &STANDARD_AC[i])] {
                segment(out, 0xc4, &[&[class | i as u8], &counts[1..], symbols]);
            }
        }
        segment(out, 0xda, &[scan.as_slice()]);
        Some(())
    }

    fn write_blocks(&self, writer: &mut BitWriter, samples: &[u8], components: &mut [Component]) {
        let (width, height) = (usize::from(self.width), usize::from(self.height));
        for top in (0..height).step_by(8) {
            for left in (0..width).step_by(8) {
                let mut blocks = [[0u8; 64]; 3];
                for i in 0..64 {
                    // The edges of the image are repeated in what is outside.
                    let x = (left + i % 8).min(width - 1);
                    let y = (top + i / 8).min(height - 1);
                    let at = y * width + x;
                    if self.is_grey {
                        blocks[0][i] = samples[at];
                    } else {
                        let pixel = &samples[at * 3..at * 3 + 3];
                        let converted = rgb_to_ycbcr(pixel[0], pixel[1], pixel[2]);
                        blocks[0][i] = converted.0;
                        blocks[1][i] = converted.1;
                        blocks[2][i] = converted.2;
                    }
                }
                for (block, component) in blocks.iter().zip(components.iter_mut()) {
                    writer.write_block(block, component);
                }
            }
        }
    }
}

/// With the factors of the standard times 65536.
fn rgb_to_ycbcr(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    const HALF: i32 = (1 << 15) - 1;
    const MIDDLE: i32 = (128 << 16) + HALF;
    let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
    let y = (19595 * r + 38469 * g + 7471 * b + HALF) >> 16;
    let cb = (-11059 * r - 21709 * g + 32768 * b + MIDDLE) >> 16;
    let cr = (32768 * r - 27439 * g - 5329 * b + MIDDLE) >> 16;
    (y as u8, cb as u8, cr as u8)
}
