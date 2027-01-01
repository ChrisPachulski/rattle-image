//! The entropy-coded data: Huffman codes and the numbers between them.

use super::error::JpegError;
use super::huffman::{HUFF_LOOKAHEAD, HuffmanTable};
use super::marker::Marker;
use super::reader::Reader;

/// Where the coefficients go, which come in zigzag order.
const UN_ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

pub(super) fn un_zig_zag(position: usize) -> usize {
    UN_ZIGZAG[position & 63]
}

/// Bits are taken from the top of `aligned_buffer`; `buffer` has the same bits at its bottom.
///
/// Bad data can make `bits_left` wrap around, as it does in zune-jpeg, which decodes the same garbage.
pub(super) struct BitStream {
    buffer: u64,
    aligned_buffer: u64,
    pub(super) bits_left: u8,
    /// The marker that ended the data, once that is reached.
    pub(super) marker: Option<Marker>,
    /// For progressive images: the value of the bit that this scan gives.
    successive_low_mask: i16,
    spec_start: u8,
    spec_end: u8,
    /// Blocks still to come that have no more coefficients in this scan.
    pub(super) eob_run: i32,
    pub(super) overread_by: usize,
    pub(super) seen_eoi: bool,
}

impl BitStream {
    pub(super) fn new(al: u8, spec_start: u8, spec_end: u8) -> BitStream {
        BitStream {
            buffer: 0,
            aligned_buffer: 0,
            bits_left: 0,
            marker: None,
            successive_low_mask: 1i16 << al,
            spec_start,
            spec_end,
            eob_run: 0,
            overread_by: 0,
            seen_eoi: false,
        }
    }

    pub(super) fn update_progressive_params(&mut self, al: u8, spec_start: u8, spec_end: u8) {
        self.successive_low_mask = 1i16 << al;
        self.spec_start = spec_start;
        self.spec_end = spec_end;
    }

    pub(super) fn reset(&mut self) {
        self.bits_left = 0;
        self.marker = None;
        self.buffer = 0;
        self.aligned_buffer = 0;
        self.eob_run = 0;
    }

    fn align(&mut self) {
        self.aligned_buffer = self.buffer << (64 - self.bits_left);
    }

    /// Makes sure that there are 32 bits, which is enough for a code of 16 and a number of 15.
    #[inline]
    pub(super) fn refill(&mut self, reader: &mut Reader<'_>) -> Result<(), JpegError> {
        if self.bits_left >= 32 { Ok(()) } else { self.add_bits(reader) }
    }

    fn add_bits(&mut self, reader: &mut Reader<'_>) -> Result<(), JpegError> {
        if self.marker.is_some() || self.seen_eoi {
            // Past the end of the data there are zeroes.
            self.buffer <<= 32;
            self.bits_left += 32;
            self.align();
            return Ok(());
        }
        if self.overread_by > 0 {
            if self.bits_left == 0 {
                return Err(JpegError::ExhaustedData);
            }
            // The file has ended, and only the bits that are here can still be used.
            return Ok(());
        }
        if let Some(bytes) = reader.read_u32_be() {
            if !has_ff(bytes) {
                self.bits_left += 32;
                self.buffer = self.buffer << 32 | u64::from(bytes);
                self.align();
                return Ok(());
            }
            reader.rewind(4);
        }
        for _ in 0..4 {
            if !self.refill_byte(reader)? {
                return Ok(());
            }
        }
        self.align();
        Ok(())
    }

    /// Adds one byte. False means that there was a marker instead.
    fn refill_byte(&mut self, reader: &mut Reader<'_>) -> Result<bool, JpegError> {
        let byte = reader.read_u8();
        self.overread_by += usize::from(reader.eof());
        self.buffer = self.buffer << 8 | u64::from(byte);
        self.bits_left += 8;
        if byte != 0xff {
            return Ok(true);
        }
        // 0xff in the data has a zero after it.
        let mut next = reader.read_u8();
        if next == 0 {
            return Ok(true);
        }
        while next == 0xff {
            next = reader.read_u8();
        }
        if next == 0 {
            return Ok(true);
        }

        self.buffer >>= 8;
        self.bits_left -= 8;
        if self.bits_left != 0 {
            self.align();
        }
        let marker = Marker::from_u8(next);
        self.marker = Some(marker);
        if let Marker::Unknown(_) = marker {
            return Err(JpegError::Format("Unknown marker in bit stream".to_owned()));
        }
        if marker == Marker::Eoi {
            self.buffer <<= 8;
            self.bits_left += 8;
            self.align();
        }
        Ok(false)
    }

    /// The next 9 bits, which are what the tables are looked up with.
    #[inline]
    fn peek(&self) -> usize {
        (self.aligned_buffer >> (64 - HUFF_LOOKAHEAD)) as usize
    }

    /// Finishes decoding the symbol that `table` was looked up for.
    #[inline]
    fn decode_symbol(&mut self, entry: i32, table: &HuffmanTable) -> Result<i32, JpegError> {
        let mut code_length = entry >> HUFF_LOOKAHEAD;
        let mut symbol = entry & ((1 << HUFF_LOOKAHEAD) - 1);
        if code_length > HUFF_LOOKAHEAD {
            // The code is longer than what was looked up. The codes of each length are below its
            // `maxcode`, which is aligned to 16 bits.
            symbol = (self.aligned_buffer >> 48) as i32;
            while code_length < 17 {
                if symbol < table.maxcode[code_length as usize] {
                    break;
                }
                code_length += 1;
            }
            if code_length == 17 {
                return Err(JpegError::Format(format!(
                    "Bad Huffman Code 0x{:X}, corrupt JPEG",
                    symbol
                )));
            }
            symbol >>= 16 - code_length;
            symbol = i32::from(
                table.values[((symbol + table.offset[code_length as usize]) & 0xff) as usize],
            );
        }
        if code_length > i32::from(self.bits_left) {
            return Err(JpegError::Format(format!(
                "Code length {}  more than bits left {}",
                code_length, self.bits_left
            )));
        }
        self.drop_bits(code_length as u32);
        Ok(symbol)
    }

    #[inline]
    fn drop_bits(&mut self, n: u32) {
        self.bits_left = self.bits_left.saturating_sub(n as u8);
        self.aligned_buffer <<= n;
    }

    #[inline]
    fn get_bits(&mut self, n: i32) -> i32 {
        let mask = (1u64 << n) - 1;
        self.aligned_buffer = self.aligned_buffer.rotate_left(n as u32);
        self.bits_left = self.bits_left.wrapping_sub(n as u8);
        (self.aligned_buffer & mask) as i32
    }

    fn get_bit(&mut self) -> bool {
        let bit = self.aligned_buffer >> 63;
        self.drop_bits(1);
        bit == 1
    }

    /// A DC coefficient, or rather its difference from the last one.
    #[inline]
    fn decode_dc(
        &mut self,
        reader: &mut Reader<'_>,
        dc_table: &HuffmanTable,
        dc_prediction: &mut i32,
    ) -> Result<(), JpegError> {
        self.refill(reader)?;
        let mut symbol = self.decode_symbol(dc_table.lookup[self.peek()], dc_table)?;
        if symbol != 0 {
            let bits = self.get_bits(symbol);
            symbol = huff_extend(bits, symbol);
        }
        *dc_prediction = dc_prediction.wrapping_add(symbol);
        Ok(())
    }

    /// Reads and dequantizes a block of a baseline image, and says how far into the block, in zigzag
    /// order, there are coefficients that are not zero.
    pub(super) fn decode_mcu_block(
        &mut self,
        reader: &mut Reader<'_>,
        dc_table: &HuffmanTable,
        ac_table: &HuffmanTable,
        qt_table: &[i32; 64],
        block: &mut [i32; 64],
        dc_prediction: &mut i32,
    ) -> Result<usize, JpegError> {
        if self.bits_left < 1 && self.marker.is_some() {
            return Err(JpegError::FormatStatic("No more bytes left in stream before marker"));
        }
        self.decode_dc(reader, dc_table, dc_prediction)?;
        block[0] = dc_prediction.wrapping_mul(qt_table[0]);

        // This is where the time goes, so the bits are in variables of their own here.
        let (mut aligned, mut left) = (self.aligned_buffer, self.bits_left);
        let mut pos = 1;
        while pos < 64 {
            if left < 32 {
                (self.aligned_buffer, self.bits_left) = (aligned, left);
                self.refill(reader)?;
                (aligned, left) = (self.aligned_buffer, self.bits_left);
            }
            let index = (aligned >> (64 - HUFF_LOOKAHEAD)) as usize;
            let fast_ac = ac_table.ac_lookup[index];
            if fast_ac != 0 {
                pos += ((fast_ac >> 4) & 15) as usize;
                let at = un_zig_zag(pos.min(63));
                block[at] = i32::from(fast_ac >> 8).wrapping_mul(qt_table[at]);
                left = left.saturating_sub((fast_ac & 15) as u8);
                aligned <<= fast_ac & 15;
                pos += 1;
                continue;
            }
            (self.aligned_buffer, self.bits_left) = (aligned, left);
            let symbol = self.decode_symbol(ac_table.lookup[index], ac_table)?;
            let run = (symbol >> 4) as usize;
            let size = symbol & 15;
            if size != 0 {
                pos += run;
                let bits = self.get_bits(size);
                let at = un_zig_zag(pos);
                block[at] = huff_extend(bits, size).wrapping_mul(qt_table[at]);
                pos += 1;
            } else if run != 15 {
                return Ok(pos);
            } else {
                pos += 16;
            }
            (aligned, left) = (self.aligned_buffer, self.bits_left);
        }
        (self.aligned_buffer, self.bits_left) = (aligned, left);
        Ok(64)
    }

    pub(super) fn decode_prog_dc_first(
        &mut self,
        reader: &mut Reader<'_>,
        dc_table: &HuffmanTable,
        coefficient: &mut i16,
        dc_prediction: &mut i32,
    ) -> Result<(), JpegError> {
        self.decode_dc(reader, dc_table, dc_prediction)?;
        *coefficient = (*dc_prediction as i16).wrapping_mul(self.successive_low_mask);
        Ok(())
    }

    pub(super) fn decode_prog_dc_refine(
        &mut self,
        reader: &mut Reader<'_>,
        coefficient: &mut i16,
    ) -> Result<(), JpegError> {
        if self.bits_left < 1 {
            self.refill(reader)?;
            if self.bits_left < 1 {
                return Err(JpegError::FormatStatic(
                    "Marker found where not expected in refine bit",
                ));
            }
        }
        if self.get_bit() {
            *coefficient = coefficient.wrapping_add(self.successive_low_mask);
        }
        Ok(())
    }

    /// Reads the first bits of the AC coefficients of a block. The caller handles runs of empty ones.
    pub(super) fn decode_mcu_ac_first(
        &mut self,
        reader: &mut Reader<'_>,
        ac_table: &HuffmanTable,
        block: &mut [i16],
    ) -> Result<(), JpegError> {
        let bit = self.successive_low_mask;
        let mut k = self.spec_start as usize;
        loop {
            self.refill(reader)?;
            let index = self.peek();
            let fast_ac = ac_table.ac_lookup[index];
            if fast_ac != 0 {
                k += ((fast_ac >> 4) & 15) as usize;
                block[un_zig_zag(k.min(63))] = (fast_ac >> 8).wrapping_mul(bit);
                self.drop_bits((fast_ac & 15) as u32);
                k += 1;
            } else {
                let symbol = self.decode_symbol(ac_table.lookup[index], ac_table)?;
                let run = symbol >> 4;
                let size = symbol & 15;
                if size != 0 {
                    k += run as usize;
                    let bits = self.get_bits(size);
                    block[un_zig_zag(k)] = (huff_extend(bits, size) as i16).wrapping_mul(bit);
                    k += 1;
                } else if run != 15 {
                    self.eob_run = (1 << run) + self.get_bits(run) - 1;
                    break;
                } else {
                    k += 16;
                }
            }
            if k > self.spec_end as usize {
                break;
            }
        }
        Ok(())
    }

    /// Reads one more bit of the AC coefficients of a block.
    pub(super) fn decode_mcu_ac_refine(
        &mut self,
        reader: &mut Reader<'_>,
        table: &HuffmanTable,
        block: &mut [i16],
    ) -> Result<(), JpegError> {
        let bit = self.successive_low_mask;
        let mut k = self.spec_start;

        while self.eob_run == 0 {
            self.refill(reader)?;
            let symbol = self.decode_symbol(table.lookup[self.peek()], table)?;
            let mut run = symbol >> 4;
            let mut new = 0;
            if symbol & 15 != 0 {
                new = if self.get_bit() { bit } else { -bit };
            } else if run != 15 {
                self.eob_run = (1 << run) + self.get_bits(run);
                break;
            }

            // Goes past `run` zeroes. Each coefficient that is not zero has a bit here, which is set
            // if its absolute value grows.
            while k <= self.spec_end {
                let coefficient = &mut block[un_zig_zag(k as usize)];
                if *coefficient != 0 {
                    if self.bits_left < 1 {
                        self.refill(reader)?;
                        if self.bits_left < 1 && self.marker.is_some() {
                            return Err(JpegError::FormatStatic(
                                "Marker found where not expected in refine bit",
                            ));
                        }
                    }
                    if self.get_bit() && *coefficient & bit == 0 {
                        *coefficient = if *coefficient > 0 {
                            coefficient.wrapping_add(bit)
                        } else {
                            coefficient.wrapping_sub(bit)
                        };
                    }
                } else {
                    run -= 1;
                    if run < 0 {
                        break;
                    }
                }
                if k == self.spec_end {
                    break;
                }
                k += 1;
            }
            if new != 0 {
                block[un_zig_zag(k as usize)] = new;
            }
            k += 1;
            if k > self.spec_end {
                break;
            }
        }

        if self.eob_run > 0 {
            if block[1..].iter().any(|coefficient| *coefficient != 0) {
                self.refill(reader)?;
                while k <= self.spec_end {
                    let coefficient = &mut block[un_zig_zag(k as usize)];
                    if *coefficient != 0 && self.get_bit() && *coefficient & bit == 0 {
                        *coefficient = if *coefficient >= 0 {
                            coefficient.wrapping_add(bit)
                        } else {
                            coefficient.wrapping_sub(bit)
                        };
                    }
                    if self.bits_left < 1 {
                        self.refill(reader)?;
                    }
                    k += 1;
                }
            }
            self.eob_run -= 1;
        }
        Ok(())
    }
}

/// The number that `size` bits stand for: half of them are for negative numbers.
#[inline]
fn huff_extend(bits: i32, size: i32) -> i32 {
    if bits < 1 << (size - 1) { bits + (-1 << size) + 1 } else { bits }
}

fn has_ff(bytes: u32) -> bool {
    let inverted = !bytes;
    (inverted.wrapping_sub(0x0101_0101) & bytes & 0x8080_8080) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ff_bytes() {
        for bytes in [0xff00_0000u32, 0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0x12ff_ff34] {
            assert!(has_ff(bytes), "{:x}", bytes);
        }
        for bytes in [0u32, 0xfefe_fefe, 0x7f80_7f80, 0x0101_0101, 0x8080_8080] {
            assert!(!has_ff(bytes), "{:x}", bytes);
        }
    }

    #[test]
    fn extends_numbers() {
        assert_eq!([huff_extend(0, 1), huff_extend(1, 1)], [-1, 1]);
        assert_eq!([huff_extend(0, 3), huff_extend(3, 3), huff_extend(4, 3)], [-7, -4, 4]);
        assert_eq!(huff_extend(0, 15), -32767);
    }
}
