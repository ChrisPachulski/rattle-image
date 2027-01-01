use super::error::JpegError;
use super::idct::Blocks;

const MAX_SAMP_FACTOR: usize = 4;

pub(super) struct Component {
    /// Its number in the frame header.
    pub(super) index: usize,
    /// What the scans call it.
    pub(super) id: u8,
    pub(super) vertical_sample: usize,
    pub(super) horizontal_sample: usize,
    pub(super) dc_huff_table: usize,
    pub(super) ac_huff_table: usize,
    pub(super) quantization_table_number: usize,
    pub(super) quantization_table: [i32; 64],
    pub(super) dc_pred: i32,
    pub(super) width_stride: usize,
    pub(super) needed: bool,
    /// The samples of one row of MCUs.
    pub(super) raw_coeff: Vec<i16>,
    /// Blocks of it that are not samples yet.
    pub(super) blocks: Blocks,
    /// The same, upsampled.
    pub(super) upsample_dest: Vec<i16>,
    /// The last two lines of the previous row of MCUs, which wait for the line after them.
    pub(super) row_up: Vec<i16>,
    pub(super) row: Vec<i16>,
    /// The last of them upsampled.
    pub(super) first_row_upsample_dest: Vec<i16>,
    pub(super) sample_ratio: SampleRatio,
    /// How much larger than usual `upsample_dest` has to be.
    pub(super) upsample_factor: usize,
}

impl Component {
    pub(super) fn new(header: &[u8], index: usize) -> Result<Component, JpegError> {
        if index > 3 {
            return Err(JpegError::Format(format!(
                "Unknown component id found,{}, expected value between 1 and 4",
                index
            )));
        }
        let horizontal_sample = usize::from(header[1] >> 4);
        let vertical_sample = usize::from(header[1] & 0x0f);
        if horizontal_sample > MAX_SAMP_FACTOR {
            return Err(JpegError::Format(format!(
                "Bogus Horizontal Sampling Factor {}",
                horizontal_sample
            )));
        }
        if vertical_sample > MAX_SAMP_FACTOR {
            return Err(JpegError::Format(format!(
                "Bogus Vertical Sampling Factor {}",
                vertical_sample
            )));
        }
        let quantization_table_number = usize::from(header[2]);
        if quantization_table_number > 3 {
            return Err(JpegError::Format(format!(
                "Too large quantization number :{}, expected value between 0 and 4",
                quantization_table_number
            )));
        }
        if !horizontal_sample.is_power_of_two() {
            return Err(JpegError::Format(format!(
                "Horizontal sample is not a power of two({}) cannot decode",
                horizontal_sample
            )));
        }
        if vertical_sample == 0 {
            return Err(JpegError::Format("Vertical sample is zero".to_owned()));
        }
        Ok(Component {
            index,
            id: header[0],
            vertical_sample,
            horizontal_sample,
            dc_huff_table: 0,
            ac_huff_table: 0,
            quantization_table_number,
            quantization_table: [0; 64],
            dc_pred: 0,
            width_stride: horizontal_sample,
            needed: true,
            raw_coeff: Vec::new(),
            blocks: Blocks::default(),
            upsample_dest: Vec::new(),
            row_up: Vec::new(),
            row: Vec::new(),
            first_row_upsample_dest: Vec::new(),
            sample_ratio: SampleRatio::None,
            upsample_factor: 1,
        })
    }

    /// What messages call it.
    pub(super) fn name(&self) -> &'static str {
        ["Y", "Cb", "Cr", "Q"][self.index]
    }

    pub(super) fn setup_upsample_scanline(&mut self) {
        let line = self.width_stride * self.vertical_sample;
        self.row = vec![0; line];
        self.row_up = vec![0; line];
        self.first_row_upsample_dest = vec![128; line * self.sample_ratio.sample()];
        self.upsample_dest =
            vec![0; self.width_stride * self.sample_ratio.sample() * self.upsample_factor * 8];
    }
}

/// How much smaller than the image a component is.
#[derive(Copy, Debug, Clone, PartialEq, Eq)]
pub(super) enum SampleRatio {
    None,
    /// Half as high.
    V,
    /// Half as wide.
    H,
    HV,
    /// Any other factors, horizontal and vertical.
    Generic(usize, usize),
}

impl SampleRatio {
    pub(super) fn new(horizontal: usize, vertical: usize) -> SampleRatio {
        match (horizontal, vertical) {
            (1, 1) => SampleRatio::None,
            (1, 2) => SampleRatio::V,
            (2, 1) => SampleRatio::H,
            (2, 2) => SampleRatio::HV,
            (h, v) => SampleRatio::Generic(h, v),
        }
    }

    pub(super) fn sample(self) -> usize {
        match self {
            SampleRatio::HV => 4,
            SampleRatio::V | SampleRatio::H => 2,
            SampleRatio::Generic(h, v) => h * v,
            SampleRatio::None => 1,
        }
    }
}
