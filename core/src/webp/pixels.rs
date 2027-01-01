//! The pixels of one picture, decoded by webp-rattle, which has a proof. See third_party/webp-rattle.

#[cfg(feature = "rattle")]
use ::webp::{Decoding, decode_webp};
#[cfg(not(feature = "rattle"))]
use rattle_image_webp::webp::{Decoding, decode_webp};

use super::{Input, WebpError, corrupt, error, hex, write_chunk, wrong_size};

/// Whether the first byte of an alpha channel names ways to smooth and compress it that exist.
fn check_alpha(data: &[u8]) -> Result<(), WebpError> {
    let info = Input::new(data).number(1)?;
    if info >> 4 & 3 > 1 {
        return error("Alpha chunk preprocessing flag invalid");
    }
    if info & 3 > 1 {
        return error("Invalid compression method");
    }
    Ok(())
}

/// The compressed pixels of a picture, without what else its file has.
pub(super) enum Compressed<'a> {
    Lossy { colors: &'a [u8], alpha: Option<&'a [u8]> },
    Lossless(&'a [u8]),
}

/// The width and height that a lossy picture says it has.
pub(super) fn lossy_size(data: &[u8]) -> Result<(u32, u32), WebpError> {
    let mut input = Input::new(data);
    if input.number(3)? & 1 != 0 {
        return error("Unsupported feature: Non-keyframe frames");
    }
    let magic = input.take(3)?;
    if magic != [0x9d, 0x01, 0x2a] {
        return error(format!("Invalid VP8 magic: {}", hex(magic)).as_str());
    }
    Ok((input.number(2)? & 0x3fff, input.number(2)? & 0x3fff))
}

/// The same of a lossless one, and whether its pixels have an alpha channel.
pub(super) fn lossless_size(data: &[u8]) -> Result<((u32, u32), bool), WebpError> {
    let mut input = Input::new(data);
    let signature = input.number(1)?;
    if signature != 0x2f {
        return error(format!("Invalid lossless signature: {:x}", signature).as_str());
    }
    let header = input.number(4)?;
    let version = header >> 29;
    if version != 0 {
        return error(format!("Invalid lossless version number: {}", version).as_str());
    }
    Ok((((header & 0x3fff) + 1, (header >> 14 & 0x3fff) + 1), header >> 28 & 1 != 0))
}

impl Compressed<'_> {
    fn size(&self) -> Result<(u32, u32), WebpError> {
        match self {
            Compressed::Lossy { colors, .. } => lossy_size(colors),
            Compressed::Lossless(data) => Ok(lossless_size(data)?.0),
        }
    }

    /// A file with this picture and nothing else.
    fn as_file(&self, (width, height): (u32, u32)) -> Vec<u8> {
        let mut chunks = b"WEBP".to_vec();
        match self {
            Compressed::Lossless(data) => write_chunk(&mut chunks, b"VP8L", data),
            Compressed::Lossy { colors, alpha } => {
                if let Some(alpha) = alpha {
                    let mut header = vec![0b1_0000u8, 0, 0, 0];
                    header.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
                    header.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
                    write_chunk(&mut chunks, b"VP8X", header.as_slice());
                    write_chunk(&mut chunks, b"ALPH", alpha);
                }
                write_chunk(&mut chunks, b"VP8 ", colors);
            }
        }
        let mut file = Vec::with_capacity(chunks.len() + 8);
        write_chunk(&mut file, b"RIFF", chunks.as_slice());
        file
    }

    /// Decodes it to RGBA. Nothing is decoded if it isn't of the size that it has to be.
    pub(super) fn decode(&self, size: (u32, u32)) -> Result<Vec<u8>, WebpError> {
        if size.0 == 0 || size.1 == 0 || self.size()? != size {
            return wrong_size();
        }
        if let Compressed::Lossy { alpha: Some(alpha), .. } = self {
            check_alpha(alpha)?;
        }
        let Ok(decoded) = decode_webp(self.as_file(size).as_slice(), Decoding::Lenient) else {
            return corrupt();
        };
        let image = decoded.image;
        if (image.width, image.height) != (size.0 as usize, size.1 as usize) {
            return wrong_size();
        }
        Ok(image.rgba)
    }
}

/// Mixes a pixel with a transparent one, in whole numbers like image-webp.
pub(super) fn blend_with_nothing(color: [u8; 4]) -> [u8; 4] {
    let alpha = u32::from(color[3]);
    if alpha == 255 {
        return color;
    }
    if alpha == 0 {
        return [0; 4];
    }
    let scale = (1 << 24) / alpha + 1;
    let mix = |channel: u8| (u32::from(channel) * alpha * scale >> 24) as u8;
    [mix(color[0]), mix(color[1]), mix(color[2]), color[3]]
}
