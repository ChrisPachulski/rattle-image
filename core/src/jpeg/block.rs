//! The blocks of baseline images.

use super::bits::{BitStream, has_ff, huff_extend, un_zig_zag};
use super::error::JpegError;
use super::huffman::{HUFF_LOOKAHEAD, HuffmanTable};
use super::reader::Reader;

/// How far the quick way came with a block.
enum Progress {
    /// To its end. The coefficients that are not zero are all before this position.
    Done(usize),
    /// To this position. The stream has all that there is before a marker, if `true`.
    Until(usize, bool),
    /// Nowhere.
    None,
}

/// What came of adding bytes to the bits.
enum Added {
    Yes,
    /// There is an 0xff among them.
    HasFf,
    TooFew,
}

/// Adds four bytes, or six if there are fewer than 16 bits.
#[inline]
fn add_bytes(reader: &mut Reader<'_>, bits: &mut u64, left: &mut u32) -> Added {
    if *left < 16 {
        if let Some(bytes) = reader.peek_u48() {
            if has_ff(bytes) {
                return Added::HasFf;
            }
            *bits |= bytes << (16 - *left);
            *left += 48;
            reader.skip(6);
            return Added::Yes;
        }
    }
    let Some(bytes) = reader.peek_u32() else {
        return Added::TooFew;
    };
    if has_ff(u64::from(bytes)) {
        return Added::HasFf;
    }
    *bits |= u64::from(bytes) << (32 - *left);
    *left += 32;
    reader.skip(4);
    Added::Yes
}

/// The length and the symbol of the code that the bits start with.
#[inline]
fn code(table: &HuffmanTable, bits: u64) -> Option<(i32, i32)> {
    let entry = table.lookup[(bits >> (64 - HUFF_LOOKAHEAD)) as usize];
    let length = entry >> HUFF_LOOKAHEAD;
    if length > HUFF_LOOKAHEAD {
        return table.long_code(bits);
    }
    Some((length, entry & ((1 << HUFF_LOOKAHEAD) - 1)))
}

impl BitStream {
    /// Reads and dequantizes a block, over what is in `block`, and says how far into it, in zigzag order,
    /// there are coefficients.
    #[inline]
    pub(super) fn decode_block(
        &mut self,
        reader: &mut Reader<'_>,
        dc_table: &HuffmanTable,
        ac_table: &HuffmanTable,
        steps: &[i32; 64],
        block: &mut [i32; 64],
        dc_pred: &mut i32,
    ) -> Result<usize, JpegError> {
        if self.skip_mcu {
            return Ok(0);
        }
        match self.decode_quickly(reader, dc_table, ac_table, steps, block, dc_pred)? {
            Progress::Done(len) => Ok(len),
            Progress::Until(position, is_filled) => {
                self.decode_rest(reader, ac_table, steps, block, position, is_filled)
            }
            Progress::None => {
                self.decode_dc(reader, dc_table, dc_pred)?;
                block[0] = dc_pred.wrapping_mul(steps[0]);
                self.decode_rest(reader, ac_table, steps, block, 1, false)
            }
        }
    }

    fn keep(&mut self, bits: u64, left: u32) {
        self.bits = bits;
        self.bits_left = left as u8;
    }

    /// This is where the time goes, so the bits are in variables of their own here, and nothing is
    /// checked that can only be after a marker or at the end of the file.
    fn decode_quickly(
        &mut self,
        reader: &mut Reader<'_>,
        dc_table: &HuffmanTable,
        ac_table: &HuffmanTable,
        steps: &[i32; 64],
        block: &mut [i32; 64],
        dc_pred: &mut i32,
    ) -> Result<Progress, JpegError> {
        if self.has_ended() || self.overread_by > 0 || self.marker_bits.is_some() {
            return Ok(Progress::None);
        }
        let (mut bits, mut left) = (self.bits, u32::from(self.bits_left));
        if left < 32 {
            let Added::Yes = add_bytes(reader, &mut bits, &mut left) else {
                return Ok(Progress::None);
            };
        }
        let Some((length, size)) = code(dc_table, bits) else {
            self.keep(bits, left);
            return Ok(Progress::None);
        };
        bits <<= length;
        left -= length as u32;
        if size != 0 {
            let difference = huff_extend((bits >> (64 - size)) as i32, size);
            bits <<= size;
            left -= size as u32;
            *dc_pred = dc_pred.wrapping_add(difference);
        }
        block[0] = dc_pred.wrapping_mul(steps[0]);

        let mut position = 1;
        let mut len = 1;
        while position < 64 {
            let fast_ac = ac_table.ac_lookup[(bits >> (64 - HUFF_LOOKAHEAD)) as usize];
            let is_fast = left >= 16 && fast_ac != 0;
            if left < 16 || (!is_fast && left < 32) {
                match add_bytes(reader, &mut bits, &mut left) {
                    Added::Yes => {}
                    Added::HasFf => {
                        self.keep(bits, left);
                        let has_all = self.add_4_bytes(reader)?;
                        if !has_all || self.overread_by > 0 {
                            return Ok(Progress::Until(position, true));
                        }
                        (bits, left) = (self.bits, u32::from(self.bits_left));
                    }
                    Added::TooFew => {
                        self.keep(bits, left);
                        return Ok(Progress::Until(position, false));
                    }
                }
                continue;
            }
            if is_fast {
                let length = (fast_ac & 15) as u32;
                position += ((fast_ac >> 4) & 15) as usize;
                let at = un_zig_zag(position.min(63));
                block[at] = i32::from(fast_ac >> 8).wrapping_mul(steps[at]);
                bits <<= length;
                left -= length;
                position += 1;
                len = position;
                continue;
            }
            let Some((length, symbol)) = code(ac_table, bits) else {
                self.keep(bits, left);
                return Ok(Progress::Until(position, false));
            };
            bits <<= length;
            left -= length as u32;
            let run = (symbol >> 4) as usize;
            let size = symbol & 15;
            if size != 0 {
                let number = huff_extend((bits >> (64 - size)) as i32, size);
                bits <<= size;
                left -= size as u32;
                position += run;
                let at = un_zig_zag(position.min(63));
                block[at] = number.wrapping_mul(steps[at]);
                position += 1;
                len = position;
            } else if run != 15 {
                break;
            } else {
                position += 16;
            }
        }
        self.keep(bits, left);
        Ok(Progress::Done(len))
    }

    fn decode_dc(
        &mut self,
        reader: &mut Reader<'_>,
        table: &HuffmanTable,
        dc_pred: &mut i32,
    ) -> Result<(), JpegError> {
        self.refill(reader)?;
        let size = self.decode_symbol(table.lookup[self.peek()], table)?;
        if size != 0 {
            let bits = self.get_bits(size);
            *dc_pred = dc_pred.wrapping_add(huff_extend(bits, size));
        }
        Ok(())
    }

    /// The same as the quick way, but for any data.
    fn decode_rest(
        &mut self,
        reader: &mut Reader<'_>,
        table: &HuffmanTable,
        steps: &[i32; 64],
        block: &mut [i32; 64],
        mut position: usize,
        mut is_filled: bool,
    ) -> Result<usize, JpegError> {
        let mut len = position;
        while position < 64 {
            if !is_filled {
                self.refill(reader)?;
            }
            is_filled = false;
            let index = self.peek();
            let fast_ac = table.ac_lookup[index];
            if fast_ac != 0 {
                position += ((fast_ac >> 4) & 15) as usize;
                let at = un_zig_zag(position.min(63));
                block[at] = i32::from(fast_ac >> 8).wrapping_mul(steps[at]);
                let length = i32::from(fast_ac & 15);
                self.pad_for(length);
                self.drop_bits(length);
                position += 1;
                len = position;
                continue;
            }
            let symbol = self.decode_symbol(table.lookup[index], table)?;
            let run = (symbol >> 4) as usize;
            let size = symbol & 15;
            if size != 0 {
                position += run;
                let number = huff_extend(self.get_bits(size), size);
                let at = un_zig_zag(position.min(63));
                block[at] = number.wrapping_mul(steps[at]);
                position += 1;
                len = position;
            } else if run != 15 {
                break;
            } else {
                position += 16;
            }
        }
        Ok(len)
    }
}
