//! The entropy-coded data: Huffman codes and the numbers between them.
//!
//! How far ahead it reads decides what becomes of damaged files, so that is as in zune-jpeg.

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

#[inline]
pub(super) fn un_zig_zag(position: usize) -> usize {
    UN_ZIGZAG[position & 63]
}

pub(super) struct BitStream {
    /// The next bits, from the top. Below them it is zero.
    pub(super) bits: u64,
    pub(super) bits_left: u8,
    /// The marker that ended the data, once that is reached.
    pub(super) marker: Option<Marker>,
    /// How many of the bits came before the marker, once there was one. The others are zeroes.
    pub(super) marker_bits: Option<u8>,
    /// Whether any of those zeroes was used.
    pub(super) is_padding_used: bool,
    /// Whether the blocks of this MCU are left as they are, because there is no data for them.
    pub(super) skip_mcu: bool,
    is_baseline: bool,
    /// For progressive images: the value of the bit that this scan gives.
    pub(super) successive_low_mask: i16,
    pub(super) spec_start: u8,
    pub(super) spec_end: u8,
    /// Blocks still to come that have no more coefficients in this scan.
    pub(super) eob_run: i32,
    /// How many bytes were missing at the end of the file, and how many of the bits stand for them.
    pub(super) overread_by: usize,
    zeros_past_end: usize,
    /// Whether the last byte of the file was 0xff, whose second byte is missing.
    is_cut_in_ff: bool,
    /// Whether more bits were taken than there were.
    is_exhausted: bool,
    pub(super) seen_eoi: bool,
}

impl BitStream {
    pub(super) fn baseline() -> BitStream {
        BitStream {
            bits: 0,
            bits_left: 0,
            marker: None,
            marker_bits: None,
            is_padding_used: false,
            skip_mcu: false,
            is_baseline: true,
            successive_low_mask: 1,
            spec_start: 0,
            spec_end: 0,
            eob_run: 0,
            overread_by: 0,
            zeros_past_end: 0,
            is_cut_in_ff: false,
            is_exhausted: false,
            seen_eoi: false,
        }
    }

    pub(super) fn progressive() -> BitStream {
        BitStream { is_baseline: false, ..BitStream::baseline() }
    }

    /// Prepares for the data after a marker.
    pub(super) fn reset(&mut self) {
        self.discard_bits();
        self.marker = None;
        self.marker_bits = None;
        self.is_padding_used = false;
        self.skip_mcu = false;
        self.eob_run = 0;
    }

    /// Drops what was read before a marker.
    pub(super) fn discard_bits(&mut self) {
        self.bits = 0;
        self.bits_left = 0;
        self.zeros_past_end = 0;
        self.marker_bits = Some(0);
    }

    pub(super) fn latch_marker(&mut self, marker: Marker) {
        self.marker = Some(marker);
        if self.marker_bits.is_none() {
            self.marker_bits = Some(self.bits_left);
        }
    }

    pub(super) fn begin_mcu(&mut self) {
        self.skip_mcu = self.is_padding_used;
    }

    /// Whether the data has ended for good, so that no later MCU has any.
    pub(super) fn is_rest_missing(&self) -> bool {
        self.is_padding_used && (self.seen_eoi || self.marker == Some(Marker::Eoi))
    }

    /// Whether bits were used that the file does not have.
    pub(super) fn is_past_end(&self) -> bool {
        self.overread_by > 0
            && (self.is_exhausted
                || self.zeros_past_end > usize::from(self.bits_left)
                || self.is_cut_in_ff)
    }

    pub(super) fn has_ended(&self) -> bool {
        self.marker.is_some() || self.seen_eoi
    }

    /// The bits are zero already, and only have to count.
    fn add_zeros(&mut self) {
        self.bits_left += 32;
        if self.overread_by > 0 {
            self.zeros_past_end += 32;
        }
    }

    /// Makes sure that there are 32 bits, which is enough for a code of 16 and a number of 15. Only at
    /// the end of the file there can be fewer.
    #[inline]
    pub(super) fn refill(&mut self, reader: &mut Reader<'_>) -> Result<(), JpegError> {
        if self.bits_left >= 32 { Ok(()) } else { self.add_bits(reader) }
    }

    fn add_bits(&mut self, reader: &mut Reader<'_>) -> Result<(), JpegError> {
        if self.has_ended() {
            self.add_zeros();
            return Ok(());
        }
        if self.overread_by > 0 {
            // The file has ended, and only the bits that are here can still be used.
            return if self.bits_left == 0 { Err(JpegError::ExhaustedData) } else { Ok(()) };
        }
        match reader.peek_u32() {
            Some(bytes) if !has_ff(u64::from(bytes)) => {
                self.bits |= u64::from(bytes) << (32 - self.bits_left);
                self.bits_left += 32;
                reader.skip(4);
                Ok(())
            }
            _ => self.add_4_bytes(reader).map(|_: bool| ()),
        }
    }

    /// Adds bytes one at a time. False means that there is a marker behind fewer of them.
    pub(super) fn add_4_bytes(&mut self, reader: &mut Reader<'_>) -> Result<bool, JpegError> {
        for _ in 0..4 {
            if !self.add_byte(reader, false)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Adds one byte. False means that there was a marker instead. Past the end of the file there are
    /// zeroes, unless `stops_at_end`.
    pub(super) fn add_byte(
        &mut self,
        reader: &mut Reader<'_>,
        stops_at_end: bool,
    ) -> Result<bool, JpegError> {
        let byte = match reader.next_u8() {
            Some(byte) => byte,
            None if stops_at_end => return Err(JpegError::ExhaustedData),
            None => {
                self.overread_by += 1;
                self.zeros_past_end += 8;
                0
            }
        };
        if byte == 0xff {
            // 0xff in the data has a zero after it.
            let mut next = 0xff;
            while next == 0xff {
                next = match reader.next_u8() {
                    Some(byte) => byte,
                    None if stops_at_end => return Err(JpegError::ExhaustedData),
                    None => {
                        self.overread_by += 1;
                        self.is_cut_in_ff = true;
                        0
                    }
                };
            }
            if next != 0 {
                self.stop_at(Marker::from_u8(next))?;
                return Ok(false);
            }
        }
        self.bits |= u64::from(byte) << (56 - self.bits_left);
        self.bits_left += 8;
        Ok(true)
    }

    fn stop_at(&mut self, marker: Marker) -> Result<(), JpegError> {
        self.marker = Some(marker);
        self.marker_bits = Some(self.bits_left);
        match marker {
            Marker::Rst(_) if self.is_baseline && self.bits_left < 32 => self.add_zeros(),
            // For a last code that is cut short.
            Marker::Eoi => self.bits_left += 8,
            Marker::Unknown(_) => {
                return Err(JpegError::FormatStatic("Unknown marker in bit stream"));
            }
            _ => {}
        }
        Ok(())
    }

    /// The next bits, as many as the tables are looked up with.
    #[inline]
    pub(super) fn peek(&self) -> usize {
        (self.bits >> (64 - HUFF_LOOKAHEAD)) as usize
    }

    /// Finishes decoding the symbol that `table` was looked up for.
    #[inline]
    pub(super) fn decode_symbol(
        &mut self,
        entry: i32,
        table: &HuffmanTable,
    ) -> Result<i32, JpegError> {
        let mut length = entry >> HUFF_LOOKAHEAD;
        let mut symbol = entry & ((1 << HUFF_LOOKAHEAD) - 1);
        if length > HUFF_LOOKAHEAD {
            match table.long_code(self.bits) {
                Some(found) => (length, symbol) = found,
                None if !self.is_baseline => {
                    return Err(JpegError::FormatStatic("Bad Huffman Code Corrupt JPEG"));
                }
                // No difference, or the end of the block, as in libjpeg.
                None => {
                    (length, symbol) = (17, 0);
                    self.pad_for(length);
                }
            }
        }
        if length > i32::from(self.bits_left) {
            return Err(JpegError::Format(format!(
                "Code length {}  more than bits left {}",
                length, self.bits_left
            )));
        }
        self.drop_bits(length);
        Ok(symbol)
    }

    /// Adds zeroes after a marker if there are fewer bits than these.
    #[inline]
    pub(super) fn pad_for(&mut self, n: i32) {
        if self.is_baseline && i32::from(self.bits_left) < n && self.has_ended() {
            self.add_zeros();
        }
    }

    fn count_marker_bits(&mut self, n: u8) {
        if let Some(left) = self.marker_bits {
            self.is_padding_used |= n > left;
            self.marker_bits = Some(left.saturating_sub(n));
        }
    }

    #[inline]
    pub(super) fn drop_bits(&mut self, n: i32) {
        self.count_marker_bits(n as u8);
        self.bits_left = self.bits_left.saturating_sub(n as u8);
        self.bits <<= n;
    }

    /// The next `n` bits as a number, of at most 16.
    #[inline]
    pub(super) fn get_bits(&mut self, n: i32) -> i32 {
        if n == 0 {
            return 0;
        }
        self.pad_for(n);
        let number = (self.bits >> (64 - n)) as i32;
        self.is_exhausted |= n > i32::from(self.bits_left);
        self.drop_bits(n);
        number
    }

    pub(super) fn get_bit(&mut self) -> bool {
        let bit = self.bits >> 63;
        self.drop_bits(1);
        bit == 1
    }
}

/// The number that `size` bits stand for: half of them are for negative numbers.
#[inline]
pub(super) fn huff_extend(bits: i32, size: i32) -> i32 {
    if bits < 1 << (size - 1) { bits + (-1 << size) + 1 } else { bits }
}

/// Whether any of the bytes is 0xff.
#[inline]
pub(super) fn has_ff(bytes: u64) -> bool {
    (bytes & (!bytes).wrapping_sub(0x0101_0101_0101_0101) & 0x8080_8080_8080_8080) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ff_bytes() {
        for bytes in [0xff00_0000u64, 0xff00_0000_0000, 0x0000_ff00, 0x0000_00ff, 0x12ff_ff34] {
            assert!(has_ff(bytes), "{:x}", bytes);
        }
        for bytes in [0u64, 0xfefe_fefe, 0x7f80_7f80_7f80, 0x0101_0101, 0x8080_8080] {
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
