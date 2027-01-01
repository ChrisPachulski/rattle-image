//! The coefficients of progressive images, which come in several scans, finer each time.

use super::bits::{BitStream, huff_extend, un_zig_zag};
use super::error::JpegError;
use super::huffman::{HUFF_LOOKAHEAD, HuffmanTable};
use super::reader::Reader;

/// How many bits libjpeg keeps at least on 64-bit machines, which decides how much of a file that is cut
/// short still counts.
const DC_BITS: u8 = 57;

const NO_BIT: JpegError = JpegError::FormatStatic("Marker found where not expected in refine bit");

impl BitStream {
    fn refill_dc(&mut self, reader: &mut Reader<'_>) -> Result<(), JpegError> {
        if self.has_ended() {
            return self.refill(reader);
        }
        while self.bits_left < DC_BITS {
            if !self.add_byte(reader, true)? {
                break;
            }
        }
        if self.bits_left < 8 { self.refill(reader) } else { Ok(()) }
    }

    /// The difference to the last DC coefficient. It is an error if the file ends before the bits that
    /// would be read ahead.
    fn decode_dc_difference(
        &mut self,
        reader: &mut Reader<'_>,
        table: &HuffmanTable,
    ) -> Result<i32, JpegError> {
        if self.bits_left < 8 {
            self.refill_dc(reader)?;
        }
        let mut entry = table.lookup[self.peek()];
        if entry >> HUFF_LOOKAHEAD > 8 && i32::from(self.bits_left) < HUFF_LOOKAHEAD {
            self.refill_dc(reader)?;
            entry = table.lookup[self.peek()];
        }
        let mut length = entry >> HUFF_LOOKAHEAD;
        let mut size = entry & ((1 << HUFF_LOOKAHEAD) - 1);
        if length > HUFF_LOOKAHEAD {
            size = 0;
            while length < 17 {
                if i32::from(self.bits_left) < length {
                    self.refill_dc(reader)?;
                }
                let code = (self.bits >> (64 - length)) as i32;
                if let Some(symbol) = table.symbol(code, length as usize) {
                    size = i32::from(symbol);
                    break;
                }
                length += 1;
            }
        }
        if i32::from(self.bits_left) < length {
            self.refill_dc(reader)?;
        }
        self.drop_bits(length);
        if size == 0 {
            return Ok(0);
        }
        if i32::from(self.bits_left) < size {
            self.refill_dc(reader)?;
        }
        Ok(huff_extend(self.get_bits(size), size))
    }

    pub(super) fn decode_dc_first(
        &mut self,
        reader: &mut Reader<'_>,
        table: &HuffmanTable,
        coefficient: &mut i16,
        dc_pred: &mut i32,
    ) -> Result<(), JpegError> {
        *dc_pred = dc_pred.wrapping_add(self.decode_dc_difference(reader, table)?);
        *coefficient = (*dc_pred as i16).wrapping_mul(self.successive_low_mask);
        Ok(())
    }

    pub(super) fn decode_dc_refine(
        &mut self,
        reader: &mut Reader<'_>,
        coefficient: &mut i16,
    ) -> Result<(), JpegError> {
        if self.bits_left < 1 {
            self.refill(reader)?;
            if self.bits_left < 1 {
                return Err(NO_BIT);
            }
        }
        if self.get_bit() {
            *coefficient = coefficient.wrapping_add(self.successive_low_mask);
        }
        Ok(())
    }

    /// Reads the first bits of the AC coefficients of a block. The caller handles runs of empty ones.
    /// In `nonzero` there is a bit for each coefficient, in zigzag order.
    pub(super) fn decode_ac_first(
        &mut self,
        reader: &mut Reader<'_>,
        table: &HuffmanTable,
        block: &mut [i16; 64],
        nonzero: &mut u64,
    ) -> Result<(), JpegError> {
        let bit = self.successive_low_mask;
        let mut k = usize::from(self.spec_start);
        loop {
            self.refill(reader)?;
            let index = self.peek();
            let fast_ac = table.ac_lookup[index];
            if fast_ac != 0 {
                k += ((fast_ac >> 4) & 15) as usize;
                store(block, nonzero, k.min(63), (fast_ac >> 8).wrapping_mul(bit));
                self.drop_bits(i32::from(fast_ac & 15));
                k += 1;
            } else {
                let symbol = self.decode_symbol(table.lookup[index], table)?;
                let run = symbol >> 4;
                let size = symbol & 15;
                if size != 0 {
                    k += run as usize;
                    let number = huff_extend(self.get_bits(size), size) as i16;
                    store(block, nonzero, k.min(63), number.wrapping_mul(bit));
                    k += 1;
                } else if run != 15 {
                    self.eob_run = (1 << run) + self.get_bits(run) - 1;
                    break;
                } else {
                    k += 16;
                }
            }
            if k > usize::from(self.spec_end) {
                break;
            }
        }
        Ok(())
    }

    /// Reads one more bit of the AC coefficients of a block.
    pub(super) fn decode_ac_refine(
        &mut self,
        reader: &mut Reader<'_>,
        table: &HuffmanTable,
        block: &mut [i16; 64],
        nonzero: &mut u64,
    ) -> Result<(), JpegError> {
        let bit = self.successive_low_mask;
        let end = u32::from(self.spec_end);
        let mut k = u32::from(self.spec_start);

        while self.eob_run == 0 {
            self.refill(reader)?;
            let symbol = self.decode_symbol(table.lookup[self.peek()], table)?;
            let run = symbol >> 4;
            let mut new = 0;
            if symbol & 15 != 0 {
                new = if self.get_bit() { bit } else { -bit };
            } else if run != 15 {
                self.eob_run = (1 << run) + self.get_bits(run);
                break;
            }
            k = self.refine_run(reader, block, *nonzero, k, run as u32)?;
            if new != 0 {
                store(block, nonzero, k as usize, new);
            }
            k += 1;
            if k > end {
                break;
            }
        }

        if self.eob_run > 0 {
            let mut pending = *nonzero & band(k, end);
            if pending != 0 {
                self.refill(reader)?;
            }
            while pending != 0 {
                if self.bits_left < 1 {
                    self.refill(reader)?;
                }
                if self.get_bit() {
                    grow(block, pending.trailing_zeros(), bit);
                }
                pending &= pending - 1;
            }
            self.eob_run -= 1;
        }
        Ok(())
    }

    /// Goes from `k` past `run` zeroes, to the one after them or to the end. Each coefficient on the way
    /// that is not zero has a bit here, which is set if its absolute value grows.
    fn refine_run(
        &mut self,
        reader: &mut Reader<'_>,
        block: &mut [i16; 64],
        nonzero: u64,
        mut k: u32,
        mut run: u32,
    ) -> Result<u32, JpegError> {
        let end = u32::from(self.spec_end);
        if k > end {
            return Ok(k);
        }
        let mut pending = nonzero & band(k, end);
        while pending != 0 {
            let next = pending.trailing_zeros();
            if run < next - k {
                return Ok(k + run);
            }
            run -= next - k;
            pending &= pending - 1;
            if self.bits_left < 1 {
                self.refill(reader)?;
                if self.bits_left < 1 && self.marker.is_some() {
                    return Err(NO_BIT);
                }
            }
            if self.get_bit() {
                grow(block, next, self.successive_low_mask);
            }
            if next == end {
                return Ok(end);
            }
            k = next + 1;
        }
        Ok((k + run).min(end))
    }
}

#[inline]
fn store(block: &mut [i16; 64], nonzero: &mut u64, k: usize, value: i16) {
    block[un_zig_zag(k)] = value;
    let bit = 1u64 << (k & 63);
    *nonzero = if value != 0 { *nonzero | bit } else { *nonzero & !bit };
}

/// Adds a bit to the absolute value of a coefficient, if it is not there yet.
fn grow(block: &mut [i16; 64], k: u32, bit: i16) {
    let coefficient = &mut block[un_zig_zag(k as usize)];
    if *coefficient & bit == 0 {
        *coefficient = if *coefficient > 0 {
            coefficient.wrapping_add(bit)
        } else {
            coefficient.wrapping_sub(bit)
        };
    }
}

/// The bits from `start` to `end`.
fn band(start: u32, end: u32) -> u64 {
    if start > end { 0 } else { (u64::MAX << (start & 63)) & (u64::MAX >> (63 - (end & 63))) }
}
