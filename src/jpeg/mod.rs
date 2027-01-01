//! JPEG: baseline and progressive, with any subsampling. A port of zune-jpeg.
//!
//! It is as forgiving as the original is by default: of a damaged file it decodes what it can, and
//! the rest of the image is grey.

mod bits;
mod components;
mod encoder;
mod error;
mod fdct;
mod headers;
mod huffman;
mod idct;
mod marker;
mod output;
mod progressive;
mod reader;
mod scan;
mod setup;
mod tables;
mod upsample;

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
    height: usize,
    input_colorspace: ColorSpace,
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
    is_progressive: bool,
    is_mjpeg: bool,

    /// The current scan: how many components it has and which, and the part of their coefficients.
    num_scans: usize,
    z_order: [usize; 4],
    scan_subsampled: bool,
    spec_start: u8,
    spec_end: u8,
    succ_high: u8,
    succ_low: u8,

    restart_interval: usize,
    /// MCUs until the next restart.
    todo: usize,
    headers_decoded: bool,
    seen_sof: bool,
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
            input_colorspace: ColorSpace::YCbCr,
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
            is_progressive: false,
            is_mjpeg: false,
            num_scans: 0,
            z_order: [0; 4],
            scan_subsampled: false,
            spec_start: 0,
            spec_end: 0,
            succ_high: 0,
            succ_low: 0,
            restart_interval: 0,
            todo: 0x7fff_ffff,
            headers_decoded: false,
            seen_sof: false,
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

    /// Width and height, once the headers are decoded.
    pub(crate) fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub(crate) fn input_colorspace(&self) -> ColorSpace {
        self.input_colorspace
    }

    pub(crate) fn exif(&self) -> Option<&Vec<u8>> {
        self.exif_data.as_ref()
    }

    /// How many bytes the output has, once the headers are decoded.
    pub(crate) fn output_len(&self) -> usize {
        self.width * self.height * self.out_colorspace.num_components()
    }

    /// Decodes the image into `len` bytes, which can be more than the output has.
    pub(crate) fn decode(&mut self, len: usize) -> Result<Vec<u8>, JpegError> {
        self.decode_headers()?;
        let expected = self.output_len();
        if len < expected {
            return Err(JpegError::TooSmallOutput(expected, len));
        }
        let mut pixels = Vec::with_capacity(len);
        if self.is_progressive {
            self.decode_progressive(&mut pixels)?;
        } else {
            self.decode_baseline(&mut pixels)?;
        }
        // Not all damage is an error, so some can be missing.
        pixels.resize(len, 0);
        Ok(pixels)
    }
}
