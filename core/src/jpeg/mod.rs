//! JPEG: baseline, progressive and lossless, with any subsampling. A port of zune-jpeg.
//!
//! It is as forgiving as the original is by default: of a damaged file it decodes what it can, and
//! the rest of the image is grey.

mod between;
mod bits;
mod block;
mod buffered;
mod color;
mod components;
mod dnl;
mod encoder;
mod error;
mod fdct;
mod finer;
mod frame;
mod headers;
mod huffman;
mod idct;
mod lossless;
mod marker;
mod metadata;
mod output;
mod progressive;
mod reader;
mod row;
mod scan;
mod setup;
mod smoothing;
mod tables;
mod upsample;
#[cfg(feature = "rattle")]
mod vectors;

pub(crate) use encoder::Encoder;
pub(crate) use error::JpegError;

use components::{Component, SampleRatio};
use huffman::HuffmanTable;
use reader::Reader;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorSpace {
    Rgb,
    YCbCr,
    Luma,
    Ycck,
    Cmyk,
    /// Not known what: just this number of components.
    MultiBand(usize),
}

impl ColorSpace {
    pub(crate) fn num_components(self) -> usize {
        match self {
            ColorSpace::Rgb | ColorSpace::YCbCr => 3,
            ColorSpace::Luma => 1,
            ColorSpace::Ycck | ColorSpace::Cmyk => 4,
            ColorSpace::MultiBand(n) => n,
        }
    }
}

#[derive(Debug)]
struct IccChunk {
    seq_no: u8,
    num_markers: u8,
    data: Vec<u8>,
}

pub(crate) struct JpegDecoder<'a> {
    stream: Reader<'a>,
    max_width: usize,
    max_height: usize,
    /// What the output is: RGB, grey, or the same as the input.
    out_colorspace: ColorSpace,

    width: usize,
    /// Zero as long as it is not known, see `expects_dnl`.
    height: usize,
    /// Bits of a sample.
    precision: u8,
    input_colorspace: ColorSpace,
    /// Adobe's number for the colour space.
    adobe_transform: Option<u8>,
    is_jfif: bool,
    qt_tables: [Option<[i32; 64]>; 4],
    dc_huffman_tables: [Option<Box<HuffmanTable>>; 4],
    ac_huffman_tables: [Option<Box<HuffmanTable>>; 4],
    components: Vec<Component>,
    sample_ratio: SampleRatio,
    h_max: usize,
    v_max: usize,
    /// How many MCUs there are across and down.
    mcu_x: usize,
    mcu_y: usize,
    /// Whether any component is subsampled.
    is_interleaved: bool,
    is_mjpeg: bool,

    /// The current scan: how many components it has and which, and the part of their coefficients.
    num_scans: usize,
    z_order: [usize; 4],
    spec_start: u8,
    spec_end: u8,
    succ_high: u8,
    succ_low: u8,

    restart_interval: usize,
    /// MCUs until the next restart.
    todo: usize,
    headers_decoded: bool,
    seen_sof: bool,
    /// The number in the marker of the frame header, which says how the image is encoded.
    sof: u8,
    /// Whether the frame header leaves the height to a later DNL segment.
    dnl_image: bool,
    /// Whether that segment has not come yet.
    expects_dnl: bool,
    /// How many lines are decoded at most. That is more than the height if it came later.
    max_lines: usize,
    /// The height in a DNL segment that was read before the last rows were decoded, and where it ends.
    pending_dnl: Option<(usize, usize)>,
    icc_data: Vec<IccChunk>,
    exif_data: Option<Vec<u8>>,
}

impl<'a> JpegDecoder<'a> {
    pub(crate) fn new(data: &'a [u8]) -> JpegDecoder<'a> {
        JpegDecoder {
            stream: Reader::new(data),
            max_width: usize::MAX,
            max_height: usize::MAX,
            out_colorspace: ColorSpace::Rgb,
            width: 0,
            height: 0,
            precision: 8,
            input_colorspace: ColorSpace::YCbCr,
            adobe_transform: None,
            is_jfif: false,
            qt_tables: [None, None, None, None],
            dc_huffman_tables: [None, None, None, None],
            ac_huffman_tables: [None, None, None, None],
            components: Vec::new(),
            sample_ratio: SampleRatio::None,
            h_max: 1,
            v_max: 1,
            mcu_x: 0,
            mcu_y: 0,
            is_interleaved: false,
            is_mjpeg: false,
            num_scans: 0,
            z_order: [0; 4],
            spec_start: 0,
            spec_end: 0,
            succ_high: 0,
            succ_low: 0,
            restart_interval: 0,
            todo: 0x7fff_ffff,
            headers_decoded: false,
            seen_sof: false,
            sof: 0,
            dnl_image: false,
            expects_dnl: false,
            max_lines: 0,
            pending_dnl: None,
            icc_data: Vec::new(),
            exif_data: None,
        }
    }

    pub(crate) fn set_max_dimensions(&mut self, width: usize, height: usize) {
        self.max_width = width;
        self.max_height = height;
    }

    /// Asks for grey samples instead of RGB.
    pub(crate) fn set_output_luma(&mut self) {
        self.out_colorspace = ColorSpace::Luma;
    }

    /// Asks for the samples as they are in the file. The headers have to be decoded.
    pub(crate) fn set_output_unchanged(&mut self) {
        self.out_colorspace = self.input_colorspace;
    }

    /// Width and height, once the headers are decoded. The height is zero if it comes later.
    pub(crate) fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub(crate) fn input_colorspace(&self) -> ColorSpace {
        self.input_colorspace
    }

    pub(crate) fn exif(&self) -> Option<&Vec<u8>> {
        self.exif_data.as_ref()
    }

    /// How many bytes the output has at most, once the headers are decoded.
    pub(crate) fn output_len(&self) -> usize {
        self.checked_output_len().unwrap_or(usize::MAX)
    }

    fn checked_output_len(&self) -> Option<usize> {
        let samples = self.width.checked_mul(self.possible_height())?;
        samples.checked_mul(self.out_colorspace.num_components())
    }

    /// The height, or the largest one as long as it is not known.
    fn possible_height(&self) -> usize {
        if self.expects_dnl { self.max_height } else { self.height }
    }

    fn is_progressive(&self) -> bool {
        self.sof == 2
    }

    fn is_lossless(&self) -> bool {
        matches!(self.sof, 3 | 11)
    }

    fn check_encoding(&self) -> Result<(), JpegError> {
        if self.is_lossless() {
            self.check_lossless()?;
        }
        if self.precision == 12 {
            return Err(JpegError::FormatStatic("12-bit JPEG pixel decoding is not supported"));
        }
        if self.is_progressive() && self.expects_dnl {
            return Err(JpegError::FormatStatic(
                "progressive JPEG with in-scan DNL is not supported",
            ));
        }
        Ok(())
    }

    /// Decodes the image into `len` bytes, which can be more than the output has. If the height was not
    /// known before, the output has as many bytes as the image needs.
    pub(crate) fn decode(&mut self, len: usize) -> Result<Vec<u8>, JpegError> {
        self.decode_headers()?;
        self.check_encoding()?;
        let Some(expected) = self.checked_output_len() else {
            return Err(JpegError::FormatStatic("Image dimensions overflow usize"));
        };
        if len < expected {
            return Err(JpegError::TooSmallOutput(expected, len));
        }
        self.max_lines = self.possible_height();
        let has_height = !self.expects_dnl;
        let mut pixels = Vec::with_capacity(if has_height { len } else { 0 });
        if self.is_lossless() {
            self.decode_lossless(&mut pixels)?;
        } else if self.is_progressive() {
            self.decode_progressive(&mut pixels)?;
        } else {
            self.decode_baseline(&mut pixels)?;
        }
        if self.expects_dnl {
            return Err(dnl::NO_HEIGHT);
        }
        // Not all damage is an error, so some can be missing.
        pixels.resize(if has_height { len } else { self.output_len() }, 0);
        Ok(pixels)
    }
}
