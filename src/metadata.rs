//! What a file says of its image besides the pixels.

/// How an image has to be turned to be seen the right way.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum Orientation {
    NoTransforms,
    Rotate90,
    Rotate180,
    Rotate270,
    FlipHorizontal,
    FlipVertical,
    /// Rotated by 90 degrees and then flipped horizontally.
    Rotate90FlipH,
    /// Rotated by 270 degrees and then flipped horizontally.
    Rotate270FlipH,
}

impl Orientation {
    pub fn from_exif(value: u8) -> Option<Orientation> {
        match value {
            1 => Some(Orientation::NoTransforms),
            2 => Some(Orientation::FlipHorizontal),
            3 => Some(Orientation::Rotate180),
            4 => Some(Orientation::FlipVertical),
            5 => Some(Orientation::Rotate90FlipH),
            6 => Some(Orientation::Rotate90),
            7 => Some(Orientation::Rotate270FlipH),
            8 => Some(Orientation::Rotate270),
            _ => None,
        }
    }

    /// Finds the orientation in Exif data, which starts with a TIFF header.
    pub fn from_exif_chunk(chunk: &[u8]) -> Option<Orientation> {
        let big_endian = match chunk.get(..4)? {
            b"II\x2a\0" => false,
            b"MM\0\x2a" => true,
            _ => return None,
        };
        let u16_at = |at: usize| {
            let bytes = chunk.get(at..at + 2)?;
            let bytes = [bytes[0], bytes[1]];
            Some(if big_endian { u16::from_be_bytes(bytes) } else { u16::from_le_bytes(bytes) })
        };
        let u32_at = |at: usize| {
            let first = u32::from(u16_at(at)?);
            let second = u32::from(u16_at(at + 2)?);
            Some(if big_endian { first << 16 | second } else { second << 16 | first })
        };
        let start = u32_at(4)? as usize;
        let count = usize::from(u16_at(start)?);
        for entry in 0..count {
            let at = start + 2 + entry * 12;
            let tag = u16_at(at)?;
            let format = u16_at(at + 2)?;
            let number = u32_at(at + 4)?;
            let value = u16_at(at + 8)?;
            u16_at(at + 10)?;
            if tag == 0x112 && format == 3 && number == 1 {
                return Orientation::from_exif(value.min(255) as u8);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_orientation() {
        let little = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0";
        assert_eq!(Orientation::from_exif_chunk(little), Some(Orientation::Rotate90));
        let big = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x03\0\0";
        assert_eq!(Orientation::from_exif_chunk(big), Some(Orientation::Rotate180));
        assert_eq!(Orientation::from_exif_chunk(&big[..20]), None);
        assert_eq!(Orientation::from_exif_chunk(b""), None);
    }
}
