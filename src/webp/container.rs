//! The chunks of a WebP file.

use super::alpha::{Alpha, blend_with_nothing};
use super::{Input, WebpError, error, hex, lossless, vp8, wrong_size};

struct Chunk {
    name: [u8; 4],
    len: u64,
    /// With the byte that makes the length even.
    padded_len: u64,
}

impl Input<'_> {
    fn chunk(&mut self) -> Result<Chunk, WebpError> {
        let name = self.name()?;
        let len = self.number(4)?;
        let padded_len = u64::from(len.saturating_add(len & 1));
        Ok(Chunk { name, len: u64::from(len), padded_len })
    }
}

/// The chunks that matter.
const KNOWN: [&[u8; 4]; 9] =
    [b"VP8 ", b"VP8L", b"VP8X", b"ANIM", b"ANMF", b"ALPH", b"ICCP", b"EXIF", b"XMP "];

/// Where the content of the first chunk of each name is.
struct Chunks {
    places: Vec<([u8; 4], u64, u64)>,
}

impl Chunks {
    fn add(&mut self, chunk: &Chunk, start: u64) {
        if KNOWN.contains(&&chunk.name) && !self.has(&chunk.name) {
            self.places.push((chunk.name, start, start + chunk.len));
        }
    }

    fn get(&self, name: &[u8; 4]) -> Option<(u64, u64)> {
        self.places.iter().find(|place| place.0 == *name).map(|place| (place.1, place.2))
    }

    fn has(&self, name: &[u8; 4]) -> bool {
        self.get(name).is_some()
    }
}

pub(crate) struct WebpDecoder {
    data: Vec<u8>,
    chunks: Chunks,
    width: u32,
    height: u32,
    has_alpha: bool,
    is_animated: bool,
}

fn chunk_error<T>(name: &[u8; 4]) -> Result<T, WebpError> {
    error(format!("Invalid Chunk header: {}", hex(name)).as_str())
}

fn missing<T>() -> Result<T, WebpError> {
    error("An expected chunk was missing")
}

/// Copies pixels of 4 bytes to ones of 3 or 4.
fn copy_pixels(from: &[u8], to: &mut [u8], len: usize) {
    for (from, to) in from.chunks_exact(4).zip(to.chunks_exact_mut(len)) {
        to.copy_from_slice(&from[..len]);
    }
}

impl WebpDecoder {
    /// Reads the headers.
    pub(crate) fn new(data: Vec<u8>) -> Result<WebpDecoder, WebpError> {
        let mut decoder = WebpDecoder {
            data,
            chunks: Chunks { places: Vec::new() },
            width: 0,
            height: 0,
            has_alpha: false,
            is_animated: false,
        };
        let mut input = Input::new(decoder.data.as_slice());
        let riff = input.chunk()?;
        if riff.name != *b"RIFF" {
            return chunk_error(b"RIFF");
        }
        let name = input.name()?;
        if name != *b"WEBP" {
            return error(format!("Invalid WebP signature: {}", hex(&name)).as_str());
        }
        let first = input.chunk()?;
        let start = input.position;
        match &first.name {
            b"VP8 " => {
                let (width, height) = vp8::read_key_frame_size(&mut input)?;
                if width == 0 || height == 0 {
                    return wrong_size();
                }
                (decoder.width, decoder.height) = (width, height);
                decoder.chunks.add(&first, start);
            }
            b"VP8L" => {
                let signature = input.number(1)?;
                if signature != 0x2f {
                    let message = format!("Invalid lossless signature: {:x}", signature);
                    return error(message.as_str());
                }
                let header = input.number(4)?;
                let version = header >> 29;
                if version != 0 {
                    let message = format!("Invalid lossless version number: {}", version);
                    return error(message.as_str());
                }
                decoder.width = (1 + header) & 0x3fff;
                decoder.height = (1 + (header >> 14)) & 0x3fff;
                decoder.has_alpha = header >> 28 & 1 != 0;
                decoder.chunks.add(&first, start);
            }
            b"VP8X" => {
                let flags = input.number(1)?;
                input.take(3)?;
                decoder.width = input.number(3)? + 1;
                decoder.height = input.number(3)? + 1;
                if decoder.width.checked_mul(decoder.height).is_none() {
                    return error("Image too large");
                }
                decoder.has_alpha = flags & 0b1_0000 != 0;
                decoder.is_animated = flags & 0b10 != 0;
                input.position = start + first.padded_len;
                let end = input.position + riff.len.saturating_sub(12);
                read_chunks(&mut input, end, &mut decoder.chunks)?;
                check_chunks(&mut input, flags, &decoder.chunks)?;
                read_first_frame(&mut input, &mut decoder.chunks)?;
            }
            _ => return chunk_error(&first.name),
        }
        Ok(decoder)
    }

    pub(crate) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(crate) fn has_alpha(&self) -> bool {
        self.has_alpha
    }

    /// The content of the first chunk of this name.
    pub(crate) fn chunk(&self, name: &[u8; 4]) -> Result<Option<Vec<u8>>, WebpError> {
        let Some((start, end)) = self.chunks.get(name) else {
            return Ok(None);
        };
        let mut input = Input { data: self.data.as_slice(), position: start };
        Ok(Some(input.take((end - start) as usize)?.to_vec()))
    }

    /// As much of a chunk as there is.
    fn part(&self, (start, end): (u64, u64)) -> &[u8] {
        let len = self.data.len() as u64;
        &self.data[start.min(len) as usize..end.min(len) as usize]
    }

    /// Decodes the picture, or the first one of an animation, into RGBA or RGB.
    pub(crate) fn read_image(&self) -> Result<Vec<u8>, WebpError> {
        let pixel_len = if self.has_alpha { 4usize } else { 3 };
        let count = self.width as usize * self.height as usize;
        if self.is_animated {
            return self.read_first_picture();
        }
        if let Some(place) = self.chunks.get(b"VP8L") {
            let data = self.part(place);
            let mut pixels = vec![0u8; count * 4];
            lossless::decode(data, self.width, self.height, true, pixels.as_mut_slice())?;
            if self.has_alpha {
                return Ok(pixels);
            }
            let row_len = self.width as usize * 3;
            let mut out = Vec::with_capacity(count * 3);
            for row in pixels.chunks_exact(self.width as usize * 4) {
                let start = out.len();
                out.resize(start + row_len, 0);
                copy_pixels(row, &mut out[start..], 3);
            }
            return Ok(out);
        }
        let Some(place) = self.chunks.get(b"VP8 ") else {
            return missing();
        };
        let size = (self.width, self.height);
        let mut picture = vp8::decode(self.part(place), Some(size), pixel_len, 0)?;
        if self.has_alpha {
            let Some(place) = self.chunks.get(b"ALPH") else {
                return missing();
            };
            let alpha = Alpha::decode(self.part(place), self.width, self.height)?;
            let size = (picture.width, picture.height);
            alpha.apply(picture.pixels.as_mut_slice(), size)?;
        }
        Ok(picture.pixels)
    }

    fn read_first_picture(&self) -> Result<Vec<u8>, WebpError> {
        let Some((start, _)) = self.chunks.get(b"ANMF") else {
            return missing();
        };
        let mut input = Input { data: self.data.as_slice(), position: start - 4 };
        let frame_len = u64::from(input.number(4)?);
        if frame_len < 32 {
            return chunk_error(b"ANMF");
        }
        let (left, top) = (input.number(3)? * 2, input.number(3)? * 2);
        let (width, height) = (input.number(3)? + 1, input.number(3)? + 1);
        if width > 16384 || height > 16384 {
            return error("Image too large");
        }
        if left + width > self.width || top + height > self.height {
            return error("Frame outside image");
        }
        // How long to show it.
        input.take(3)?;
        let is_blended = input.number(1)? & 0b10 == 0;

        let chunk = input.chunk()?;
        if chunk.padded_len + 24 > frame_len {
            return chunk_error(&chunk.name);
        }
        let place = (input.position, input.position + chunk.len);
        let mut pixels;
        let mut has_alpha = true;
        match &chunk.name {
            b"VP8 " => {
                pixels = vp8::decode(self.part(place), Some((width, height)), 4, 255)?.pixels;
                has_alpha = false;
            }
            b"VP8L" => {
                pixels = vec![255u8; width as usize * height as usize * 4];
                lossless::decode(self.part(place), width, height, true, pixels.as_mut_slice())?;
            }
            b"ALPH" => {
                if chunk.padded_len + 32 > frame_len {
                    return chunk_error(&chunk.name);
                }
                let alpha = Alpha::decode(self.part(place), width, height)?;
                input.position += chunk.padded_len;
                let next = input.chunk()?;
                if chunk.len + next.len + 32 > frame_len {
                    return chunk_error(&next.name);
                }
                let place = (input.position, input.position + next.len);
                let frame = vp8::decode(self.part(place), None, 4, 0)?;
                let size = (frame.width, frame.height);
                let Some(fitting) = frame.fit(width as usize * height as usize * 4) else {
                    return wrong_size();
                };
                pixels = fitting;
                alpha.apply(pixels.as_mut_slice(), size)?;
            }
            _ => return chunk_error(&chunk.name),
        }

        // What the frame does not cover stays transparent, and black if there is no transparency.
        let pixel_len = if self.has_alpha { 4usize } else { 3 };
        let mut out = vec![0u8; self.width as usize * self.height as usize * pixel_len];
        let row_len = self.width as usize * pixel_len;
        for (y, row) in pixels.chunks_exact_mut(width as usize * 4).enumerate() {
            if has_alpha && is_blended {
                for pixel in row.chunks_exact_mut(4) {
                    let color = [pixel[0], pixel[1], pixel[2], pixel[3]];
                    pixel.copy_from_slice(&blend_with_nothing(color));
                }
            }
            let start = (top as usize + y) * row_len + left as usize * pixel_len;
            copy_pixels(row, &mut out[start..][..width as usize * pixel_len], pixel_len);
        }
        Ok(out)
    }
}

/// Finds the chunks after the first one.
fn read_chunks(input: &mut Input, end: u64, chunks: &mut Chunks) -> Result<(), WebpError> {
    let mut is_lossy = false;
    while input.position < end {
        let Ok(chunk) = input.chunk() else {
            break;
        };
        let start = input.position;
        chunks.add(&chunk, start);
        if chunk.name == *b"ANMF" {
            if chunk.len < 24 {
                return error("Invalid chunk size");
            }
            // Of these only those before the first lossy one have to be all there, up to the start of
            // the chunk inside.
            input.position += 12;
            input.number(4)?;
            if !is_lossy {
                let inner = input.chunk()?;
                is_lossy = inner.name == *b"VP8 " || inner.name == *b"ALPH";
            }
        }
        input.position = start + chunk.padded_len;
    }
    Ok(())
}

/// Checks that there are the chunks which the flags promise, but for a colour profile.
fn check_chunks(input: &mut Input, flags: u32, chunks: &Chunks) -> Result<(), WebpError> {
    let is_animated = flags & 0b10 != 0;
    if is_animated && !(chunks.has(b"ANIM") && chunks.has(b"ANMF"))
        || flags & 0b1000 != 0 && !chunks.has(b"EXIF")
        || flags & 0b100 != 0 && !chunks.has(b"XMP ")
        || !is_animated && chunks.has(b"VP8 ") == chunks.has(b"VP8L")
    {
        return missing();
    }
    if let (true, Some((start, end))) = (is_animated, chunks.get(b"ANIM")) {
        if end - start > 6 {
            return error("Invalid chunk size");
        }
        // The colour of the background, which nobody shows, and how often to repeat.
        input.position = start;
        input.take((end - start) as usize)?;
        if end - start < 6 {
            return Err(WebpError::EndOfFile);
        }
    }
    Ok(())
}

/// Adds the first chunk inside the first frame of an animation to the others.
///
/// Like image-webp, this looks for another one behind the header of that chunk, not behind its
/// content. That matters only for files that end there.
fn read_first_frame(input: &mut Input, chunks: &mut Chunks) -> Result<(), WebpError> {
    let Some((start, end)) = chunks.get(b"ANMF") else {
        return Ok(());
    };
    input.position = start + 16;
    let mut place = input.position;
    for _ in 0..2 {
        let chunk = input.chunk()?;
        chunks.add(&chunk, place + 8);
        place += 8 + chunk.padded_len;
        if place + 8 > end {
            break;
        }
    }
    Ok(())
}
