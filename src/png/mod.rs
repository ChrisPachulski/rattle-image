//! PNG: all colour types and depths, interlaced or not, but no animation. A port of the png crate.
//!
//! Like there, damage in parts that are not needed is ignored: checksums of unimportant chunks, the
//! checksum at the end of the compressed data, and what comes after the image.

mod chunks;
mod encoder;
mod filter;
mod rows;

use std::fmt;
use std::io::{Error, ErrorKind};

use crate::kernels;

pub(crate) use chunks::{Color, PngDecoder};
pub(crate) use encoder::encode;

#[derive(Debug)]
pub(crate) enum PngError {
    Io(ErrorKind),
    Format(String),
    LimitsExceeded,
}

impl fmt::Display for PngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PngError::Io(kind) => write!(f, "{}", Error::from(*kind)),
            PngError::Format(message) => f.write_str(message.as_str()),
            PngError::LimitsExceeded => f.write_str("limits are exceeded"),
        }
    }
}

fn format_error<T>(message: String) -> Result<T, PngError> {
    Err(PngError::Format(message))
}

/// Each byte's part of a checksum, for bytes 0 to 3 of a group of 4.
struct CrcTables {
    tables: [[u32; 256]; 4],
}

impl CrcTables {
    fn new() -> CrcTables {
        let mut tables = [[0u32; 256]; 4];
        for i in 0..256usize {
            let mut value = i as u32;
            for _ in 0..8 {
                value = if value & 1 != 0 { value >> 1 ^ 0xedb8_8320 } else { value >> 1 };
            }
            tables[0][i] = value;
        }
        for i in 0..256usize {
            for t in 1..4usize {
                let before = tables[t - 1][i];
                tables[t][i] = before >> 8 ^ tables[0][(before & 0xff) as usize];
            }
        }
        CrcTables { tables }
    }

    /// Adds bytes to a checksum that starts as `u32::MAX` and has to be inverted at the end.
    fn add(&self, crc: u32, bytes: &[u8]) -> u32 {
        if bytes.len() < 64 || !kernels::has_avx2() {
            return self.add_by_table(crc, bytes);
        }
        let (most, rest) = bytes.split_at(bytes.len() / 16 * 16);
        self.add_by_table(self.add_by_table(0, &kernels::crc32_fold(most, crc)), rest)
    }

    fn add_by_table(&self, mut crc: u32, bytes: &[u8]) -> u32 {
        let t = &self.tables;
        let groups = bytes.chunks_exact(4);
        let rest = groups.remainder();
        for b in groups {
            let x = crc ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            crc = t[3][(x & 0xff) as usize]
                ^ t[2][(x >> 8 & 0xff) as usize]
                ^ t[1][(x >> 16 & 0xff) as usize]
                ^ t[0][(x >> 24) as usize];
        }
        for b in rest {
            crc = crc >> 8 ^ t[0][((crc ^ u32::from(*b)) & 0xff) as usize];
        }
        crc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_of_any_length() {
        let bytes: Vec<u8> = (0..700u32).map(|i| (i * i >> 3) as u8).collect();
        let tables = CrcTables::new();
        assert_eq!(!tables.add(u32::MAX, b"123456789"), 0xcbf4_3926);
        for length in 0..bytes.len() {
            let crc = 0x1234_5678u32.wrapping_mul(length as u32);
            let bytes = &bytes[..length];
            assert_eq!(tables.add(crc, bytes), tables.add_by_table(crc, bytes));
        }
    }
}
