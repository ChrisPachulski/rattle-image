//! Which format a file has.

/// The formats that the start of a file is recognised by. Only some can be decoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
    Pnm,
    Tiff,
    Dds,
    Bmp,
    Ico,
    Hdr,
    OpenExr,
    Farbfeld,
    Avif,
    Qoi,
}

impl ImageFormat {
    /// Looks at the first 16 bytes of a file, or fewer if it is shorter.
    pub(crate) fn guess(start: &[u8]) -> Option<ImageFormat> {
        const MAGIC: [(&[u8], ImageFormat); 20] = [
            (b"\x89PNG\r\n\x1a\n", ImageFormat::Png),
            (b"\xff\xd8\xff", ImageFormat::Jpeg),
            (b"GIF89a", ImageFormat::Gif),
            (b"GIF87a", ImageFormat::Gif),
            (b"MM\0*", ImageFormat::Tiff),
            (b"II*\0", ImageFormat::Tiff),
            (b"DDS ", ImageFormat::Dds),
            (b"BM", ImageFormat::Bmp),
            (b"\0\0\x01\0", ImageFormat::Ico),
            (b"#?RADIANCE", ImageFormat::Hdr),
            (b"\x76\x2f\x31\x01", ImageFormat::OpenExr),
            (b"qoif", ImageFormat::Qoi),
            (b"P1", ImageFormat::Pnm),
            (b"P2", ImageFormat::Pnm),
            (b"P3", ImageFormat::Pnm),
            (b"P4", ImageFormat::Pnm),
            (b"P5", ImageFormat::Pnm),
            (b"P6", ImageFormat::Pnm),
            (b"P7", ImageFormat::Pnm),
            (b"farbfeld", ImageFormat::Farbfeld),
        ];
        for (magic, format) in &MAGIC {
            if start.starts_with(magic) {
                return Some(*format);
            }
        }
        if start.len() >= 12 {
            if start.starts_with(b"RIFF") && &start[8..12] == b"WEBP" {
                return Some(ImageFormat::WebP);
            }
            if start[2..].starts_with(b"\0\0ftypavif") {
                return Some(ImageFormat::Avif);
            }
        }
        None
    }
}
