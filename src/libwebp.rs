//! Lossy WebP, which libwebp writes: every declaration of its functions and all the `unsafe` for them.
//! The only other `unsafe` of the crate is in `kernels`.
//!
//! What keeps it sound:
//! - `Encoder` checks that there are as many pixels as libwebp is going to read.
//! - The two structs that libwebp fills are as large as its own, which a test checks, and only this
//!   module can reach them.
//! - What libwebp allocates is copied, and given back in the same call.

#![allow(unsafe_code)]

use std::fmt;
use std::ops::Deref;
use std::slice;

/// The version of the structs. libwebp refuses one with another high byte.
const ABI_VERSION: i32 = 527;

/// `WebPConfig`.
#[repr(C)]
struct Config {
    lossless: i32,
    quality: f32,
    /// `method` to `autofilter`, which keep what `WebPConfigInit` sets, like the others below.
    encoding: [u32; 10],
    alpha_compression: i32,
    more: [u32; 16],
}

type Writer = unsafe extern "C" fn(*const u8, usize, *const Picture) -> i32;

/// `WebPPicture`. The numbers of 64 bits are pointers, or pairs of smaller numbers.
#[repr(C)]
struct Picture {
    use_argb: i32,
    colorspace: i32,
    width: i32,
    height: i32,
    planes: [u64; 10],
    writer: Option<Writer>,
    writer_data: *mut MemoryWriter,
    statistics: [u64; 3],
    error_code: i32,
    more: [u64; 14],
}

/// `WebPMemoryWriter`.
#[repr(C)]
struct MemoryWriter {
    bytes: *mut u8,
    len: usize,
    capacity: usize,
    padding: u32,
}

unsafe extern "C" {
    fn WebPConfigInitInternal(config: *mut Config, preset: i32, quality: f32, version: i32) -> i32;
    fn WebPValidateConfig(config: *const Config) -> i32;
    fn WebPPictureInitInternal(picture: *mut Picture, version: i32) -> i32;
    fn WebPPictureImportRGB(picture: *mut Picture, pixels: *const u8, stride: i32) -> i32;
    fn WebPPictureImportRGBA(picture: *mut Picture, pixels: *const u8, stride: i32) -> i32;
    fn WebPPictureFree(picture: *mut Picture);
    fn WebPMemoryWriterInit(writer: *mut MemoryWriter);
    fn WebPMemoryWrite(bytes: *const u8, len: usize, picture: *const Picture) -> i32;
    fn WebPEncode(config: *const Config, picture: *mut Picture) -> i32;
    fn WebPFree(bytes: *mut u8);
}

/// Why libwebp did not write a picture, under its own names.
#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WebPEncodingError {
    VP8_ENC_OK,
    VP8_ENC_ERROR_OUT_OF_MEMORY,
    VP8_ENC_ERROR_BITSTREAM_OUT_OF_MEMORY,
    VP8_ENC_ERROR_NULL_PARAMETER,
    VP8_ENC_ERROR_INVALID_CONFIGURATION,
    VP8_ENC_ERROR_BAD_DIMENSION,
    VP8_ENC_ERROR_PARTITION0_OVERFLOW,
    VP8_ENC_ERROR_PARTITION_OVERFLOW,
    VP8_ENC_ERROR_BAD_WRITE,
    VP8_ENC_ERROR_FILE_TOO_BIG,
    VP8_ENC_ERROR_USER_ABORT,
    VP8_ENC_ERROR_LAST,
}

impl WebPEncodingError {
    fn from_code(code: i32) -> WebPEncodingError {
        match code {
            0 => WebPEncodingError::VP8_ENC_OK,
            1 => WebPEncodingError::VP8_ENC_ERROR_OUT_OF_MEMORY,
            2 => WebPEncodingError::VP8_ENC_ERROR_BITSTREAM_OUT_OF_MEMORY,
            3 => WebPEncodingError::VP8_ENC_ERROR_NULL_PARAMETER,
            4 => WebPEncodingError::VP8_ENC_ERROR_INVALID_CONFIGURATION,
            5 => WebPEncodingError::VP8_ENC_ERROR_BAD_DIMENSION,
            6 => WebPEncodingError::VP8_ENC_ERROR_PARTITION0_OVERFLOW,
            7 => WebPEncodingError::VP8_ENC_ERROR_PARTITION_OVERFLOW,
            8 => WebPEncodingError::VP8_ENC_ERROR_BAD_WRITE,
            9 => WebPEncodingError::VP8_ENC_ERROR_FILE_TOO_BIG,
            10 => WebPEncodingError::VP8_ENC_ERROR_USER_ABORT,
            _ => WebPEncodingError::VP8_ENC_ERROR_LAST,
        }
    }
}

/// A WebP file.
pub struct WebPMemory {
    bytes: Vec<u8>,
}

impl fmt::Debug for WebPMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WebpMemory")
    }
}

impl Deref for WebPMemory {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.bytes.as_slice()
    }
}

/// Writes a picture as WebP, with the same bytes as the webp crate.
pub struct Encoder<'a> {
    image: &'a [u8],
    width: u32,
    height: u32,
    has_alpha: bool,
}

impl<'a> Encoder<'a> {
    pub fn from_rgb(image: &'a [u8], width: u32, height: u32) -> Encoder<'a> {
        Encoder::new(image, width, height, false)
    }

    pub fn from_rgba(image: &'a [u8], width: u32, height: u32) -> Encoder<'a> {
        Encoder::new(image, width, height, true)
    }

    fn new(image: &'a [u8], width: u32, height: u32, has_alpha: bool) -> Encoder<'a> {
        let pixel_len = if has_alpha { 4usize } else { 3 };
        let len = (width as usize).saturating_mul(height as usize).saturating_mul(pixel_len);
        assert!(image.len() >= len, "Image buffer too small");
        Encoder { image, width, height, has_alpha }
    }

    /// Encodes with a quality from 0 to 100, and otherwise libwebp's defaults.
    pub fn encode_simple(
        &self,
        lossless: bool,
        quality: f32,
    ) -> Result<WebPMemory, WebPEncodingError> {
        let mut config = Config {
            lossless: 0,
            quality: 0.0,
            encoding: [0; 10],
            alpha_compression: 0,
            more: [0; 16],
        };
        let mut writer =
            MemoryWriter { bytes: std::ptr::null_mut(), len: 0, capacity: 0, padding: 0 };
        let mut picture = Picture {
            use_argb: 0,
            colorspace: 0,
            width: 0,
            height: 0,
            planes: [0; 10],
            writer: None,
            writer_data: std::ptr::null_mut(),
            statistics: [0; 3],
            error_code: 0,
            more: [0; 14],
        };
        let (width, height) = (self.width as i32, self.height as i32);
        // SAFETY: `config`, `writer` and `picture` live to the end of the block and are what their
        // functions initialize. `new` checked the length of the pixels for this width and height, and
        // libwebp refuses those that are zero, or too large for an `i32` and negative here.
        let (is_done, code, bytes) = unsafe {
            WebPConfigInitInternal(&mut config, 0, 75.0, ABI_VERSION);
            config.lossless = i32::from(lossless);
            config.alpha_compression = i32::from(!lossless);
            config.quality = quality;
            if WebPValidateConfig(&config) == 0 {
                return Err(WebPEncodingError::VP8_ENC_ERROR_INVALID_CONFIGURATION);
            }
            WebPPictureInitInternal(&mut picture, ABI_VERSION);
            picture.use_argb = 1;
            picture.width = width;
            picture.height = height;
            // If this fails, there are no pixels and `WebPEncode` says why.
            if self.has_alpha {
                WebPPictureImportRGBA(&mut picture, self.image.as_ptr(), width.wrapping_mul(4));
            } else {
                WebPPictureImportRGB(&mut picture, self.image.as_ptr(), width.wrapping_mul(3));
            }
            WebPMemoryWriterInit(&mut writer);
            picture.writer = Some(WebPMemoryWrite);
            picture.writer_data = &mut writer;
            let is_done = WebPEncode(&config, &mut picture) != 0;
            let mut bytes: Vec<u8> = Vec::new();
            if is_done && !writer.bytes.is_null() {
                bytes.extend_from_slice(slice::from_raw_parts(writer.bytes, writer.len));
            }
            WebPFree(writer.bytes);
            WebPPictureFree(&mut picture);
            (is_done, picture.error_code, bytes)
        };
        if is_done { Ok(WebPMemory { bytes }) } else { Err(WebPEncodingError::from_code(code)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sizes that C has for them on a 64-bit machine.
    #[test]
    fn structs_have_the_right_size() {
        assert_eq!(size_of::<Config>(), 116);
        assert_eq!(size_of::<Picture>(), 256);
        assert_eq!(size_of::<MemoryWriter>(), 32);
    }

    #[test]
    fn encodes_and_says_why_not() {
        let pixels = [200u8; 40 * 30 * 4];
        let file = Encoder::from_rgba(&pixels, 40, 30).encode_simple(false, 80.0);
        let file = file.expect("encodes").to_vec();
        assert_eq!(&file[..4], b"RIFF");
        let image = crate::load_from_memory_with_format(&file, crate::ImageFormat::WebP);
        assert_eq!(image.expect("decodes").width(), 40);
        let no_pixels = Encoder::from_rgb(&pixels, 0, 30).encode_simple(false, 80.0);
        assert_eq!(no_pixels.err(), Some(WebPEncodingError::VP8_ENC_ERROR_BAD_DIMENSION));
        let odd_quality = Encoder::from_rgb(&pixels, 4, 3).encode_simple(false, 101.0);
        assert_eq!(odd_quality.err(), Some(WebPEncodingError::VP8_ENC_ERROR_INVALID_CONFIGURATION));
    }
}
