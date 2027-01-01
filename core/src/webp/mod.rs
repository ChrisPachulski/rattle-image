//! WebP: lossy, lossless, with an alpha channel, and the first picture of an animation.
//!
//! The chunks are read as image-webp does, and the lossless encoder is a port of its own. The pixels are decoded by
//! webp-rattle in `third_party`. Writing lossy WebP is libwebp's work, see `crate::libwebp`.

mod container;
mod encoder;
mod pixels;

use std::fmt;
use std::io::{Error, ErrorKind};

pub(crate) use container::WebpDecoder;
pub(crate) use encoder::encode;

#[derive(Debug)]
pub(crate) enum WebpError {
    EndOfFile,
    Format(String),
}

impl WebpError {
    /// What `Read::read_exact` says when there is too little to read.
    pub(crate) fn end_of_file() -> Error {
        Error::new(ErrorKind::UnexpectedEof, "failed to fill whole buffer")
    }
}

impl fmt::Display for WebpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WebpError::EndOfFile => write!(f, "IO Error: {}", WebpError::end_of_file()),
            WebpError::Format(message) => f.write_str(message.as_str()),
        }
    }
}

fn error<T>(message: &str) -> Result<T, WebpError> {
    Err(WebpError::Format(message.to_string()))
}

fn wrong_size<T>() -> Result<T, WebpError> {
    error("Inconsistent image sizes")
}

fn corrupt<T>() -> Result<T, WebpError> {
    error("Corrupt bitstream")
}

/// Adds a chunk, which has an even length.
fn write_chunk(file: &mut Vec<u8>, name: &[u8; 4], content: &[u8]) {
    file.extend_from_slice(name);
    file.extend_from_slice(&(content.len() as u32).to_le_bytes());
    file.extend_from_slice(content);
    if content.len() % 2 == 1 {
        file.push(0);
    }
}

/// The bytes the way `{:x?}` writes them.
fn hex(bytes: &[u8]) -> String {
    let digits: Vec<String> = bytes.iter().map(|byte| format!("{:x}", byte)).collect();
    format!("[{}]", digits.join(", "))
}

/// Reads numbers from a part of a file.
struct Input<'a> {
    data: &'a [u8],
    position: u64,
}

impl<'a> Input<'a> {
    fn new(data: &'a [u8]) -> Input<'a> {
        Input { data, position: 0 }
    }

    /// All bytes from here on.
    fn rest(&self) -> &'a [u8] {
        let start = self.position.min(self.data.len() as u64);
        &self.data[start as usize..]
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], WebpError> {
        let rest = self.rest();
        if rest.len() < len {
            return Err(WebpError::EndOfFile);
        }
        self.position += len as u64;
        Ok(&rest[..len])
    }

    /// A number of up to 4 bytes, the low one first.
    fn number(&mut self, len: usize) -> Result<u32, WebpError> {
        let bytes = self.take(len)?;
        Ok(bytes.iter().rev().fold(0u32, |number, byte| number << 8 | u32::from(*byte)))
    }

    fn name(&mut self) -> Result<[u8; 4], WebpError> {
        let b = self.take(4)?;
        Ok([b[0], b[1], b[2], b[3]])
    }
}
