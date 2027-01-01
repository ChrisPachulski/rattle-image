//! The PNG encoder with the settings that the image crate has by default: the fastest compression, and for
//! each row the filter that seems best.

use super::CrcTables;
use super::chunks::Color;
use super::filter::filter_best;
use crate::zlib::{Compressor, store};

struct Writer {
    out: Vec<u8>,
    crc: CrcTables,
}

impl Writer {
    fn chunk(&mut self, kind: &[u8; 4], body: &[u8]) {
        self.out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        self.out.extend_from_slice(kind);
        self.out.extend_from_slice(body);
        let sum = !self.crc.add(self.crc.add(u32::MAX, kind), body);
        self.out.extend_from_slice(&sum.to_be_bytes());
    }
}

/// How large a stream is that is not compressed.
fn stored_size(length: usize) -> usize {
    (length.saturating_sub(1) / 65535) * (65535 + 5) + (length % 65535 + 5) + 6
}

/// The whole file. The width and the height are not 0, and samples of 16 bits have their high byte
/// first.
pub(crate) fn encode(
    width: u32,
    height: u32,
    color: Color,
    depth: u8,
    icc_profile: &[u8],
    exif: &[u8],
    samples: &[u8],
) -> Vec<u8> {
    let mut writer = Writer { out: b"\x89PNG\r\n\x1a\n".to_vec(), crc: CrcTables::new() };
    let kind = match color {
        Color::Grayscale => 0,
        Color::Rgb => 2,
        Color::Indexed => 3,
        Color::GrayscaleAlpha => 4,
        Color::Rgba => 6,
    };
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[depth, kind, 0, 0, 0]);
    writer.chunk(b"IHDR", header.as_slice());
    if !icc_profile.is_empty() {
        let mut compressor = Compressor::new();
        compressor.add(icc_profile);
        let mut body = b"_\0\0".to_vec();
        body.extend_from_slice(compressor.finish().as_slice());
        writer.chunk(b"iCCP", body.as_slice());
    }
    if !exif.is_empty() {
        writer.chunk(b"eXIf", exif);
    }

    let size = color.samples() * usize::from(depth / 8);
    let length = width as usize * size;
    let zeros = vec![0u8; length];
    let mut above = zeros.as_slice();
    let mut filtered = vec![0u8; length + 1];
    let mut compressor = Compressor::new();
    for row in samples.chunks_exact(length) {
        let filter = filter_best(size, above, row, &mut filtered[1..]);
        filtered[0] = filter.number();
        compressor.add(filtered.as_slice());
        above = row;
    }
    let mut compressed = compressor.finish();
    if compressed.len() > stored_size((length + 1) * height as usize) {
        let mut raw = Vec::with_capacity((length + 1) * height as usize);
        for row in samples.chunks_exact(length) {
            raw.push(0);
            raw.extend_from_slice(row);
        }
        compressed = store(raw.as_slice());
    }
    for chunk in compressed.chunks((u32::MAX >> 1) as usize) {
        writer.chunk(b"IDAT", chunk);
    }
    writer.chunk(b"IEND", &[]);
    writer.out
}
