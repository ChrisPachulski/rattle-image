use super::error::JpegError;

/// How many bits the tables are looked up with.
pub(super) const HUFF_LOOKAHEAD: i32 = 10;
const LOOKUP_SIZE: usize = 1 << HUFF_LOOKAHEAD;

pub(super) struct HuffmanTable {
    /// By code length: one more than the last code of that length, aligned to 16 bits, or -1.
    maxcode: [i32; 18],
    /// By code length: what to add to a code to find its symbol in `values`.
    offset: [i32; 18],
    /// By the next bits: the code's length from bit 10 on, and its symbol. The length is 11 if the code
    /// is longer than the bits.
    pub(super) lookup: [i32; LOOKUP_SIZE],
    /// By the next bits, for a short code with a small number after it: the number, a run of zeroes
    /// and the length of both. Zero if there is no such thing there.
    pub(super) ac_lookup: [i16; LOOKUP_SIZE],
    values: [u8; 256],
}

/// What the symbols of a table stand for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Symbols {
    /// The lengths of numbers, up to this one.
    Lengths(u8),
    /// Runs of zeroes and the lengths of the numbers after them.
    Runs,
}

impl HuffmanTable {
    /// The length and the symbol of a code that is longer than what `lookup` is looked up with, which the
    /// bits start with. `None` if there is no such code.
    pub(super) fn long_code(&self, bits: u64) -> Option<(i32, i32)> {
        let bits = (bits >> 48) as i32;
        let length =
            (HUFF_LOOKAHEAD + 1..17).find(|length| bits < self.maxcode[*length as usize])?;
        let at = (bits >> (16 - length)) + self.offset[length as usize];
        Some((length, i32::from(self.values[(at & 0xff) as usize])))
    }

    /// The symbol of this code, if there is one of this length, which is from 1 to 16.
    pub(super) fn symbol(&self, code: i32, length: usize) -> Option<u8> {
        if code << (16 - length) >= self.maxcode[length] {
            return None;
        }
        Some(self.values[((code + self.offset[length]) & 0xff) as usize])
    }

    /// Whether all symbols are at most this.
    pub(super) fn has_lengths_up_to(&self, limit: u8) -> bool {
        self.values.iter().all(|symbol| *symbol <= limit)
    }

    /// `counts` says how many codes have each length, and has at most 256 in all.
    pub(super) fn new(
        counts: &[u8; 17],
        symbols: &[u8],
        kind: Symbols,
    ) -> Result<Box<HuffmanTable>, JpegError> {
        let mut values = [0u8; 256];
        for (value, symbol) in values.iter_mut().zip(symbols) {
            *value = *symbol;
        }
        let mut table = Box::new(HuffmanTable {
            maxcode: [0; 18],
            offset: [0; 18],
            lookup: [(HUFF_LOOKAHEAD + 1) << HUFF_LOOKAHEAD; LOOKUP_SIZE],
            ac_lookup: [0; LOOKUP_SIZE],
            values,
        });

        let mut sizes: Vec<i32> = Vec::new();
        for (length, count) in counts.iter().enumerate().skip(1) {
            for _ in 0..*count {
                sizes.push(length as i32);
            }
        }

        // The codes themselves, each length continuing where the last one stopped.
        let mut codes: Vec<i32> = Vec::new();
        let mut code = 0i32;
        let mut length = sizes.first().copied().unwrap_or(0);
        while codes.len() < sizes.len() {
            while codes.len() < sizes.len() && sizes[codes.len()] == length {
                codes.push(code);
                code += 1;
            }
            table.maxcode[length as usize] = code << (16 - length);
            // No code may be all ones.
            if code >= 1 << length {
                return Err(JpegError::HuffmanDecode("Bad Huffman Table".to_owned()));
            }
            code <<= 1;
            length += 1;
        }

        let mut first = 0;
        for (length, count) in counts.iter().enumerate() {
            if *count == 0 {
                table.maxcode[length] = -1;
            } else {
                table.offset[length] = first as i32 - codes[first];
                first += usize::from(*count);
            }
        }
        // Ends every search.
        table.maxcode[17] = 0xf_ffff;

        for (at, (code, length)) in codes.iter().zip(sizes.iter()).enumerate() {
            if *length > HUFF_LOOKAHEAD {
                break;
            }
            let start = (*code << (HUFF_LOOKAHEAD - length)) as usize;
            let entry = length << HUFF_LOOKAHEAD | i32::from(values[at]);
            let end = start + (1usize << (HUFF_LOOKAHEAD - length));
            table.lookup[start..end].fill(entry);
            // zune-jpeg does not look for the last symbol of a full table here, since it uses its number
            // for no symbol.
            if kind == Symbols::Runs && at < 255 {
                fill_ac(&mut table.ac_lookup[start..end], *length, i32::from(values[at]));
            }
        }

        match kind {
            Symbols::Lengths(limit) if !table.has_lengths_up_to(limit) => {
                Err(JpegError::HuffmanDecode("Bad Huffman Table".to_owned()))
            }
            _ => Ok(table),
        }
    }
}

/// Makes the entries of `ac_lookup` for all bits that start with one code, which has this length. The
/// number comes next, so each one has a run of entries.
fn fill_ac(entries: &mut [i16], length: i32, symbol: i32) {
    let run = symbol >> 4;
    let size = symbol & 15;
    if size == 0 || length + size > HUFF_LOOKAHEAD {
        return;
    }
    let each = 1usize << (HUFF_LOOKAHEAD - length - size);
    let low_bits = (run << 4) + length + size;
    for (bits, entries) in entries.chunks_exact_mut(each).enumerate() {
        let mut number = bits as i32;
        if number < 1 << (size - 1) {
            number += (-1 << size) + 1;
        }
        if number >= -128 && number <= 127 {
            entries.fill(((number << 8) + low_bits) as i16);
        }
    }
}
