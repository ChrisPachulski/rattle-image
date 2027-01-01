//! The first picture of a GIF. A port of the gif crate.

use std::fmt;

use crate::lzw::{self, Status};

#[derive(Debug)]
pub(crate) enum GifError {
    /// The name of what is wrong.
    Format(&'static str),
    /// The file ends too early.
    UnexpectedEof,
    MemoryLimit,
}

impl fmt::Display for GifError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            GifError::Format(message) => message,
            GifError::UnexpectedEof => "Unexpected End of File",
            GifError::MemoryLimit => "Memory limit reached",
        })
    }
}

fn error<T>(message: &'static str) -> Result<T, GifError> {
    Err(GifError::Format(message))
}

/// How much is read at once. The end of a piece can end a block of compressed data early.
const PIECE: usize = 8192;
/// How large a colour profile can be.
const LARGEST_PROFILE: usize = 50_000_000;

const IMAGE: u8 = 0x2c;
const EXTENSION: u8 = 0x21;
const TRAILER: u8 = 0x3b;

const TEXT: u8 = 0x01;
const CONTROL: u8 = 0xf9;
const COMMENT: u8 = 0xfe;
const APPLICATION: u8 = 0xff;

/// Where a picture is on the screen, and what its colours are.
pub(crate) struct Frame {
    pub(crate) left: u32,
    pub(crate) top: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    is_interlaced: bool,
    palette: Vec<u8>,
    transparent: Option<u8>,
}

pub(crate) struct GifDecoder {
    data: Vec<u8>,
    position: usize,
    /// Of the screen that the pictures are on.
    pub(crate) width: u32,
    pub(crate) height: u32,
    palette: Vec<u8>,
    /// The first byte of the block that comes next, which is read already.
    block: u8,
    transparent: Option<u8>,
    pub(crate) icc_profile: Option<Vec<u8>>,
    lzw: Option<lzw::Decoder>,
    /// How much there is left of a block of compressed data.
    block_left: usize,
}

fn short(bytes: &[u8]) -> u32 {
    u32::from(bytes[0]) | u32::from(bytes[1]) << 8
}

/// The bytes of a table with 2 to 256 colours, or zero without the flag for one.
fn palette_len(flags: u8) -> usize {
    if flags & 0x80 != 0 { 6 << (flags & 7) } else { 0 }
}

impl GifDecoder {
    /// Reads up to the first picture.
    pub(crate) fn new(data: Vec<u8>) -> Result<GifDecoder, GifError> {
        let mut decoder = GifDecoder {
            data,
            position: 0,
            width: 0,
            height: 0,
            palette: Vec::new(),
            block: 0,
            transparent: None,
            icc_profile: None,
            lzw: None,
            block_left: 0,
        };
        let version = decoder.take(6)?;
        if version != b"GIF87a" && version != b"GIF89a" {
            return error("malformed GIF header");
        }
        let screen = decoder.take(7)?;
        let (width, height, flags) = (short(screen), short(&screen[2..]), screen[4]);
        decoder.width = width;
        decoder.height = height;
        decoder.palette = decoder.take(palette_len(flags))?.to_vec();
        decoder.block = decoder.byte()?;
        decoder.peek()?;
        while decoder.block == EXTENSION {
            decoder.read_extension(true)?;
            decoder.peek()?;
        }
        Ok(decoder)
    }

    fn take(&mut self, len: usize) -> Result<&[u8], GifError> {
        let rest = &self.data[self.position..];
        if rest.len() < len {
            return Err(GifError::UnexpectedEof);
        }
        self.position += len;
        Ok(&rest[..len])
    }

    fn byte(&mut self) -> Result<u8, GifError> {
        let byte = self.peek()?;
        self.position += 1;
        Ok(byte)
    }

    fn peek(&self) -> Result<u8, GifError> {
        self.data.get(self.position).copied().ok_or(GifError::UnexpectedEof)
    }

    /// Reads the blocks of an extension and the first byte of the next block. Those before the
    /// picture can have a colour profile.
    fn read_extension(&mut self, is_header: bool) -> Result<(), GifError> {
        let kind = self.byte()?;
        if ![TEXT, CONTROL, COMMENT, APPLICATION].contains(&kind) {
            return error("unknown extension block encountered");
        }
        let mut len = usize::from(self.byte()?);
        self.peek()?;
        let mut is_first = true;
        let mut is_profile = false;
        loop {
            let part = self.take(len)?.to_vec();
            // An empty block is the last one, any other is followed by the length of the next.
            let next = if len == 0 { 0 } else { self.byte()? };
            if kind == CONTROL && next == 0 {
                let [flags, _, _, transparent] = part.as_slice() else {
                    return error("control extension has wrong length");
                };
                self.transparent = if flags & 1 != 0 { Some(*transparent) } else { None };
            }
            if kind == APPLICATION && is_header {
                if is_first {
                    is_profile = part == b"ICCRGBG1012";
                    if is_profile {
                        self.icc_profile = Some(Vec::new());
                    }
                } else if let (true, Some(profile)) = (is_profile, self.icc_profile.as_mut()) {
                    if profile.len() + part.len() > LARGEST_PROFILE {
                        return Err(GifError::MemoryLimit);
                    }
                    profile.extend_from_slice(part.as_slice());
                }
            }
            if next == 0 {
                break;
            }
            self.peek()?;
            is_first = false;
            len = usize::from(next);
        }
        self.block = self.peek()?;
        // The byte that ends the file stays where it is, so nothing has to follow it.
        if self.block != TRAILER {
            self.position += 1;
        }
        Ok(())
    }

    /// Reads up to the pixels of the first picture. Returns `None` if there is none.
    pub(crate) fn read_frame(&mut self) -> Result<Option<Frame>, GifError> {
        loop {
            self.peek()?;
            match self.block {
                EXTENSION => self.read_extension(false)?,
                IMAGE => break,
                TRAILER => return Ok(None),
                _ => return error("unknown block type encountered"),
            }
        }
        let head = self.take(9)?;
        let flags = head[8];
        let mut frame = Frame {
            left: short(head),
            top: short(&head[2..]),
            width: short(&head[4..]),
            height: short(&head[6..]),
            is_interlaced: flags & 0x40 != 0,
            palette: Vec::new(),
            transparent: None,
        };
        frame.transparent = self.transparent;
        frame.palette = self.take(palette_len(flags))?.to_vec();
        let code_size = self.byte()?;
        self.peek()?;
        if !(1..=11).contains(&code_size) {
            return error("invalid minimal code size");
        }
        self.lzw = Some(lzw::Decoder::for_gif(u32::from(code_size)));
        self.block_left = usize::from(self.byte()?);
        if frame.palette.is_empty() {
            frame.palette = self.palette.clone();
        }
        if frame.palette.is_empty() {
            return error("no color table available for current frame");
        }
        Ok(Some(frame))
    }

    /// Decompresses some of the picture, or nothing at its end.
    fn read_pixels(&mut self, out: &mut [u8]) -> Result<usize, GifError> {
        let Some(lzw) = self.lzw.as_mut() else {
            return Ok(0);
        };
        loop {
            let Some(next) = self.data.get(self.position).copied() else {
                return Err(GifError::UnexpectedEof);
            };
            if self.block_left == 0 && next != 0 {
                self.position += 1;
                self.block_left = usize::from(next);
                continue;
            }
            // Without a block, there may still be pixels from what was read before.
            let piece = PIECE - self.position % PIECE;
            let len = self.block_left.min(piece).min(self.data.len() - self.position);
            let (mut read, mut written) = (len, 0);
            if !lzw.has_ended() || len == 0 {
                let block = &self.data[self.position..self.position + len];
                let status;
                (read, written, status) = lzw.decode(block, out);
                match status {
                    Status::Invalid => return error("invalid code in LZW stream"),
                    Status::NoProgress => read = len,
                    _ => {}
                }
                if len == 0 && written == 0 && status != Status::Ok {
                    return Ok(0);
                }
            }
            self.position += read;
            self.block_left -= read;
            if written > 0 {
                return Ok(written);
            }
        }
    }

    /// Fills `out` with pixels of RGBA. Those whose colour is not in the table stay as they are.
    fn read_row(&mut self, frame: &Frame, out: &mut [u8]) -> Result<(), GifError> {
        let mut places = vec![0u8; out.len() / 4];
        let mut done = 0usize;
        if places.is_empty() {
            return error("odd-sized buffer");
        }
        while done < places.len() {
            let count = self.read_pixels(&mut places[done..])?;
            if count == 0 {
                return error("image truncated");
            }
            done += count;
        }
        for (pixel, place) in out.chunks_exact_mut(4).zip(places.iter()) {
            if let Some(color) = frame.palette.get(usize::from(*place) * 3..) {
                if color.len() >= 3 {
                    pixel[..3].copy_from_slice(&color[..3]);
                    pixel[3] = if frame.transparent == Some(*place) { 0 } else { 255 };
                }
            }
        }
        Ok(())
    }

    /// Decodes the picture that `read_frame` found into as many pixels of RGBA as it has.
    pub(crate) fn read_image(&mut self, frame: &Frame, out: &mut [u8]) -> Result<(), GifError> {
        if !frame.is_interlaced {
            return self.read_row(frame, out);
        }
        let row_len = frame.width as usize * 4;
        let height = frame.height as usize;
        for (first, step) in [(0, 8), (4, 8), (2, 4), (1, 2)] {
            for row in (first..height).step_by(step) {
                self.read_row(frame, &mut out[row * row_len..][..row_len])?;
            }
        }
        Ok(())
    }
}
