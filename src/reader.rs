//! From a file to a decoder.

use std::io::{self, BufRead, Seek, SeekFrom};

use crate::codecs::Decoder;
use crate::decoder::{ImageDecoder, Limits};
use crate::dynimage::DynamicImage;
use crate::error::{ImageError, ImageResult, UnsupportedError, UnsupportedErrorKind};
use crate::format::ImageFormat;

/// Reads an image whose format may have to be found out.
///
/// The decoders here work on files in memory, so the whole file is read, but not before
/// `into_decoder` or `decode`.
pub struct ImageReader<R> {
    inner: R,
    format: Option<ImageFormat>,
    limits: Limits,
}

impl<R: BufRead + Seek> ImageReader<R> {
    pub fn new(buffered_reader: R) -> ImageReader<R> {
        ImageReader { inner: buffered_reader, format: None, limits: Limits::default() }
    }

    pub fn format(&self) -> Option<ImageFormat> {
        self.format
    }

    pub fn set_format(&mut self, format: ImageFormat) {
        self.format = Some(format);
    }

    pub fn limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    /// Looks at the start of the file for its format. Keeps the one that was set if that does not
    /// tell.
    pub fn with_guessed_format(mut self) -> io::Result<ImageReader<R>> {
        let start = self.inner.seek(SeekFrom::Current(0))?;
        let mut head = [0u8; 16];
        let mut len = 0;
        while len < head.len() {
            let read = self.inner.read(&mut head[len..])?;
            if read == 0 {
                break;
            }
            len += read;
        }
        self.inner.seek(SeekFrom::Start(start))?;
        if let Some(format) = ImageFormat::guess(&head[..len]) {
            self.format = Some(format);
        }
        Ok(self)
    }

    fn open(mut self) -> ImageResult<(Decoder, Limits)> {
        let Some(format) = self.format else {
            return Err(ImageError::Unsupported(UnsupportedError::new(
                None,
                UnsupportedErrorKind::Format,
            )));
        };
        let mut data = Vec::new();
        if Decoder::is_known(format) {
            self.inner.read_to_end(&mut data)?;
        }
        Ok((Decoder::new(format, data, self.limits.clone())?, self.limits))
    }

    /// Reads the header.
    pub fn into_decoder(self) -> ImageResult<Decoder> {
        let (mut decoder, limits) = self.open()?;
        decoder.set_limits(limits)?;
        Ok(decoder)
    }

    pub fn decode(self) -> ImageResult<DynamicImage> {
        let (mut decoder, mut limits) = self.open()?;
        limits.reserve(decoder.total_bytes())?;
        decoder.set_limits(limits)?;
        DynamicImage::from_decoder(decoder)
    }
}

pub fn load_from_memory_with_format(buf: &[u8], format: ImageFormat) -> ImageResult<DynamicImage> {
    let mut reader = ImageReader::new(io::Cursor::new(buf));
    reader.set_format(format);
    reader.decode()
}
