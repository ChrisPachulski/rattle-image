//! The scans of a baseline image.

use super::bits::BitStream;
use super::components::Component;
use super::error::JpegError;
use super::huffman::HuffmanTable;
use super::marker::Marker;
use super::reader::Reader;
use super::{ColorSpace, JpegDecoder};

/// For images that are so wrong that zune-jpeg panics on them.
pub(super) const BROKEN: JpegError =
    JpegError::FormatStatic("Invalid slice , would panic, invalid image");

/// What to do after a row of MCUs.
enum Next {
    Row,
    AnotherSos,
    InterScanMarker(Marker),
    Terminate,
}

impl JpegDecoder<'_> {
    fn check_tables(&self) -> Result<(), JpegError> {
        for component in &self.components {
            let pairs = [
                (&self.dc_huffman_tables, component.dc_huff_table, "DC"),
                (&self.ac_huffman_tables, component.ac_huff_table, "AC"),
            ];
            for (tables, index, kind) in &pairs {
                match tables.get(*index) {
                    Some(Some(_)) => {}
                    Some(None) => {
                        return Err(JpegError::HuffmanDecode(format!(
                            "No {} table for component {}",
                            kind,
                            component.name()
                        )));
                    }
                    None => {
                        return Err(JpegError::HuffmanDecode(format!(
                            "No Huffman {} table for component {} ",
                            kind,
                            component.name()
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn decode_baseline(&mut self, pixels: &mut Vec<u8>) -> Result<(), JpegError> {
        self.setup_component_params()?;
        self.check_tables()?;

        let (mut mcu_width, mut mcu_height) = (self.width.div_ceil(8), self.height.div_ceil(8));
        if self.is_interleaved {
            self.set_upsampling();
            if self.input_colorspace == ColorSpace::Luma {
                self.reset_params();
            } else {
                mcu_width = self.mcu_x;
                mcu_height = self.mcu_y;
            }
        }
        let padded_width = self.padded_width();
        for component in &mut self.components {
            component.raw_coeff = vec![0; component.width_stride * component.vertical_sample * 8];
        }

        // If the first scan has all components, each row of MCUs becomes pixels at once. If not, the
        // samples of the whole image have to wait here.
        let all_in_first_scan = self.num_scans == self.components.len();
        let mut planes: [Vec<i16>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        if !all_in_first_scan {
            for (component, plane) in self.components.iter().zip(planes.iter_mut()) {
                let blocks = component.vertical_sample * component.horizontal_sample;
                *plane = vec![0; mcu_width * mcu_height * blocks * 64];
            }
        }

        let widest = self.components.iter().map(|c| c.width_stride).max().unwrap_or(0);
        let mut stream = BitStream::new(0, 0, 0);
        // What the pixels become that there is no data for.
        let mut missing = 0u8;
        'scan: loop {
            for row in 0..mcu_height {
                if stream.overread_by > 0 {
                    missing = 128;
                    break;
                }
                let next = if all_in_first_scan {
                    let next = self.decode_mcu_row(mcu_width, &mut stream)?;
                    self.post_process(pixels, row, mcu_height, padded_width, widest * 8)?;
                    next
                } else {
                    self.decode_plane_row(row, &mut stream, &mut planes)?
                };
                match next {
                    Next::Row => {}
                    Next::AnotherSos if all_in_first_scan => return Ok(()),
                    Next::AnotherSos => continue 'scan,
                    Next::InterScanMarker(marker) => {
                        if self.advance_to_next_sos(marker, &mut stream)? {
                            continue 'scan;
                        }
                        break;
                    }
                    Next::Terminate => {
                        pixels.resize(self.output_len(), 128);
                        return Ok(());
                    }
                }
            }
            break;
        }

        if !all_in_first_scan {
            self.finish_baseline(&planes, padded_width, pixels)?;
        }
        pixels.resize(self.output_len(), missing);
        Ok(())
    }

    /// Makes pixels of samples that waited for all scans.
    fn finish_baseline(
        &mut self,
        planes: &[Vec<i16>; 4],
        padded_width: usize,
        pixels: &mut Vec<u8>,
    ) -> Result<(), JpegError> {
        let mcu_height = self.mcu_y;
        self.set_needed();
        let scratch = self.components[0].width_stride;
        for row in 0..mcu_height {
            for (component, plane) in self.components.iter_mut().zip(planes.iter()) {
                if !component.needed {
                    continue;
                }
                let step = plane.len() / mcu_height;
                let Some(place) = component.raw_coeff.get_mut(..step) else {
                    return Err(BROKEN);
                };
                place.copy_from_slice(&plane[row * step..(row + 1) * step]);
            }
            self.post_process(pixels, row, mcu_height, padded_width, scratch)?;
        }
        Ok(())
    }

    /// The fourth component counts only if the colour space has one.
    pub(super) fn set_needed(&mut self) {
        let has_fourth = matches!(self.input_colorspace, ColorSpace::Ycck | ColorSpace::Cmyk);
        for component in &mut self.components {
            component.needed = component.index < 3 || has_fourth;
        }
    }

    /// Decodes a row of MCUs that have blocks of all components.
    fn decode_mcu_row(
        &mut self,
        mcu_width: usize,
        stream: &mut BitStream,
    ) -> Result<Next, JpegError> {
        let is_whole = self.decode_mcus(mcu_width, stream)?;
        for component in &mut self.components {
            component.blocks.finish(&mut component.raw_coeff, component.width_stride);
        }
        if is_whole { self.after_row(stream) } else { Ok(Next::Terminate) }
    }

    /// Reads the blocks of a row of MCUs. False means that the data is damaged, after those that were
    /// read.
    fn decode_mcus(&mut self, mcu_width: usize, stream: &mut BitStream) -> Result<bool, JpegError> {
        for column in 0..mcu_width {
            for k in 0..self.num_scans {
                let component = &mut self.components[self.z_order[k]];
                let (dc, ac) = tables(&self.dc_huffman_tables, &self.ac_huffman_tables, component)?;
                let samples = component.raw_coeff.len();
                for v in 0..component.vertical_sample {
                    for h in 0..component.horizontal_sample {
                        let x = (column * component.horizontal_sample + h) * 8;
                        let at = component.width_stride * v * 8 + x;
                        if !decode_block(stream, &mut self.stream, dc, ac, component, samples, at)?
                        {
                            return Ok(false);
                        }
                    }
                }
            }
            if self.finish_mcu(stream)? {
                break;
            }
        }
        Ok(true)
    }

    /// Decodes a row of blocks of one component, or of a few that are not all.
    fn decode_plane_row(
        &mut self,
        row: usize,
        stream: &mut BitStream,
        planes: &mut [Vec<i16>; 4],
    ) -> Result<Next, JpegError> {
        let order = self.z_order;
        let order = &order[..self.num_scans];
        let first = &self.components[order[0]];
        let mut width = (self.width * first.horizontal_sample).div_ceil(self.h_max * 8);
        if order.len() > 1 {
            for k in order {
                width = width.min(self.components[*k].width_stride / 8);
            }
        }
        let mut is_whole = true;
        'columns: for column in 0..width {
            for k in order {
                let component = &mut self.components[*k];
                let (dc, ac) = tables(&self.dc_huffman_tables, &self.ac_huffman_tables, component)?;
                let start = row * component.width_stride * 8 * component.vertical_sample;
                let samples = planes[*k].len();
                if start >= samples {
                    return Err(JpegError::FormatStatic("Would panic on slice iteration"));
                }
                let at = start + column * 8;
                if !decode_block(stream, &mut self.stream, dc, ac, component, samples, at)? {
                    is_whole = false;
                    break 'columns;
                }
            }
            if self.finish_mcu(stream)? {
                break;
            }
        }
        for (component, plane) in self.components.iter_mut().zip(planes.iter_mut()) {
            component.blocks.finish(plane, component.width_stride);
        }
        if is_whole { self.after_row(stream) } else { Ok(Next::Terminate) }
    }

    /// Counts an MCU. True means that the data has ended.
    fn finish_mcu(&mut self, stream: &mut BitStream) -> Result<bool, JpegError> {
        self.todo = self.todo.wrapping_sub(1);
        if self.todo == 0 {
            self.handle_restart_interval(stream)?;
            return Ok(false);
        }
        Ok(stream.marker.is_some() && stream.bits_left == 0)
    }

    /// Looks at the marker that the data stopped at, if any. Only restarts belong there, but others
    /// are in some files.
    fn after_row(&mut self, stream: &mut BitStream) -> Result<Next, JpegError> {
        let Some(marker) = stream.marker else {
            return Ok(Next::Row);
        };
        match marker {
            Marker::Eoi => {
                stream.marker = None;
                // Another image may follow, which is not part of this one.
                stream.seen_eoi = true;
                Ok(Next::Row)
            }
            Marker::Rst(_) => {
                if self.todo == 0 {
                    self.handle_restart(stream);
                }
                Ok(Next::Row)
            }
            Marker::Sos => {
                self.parse_marker(marker)?;
                stream.reset();
                Ok(Next::AnotherSos)
            }
            Marker::Dht | Marker::Dqt | Marker::Dri | Marker::Com | Marker::App(_) => {
                stream.marker = None;
                Ok(Next::InterScanMarker(marker))
            }
            _ => {
                self.parse_marker(marker)?;
                stream.reset();
                Ok(Next::Terminate)
            }
        }
    }

    /// Reads the segments up to the next scan. False means that there is none.
    fn advance_to_next_sos(
        &mut self,
        first: Marker,
        stream: &mut BitStream,
    ) -> Result<bool, JpegError> {
        self.parse_marker(first)?;
        stream.reset();
        for _ in 0..64 {
            let marker = get_marker(&mut self.stream, stream)?;
            match marker {
                Marker::Sos => {
                    self.parse_marker(marker)?;
                    stream.reset();
                    return Ok(true);
                }
                Marker::Eoi => {
                    stream.seen_eoi = true;
                    return Ok(false);
                }
                Marker::Dht | Marker::Dqt | Marker::Dri | Marker::Com | Marker::App(_) => {
                    self.parse_marker(marker)?;
                }
                _ => {
                    let length = self.stream.get_u16_be_err()?;
                    self.stream.skip(usize::from(length.saturating_sub(2)));
                }
            }
        }
        Err(JpegError::FormatStatic("Too many markers between scans (exceeded limit of 64)"))
    }

    /// Goes to the marker that should be here, now that enough MCUs have been read.
    pub(super) fn handle_restart_interval(
        &mut self,
        stream: &mut BitStream,
    ) -> Result<(), JpegError> {
        if self.todo != 0 {
            return Ok(());
        }
        stream.refill(&mut self.stream)?;
        if self.restart_interval != 0 && stream.marker.is_none() && !stream.seen_eoi {
            if let Ok(marker) = get_marker(&mut self.stream, stream) {
                stream.marker = Some(marker);
            }
        }
        self.handle_restart(stream);
        Ok(())
    }

    pub(super) fn handle_restart(&mut self, stream: &mut BitStream) {
        self.todo = self.restart_interval;
        if let Some(Marker::Rst(_)) = stream.marker {
            stream.reset();
            for component in &mut self.components {
                component.dc_pred = 0;
            }
        }
    }
}

fn tables<'t>(
    dc: &'t [Option<Box<HuffmanTable>>; 4],
    ac: &'t [Option<Box<HuffmanTable>>; 4],
    component: &Component,
) -> Result<(&'t HuffmanTable, &'t HuffmanTable), JpegError> {
    let Some(dc) = &dc[component.dc_huff_table % 4] else {
        return Err(JpegError::FormatStatic("DC table not found"));
    };
    let Some(ac) = &ac[component.ac_huff_table % 4] else {
        return Err(JpegError::FormatStatic("AC table not found"));
    };
    Ok((dc, ac))
}

/// Reads a block of the component, whose samples go to `at` of `samples` later. False means that the data
/// is damaged.
fn decode_block(
    stream: &mut BitStream,
    reader: &mut Reader<'_>,
    dc_table: &HuffmanTable,
    ac_table: &HuffmanTable,
    component: &mut Component,
    samples: usize,
    at: usize,
) -> Result<bool, JpegError> {
    let Ok(len) = stream.decode_mcu_block(
        reader,
        dc_table,
        ac_table,
        &component.quantization_table,
        component.blocks.next(),
        &mut component.dc_pred,
    ) else {
        return Ok(false);
    };
    if at + component.width_stride * 7 + 8 > samples {
        return Err(BROKEN);
    }
    component.blocks.add(len, at);
    Ok(true)
}

/// The marker that the data stopped at, or else the next one in the file.
pub(super) fn get_marker(
    reader: &mut Reader<'_>,
    stream: &mut BitStream,
) -> Result<Marker, JpegError> {
    if let Some(marker) = stream.marker.take() {
        return Ok(marker);
    }
    while !reader.eof() {
        if reader.read_u8_err()? == 0xff {
            let mut byte = reader.read_u8_err()?;
            while byte == 0xff {
                byte = reader.read_u8_err()?;
            }
            if byte != 0 {
                return Ok(Marker::from_u8(byte));
            }
        }
    }
    Err(JpegError::ExhaustedData)
}
