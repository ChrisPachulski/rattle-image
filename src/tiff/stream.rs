//! Takes the pieces of an image out of the file, whatever they are compressed with.

use std::io::{self, Read};

use rattle_flate2::read::ZlibDecoder;

use super::fax::FaxReader;
use super::{int_size, tiff_error, unexpected_value, unsupported};
use crate::error::ImageResult;
use crate::jpeg::{JpegDecoder, JpegError};
use crate::lzw;
use crate::tiff::ifd::Tag;

/// How the numbers in the file are called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Compression {
    None,
    Huffman,
    Fax3,
    Fax4,
    LZW,
    JPEG,
    ModernJPEG,
    Deflate,
    OldDeflate,
    PackBits,
    ZSTD,
    WebP,
    Unknown(u16),
}

impl Compression {
    pub(super) fn new(number: u16) -> Compression {
        match number {
            1 => Compression::None,
            2 => Compression::Huffman,
            3 => Compression::Fax3,
            4 => Compression::Fax4,
            5 => Compression::LZW,
            6 => Compression::JPEG,
            7 => Compression::ModernJPEG,
            8 => Compression::Deflate,
            0x80b2 => Compression::OldDeflate,
            0x8005 => Compression::PackBits,
            0xc350 => Compression::ZSTD,
            0xc351 => Compression::WebP,
            _ => Compression::Unknown(number),
        }
    }
}

pub(super) enum Stream<'a> {
    Plain(Plain<'a>),
    Lzw(Box<Lzw<'a>>),
    PackBits(PackBits<'a>),
    Deflate(Box<ZlibDecoder<&'a [u8]>>),
    Jpeg(Vec<u8>, usize),
    Fax(Box<FaxReader<'a>>),
}

pub(super) struct Plain<'a> {
    data: &'a [u8],
}

impl Plain<'_> {
    fn read(&mut self, out: &mut [u8]) -> usize {
        let count = out.len().min(self.data.len());
        out[..count].copy_from_slice(&self.data[..count]);
        self.data = &self.data[count..];
        count
    }

    fn byte(&mut self) -> io::Result<u8> {
        let mut byte = [0u8];
        if self.read(&mut byte) == 0 { Err(super::end_of_data()) } else { Ok(byte[0]) }
    }
}

pub(super) struct Lzw<'a> {
    data: &'a [u8],
    /// The part of the data that was read at once, which is how weezl gets it.
    position: usize,
    end: usize,
    decoder: lzw::Decoder,
}

impl Lzw<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.position == self.end {
                self.end = self.data.len().min(self.end + 32 * 1024);
            }
            let input = &self.data[self.position..self.end];
            let (read, written, status) = self.decoder.decode(input, out);
            self.position += read;
            return match status {
                lzw::Status::Ok if written == 0 => continue,
                lzw::Status::Ok | lzw::Status::Done => Ok(written),
                lzw::Status::NoProgress => {
                    Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no lzw end code found"))
                }
                lzw::Status::Invalid => {
                    Err(io::Error::new(io::ErrorKind::InvalidData, "invalid code in LZW stream"))
                }
            };
        }
    }
}

pub(super) struct PackBits<'a> {
    input: Plain<'a>,
    /// Whether the file ends before the data should.
    is_cut: bool,
    /// The byte that is repeated, if the current run is not one of different bytes.
    repeated: Option<u8>,
    left: usize,
}

impl PackBits<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.left == 0 {
            if self.input.data.is_empty() {
                return if self.is_cut { Err(super::end_of_data()) } else { Ok(0) };
            }
            match self.input.byte()? {
                count @ 0..128 => {
                    self.repeated = None;
                    self.left = usize::from(count) + 1;
                }
                128 => {}
                count => {
                    self.repeated = Some(self.input.byte()?);
                    self.left = 257 - usize::from(count);
                }
            }
        }
        let len = out.len().min(self.left);
        let count = match self.repeated {
            Some(byte) => {
                out[..len].fill(byte);
                len
            }
            None => self.input.read(&mut out[..len]),
        };
        self.left -= count;
        Ok(count)
    }
}

fn damaged_jpeg<T>(e: JpegError) -> ImageResult<T> {
    tiff_error(format!("compressed data is corrupt: {}", e))
}

/// Decodes a piece that is a JPEG of its own, or one without its tables, which are shared.
fn jpeg(data: &[u8], len: u64, tables: Option<&[u8]>) -> ImageResult<Vec<u8>> {
    let joined = match tables {
        Some(_) if len < 2 => return unexpected_value(Tag::JPEGTables),
        Some(_) if data.len() < 2 => return Err(super::end_of_file()),
        // Without the marker at the end of the tables and the one at the start of the image.
        Some(tables) => [&tables[..tables.len() - 2], &data[2..]].concat(),
        None => data.to_vec(),
    };
    let mut decoder = JpegDecoder::new(joined.as_slice());
    decoder.set_max_dimensions(1 << 14, 1 << 14);
    if let Err(e) = decoder.decode_headers() {
        return damaged_jpeg(e);
    }
    decoder.set_output_unchanged();
    match decoder.decode(decoder.output_len()) {
        Ok(pixels) => Ok(pixels),
        Err(e) => damaged_jpeg(e),
    }
}

impl<'a> Stream<'a> {
    /// Opens the piece of `len` bytes at `offset`. `size` is its width and height in pixels.
    pub(super) fn new(
        file: &'a [u8],
        offset: u64,
        len: u64,
        compression: Compression,
        jpeg_tables: Option<&[u8]>,
        size: (u32, u32),
    ) -> ImageResult<Stream<'a>> {
        let start = offset.min(file.len() as u64) as usize;
        let rest = &file[start..];
        let data = &rest[..len.min(rest.len() as u64) as usize];
        Ok(match compression {
            // Too short a length does not matter to these two.
            Compression::None => Stream::Plain(Plain { data: rest }),
            Compression::Deflate | Compression::OldDeflate => {
                Stream::Deflate(Box::new(ZlibDecoder::new(rest)))
            }
            Compression::LZW => {
                let decoder = lzw::Decoder::for_tiff();
                Stream::Lzw(Box::new(Lzw { data, position: 0, end: 0, decoder }))
            }
            Compression::PackBits => {
                let is_cut = (data.len() as u64) < len;
                Stream::PackBits(PackBits {
                    input: Plain { data },
                    is_cut,
                    repeated: None,
                    left: 0,
                })
            }
            Compression::ModernJPEG => Stream::Jpeg(jpeg(data, len, jpeg_tables)?, 0),
            Compression::Fax4 => {
                let (Ok(width), Ok(height)) = (u16::try_from(size.0), u16::try_from(size.1)) else {
                    return Err(int_size());
                };
                Stream::Fax(Box::new(FaxReader::new(data, width, height)))
            }
            _ => {
                return unsupported(format!("compression method {:?} is unsupported", compression));
            }
        })
    }

    /// Reads up to as many bytes as there is space for, or 0 at the end.
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(input) => Ok(input.read(out)),
            Stream::Lzw(input) => input.read(out),
            Stream::PackBits(input) => input.read(out),
            Stream::Deflate(input) => input.read(out),
            Stream::Jpeg(pixels, position) => {
                let count = Plain { data: &pixels[*position..] }.read(out);
                *position += count;
                Ok(count)
            }
            Stream::Fax(input) => input.read(out),
        }
    }

    pub(super) fn read_exact(&mut self, out: &mut [u8]) -> io::Result<()> {
        let mut done = 0usize;
        while done < out.len() {
            match self.read(&mut out[done..])? {
                0 => return Err(super::end_of_data()),
                count => done += count,
            }
        }
        Ok(())
    }

    /// Skips some bytes, or what is left if that is less.
    pub(super) fn skip(&mut self, mut len: usize) -> io::Result<()> {
        let mut skipped = [0u8; 8192];
        while len > 0 {
            let most = len.min(skipped.len());
            match self.read(&mut skipped[..most])? {
                0 => break,
                count => len -= count,
            }
        }
        Ok(())
    }
}
