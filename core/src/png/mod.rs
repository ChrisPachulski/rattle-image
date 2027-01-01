//! PNG: all colour types and depths, interlaced or not, but no animation. A port of the png crate.
//!
//! Like there, damage in parts that are not needed is ignored: checksums of unimportant chunks, the
//! checksum at the end of the compressed data, and what comes after the image.

mod chunks;
mod encoder;
mod encode_filter;
#[cfg(feature = "rattle")]
mod filter;
#[cfg(not(feature = "rattle"))]
#[path = "twin/filter.rs"]
mod filter;
mod rows;

use std::fmt;
use std::io::{Error, ErrorKind};

use rattle_flate2::Crc;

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

/// The CRC-32 of a chunk's kind and body.
fn checksum(kind: &[u8; 4], body: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(body);
    crc.sum()
}
