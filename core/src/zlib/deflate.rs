//! The fastest compression of fdeflate: a fixed code for bytes, and runs of zeros.

use super::Adler32;
use super::tables::{FAST_HEADER, FAST_LENGTHS, LENGTH_BASE, LENGTH_EXTRA};

/// The most bytes in one block that is not compressed.
const LARGEST_STORED: usize = 65535;

/// The code of a symbol, and how many bits it has.
#[derive(Clone, Copy, Default)]
struct Symbol {
    code: u16,
    length: u8,
}

pub(crate) struct Compressor {
    codes: [Symbol; 286],
    checksum: Adler32,
    buffer: u64,
    count: u8,
    out: Vec<u8>,
}

impl Compressor {
    pub(crate) fn new() -> Compressor {
        let mut out = FAST_HEADER[..53].to_vec();
        out.reserve(4096);
        Compressor {
            codes: codes(&FAST_LENGTHS),
            checksum: Adler32::new(),
            buffer: u64::from(FAST_HEADER[53]),
            count: 5,
            out,
        }
    }

    /// Writes up to 48 bits.
    #[inline]
    fn write_bits(&mut self, bits: u64, count: u8) {
        self.buffer |= bits << self.count;
        self.count += count;
        if self.count >= 64 {
            self.out.extend_from_slice(&self.buffer.to_le_bytes());
            self.count -= 64;
            self.buffer = bits.checked_shr(u32::from(count - self.count)).unwrap_or(0);
        }
    }

    fn write_symbol(&mut self, symbol: usize) {
        let symbol = self.codes[symbol];
        self.write_bits(u64::from(symbol.code), symbol.length);
    }

    /// Writes the lowest `count` bytes as they are. The code of one has up to 12 bits, so those of four are
    /// written at once.
    fn write_bytes(&mut self, mut bytes: u64, mut count: usize) {
        while count >= 4 {
            let [a, b, c, d, ..] = bytes.to_le_bytes();
            let (a, b) = (self.codes[usize::from(a)], self.codes[usize::from(b)]);
            let (c, d) = (self.codes[usize::from(c)], self.codes[usize::from(d)]);
            let two = a.length + b.length;
            let low = u64::from(a.code) | u64::from(b.code) << a.length;
            let high = u64::from(c.code) | u64::from(d.code) << c.length;
            self.write_bits(low | high << two, two + c.length + d.length);
            bytes >>= 32;
            count -= 4;
        }
        for _ in 0..count {
            self.write_symbol(usize::from(bytes as u8));
            bytes >>= 8;
        }
    }

    /// Zeros: one as it is, and the others as copies of the byte before.
    fn write_run(&mut self, run: usize) {
        self.write_symbol(0);
        let mut left = run - 1;
        while left >= 258 {
            self.write_symbol(285);
            // The only distance code has one bit, which is 0.
            self.write_bits(0, 1);
            left -= 258;
        }
        if left > 4 {
            let mut length = 28;
            while usize::from(LENGTH_BASE[length]) > left {
                length -= 1;
            }
            self.write_symbol(257 + length);
            let extra = left - usize::from(LENGTH_BASE[length]);
            self.write_bits(extra as u64, LENGTH_EXTRA[length] + 1);
        } else {
            for _ in 0..left {
                self.write_symbol(0);
            }
        }
    }

    /// Runs of zeros are found the way that fdeflate finds them, which is 8 bytes at a time from the start
    /// of the data given here.
    pub(crate) fn add(&mut self, data: &[u8]) {
        self.checksum.add(data);
        let mut run = 0;
        let chunks = data.chunks_exact(8);
        let rest = chunks.remainder();
        for chunk in chunks {
            let chunk: [u8; 8] = chunk.try_into().expect("has 8");
            let number = u64::from_le_bytes(chunk);
            let leading = (number.trailing_zeros() / 8) as usize;
            if leading == 8 {
                run += 8;
                continue;
            }
            let mut start = 0;
            if run > 0 {
                self.write_run(run + leading);
                run = 0;
                start = leading;
            }
            let trailing = (number.leading_zeros() / 8) as usize;
            self.write_bytes(number >> (8 * start), 8 - trailing - start);
            run += trailing;
        }
        if run > 0 {
            self.write_run(run);
        }
        for byte in rest {
            self.write_symbol(usize::from(*byte));
        }
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.write_symbol(256);
        let bytes = usize::from(self.count.div_ceil(8));
        self.out.extend_from_slice(&self.buffer.to_le_bytes()[..bytes]);
        self.out.extend_from_slice(&self.checksum.sum().to_be_bytes());
        self.out
    }
}

/// The codes that belong to these lengths, with the first bit lowest.
fn codes(lengths: &[u8; 286]) -> [Symbol; 286] {
    let mut codes = [Symbol::default(); 286];
    let mut next = 0u32;
    for length in 1..=15u8 {
        for (code, other) in codes.iter_mut().zip(lengths) {
            if *other == length {
                *code = Symbol { code: (next as u16).reverse_bits() >> (16 - length), length };
                next += 1;
            }
        }
        next <<= 1;
    }
    codes
}

/// A stream that is not compressed.
pub(crate) fn store(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78u8, 0x01];
    let mut chunks = data.chunks(LARGEST_STORED).peekable();
    if chunks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        let length = chunk.len() as u16;
        out.push(u8::from(chunks.peek().is_none()));
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&(!length).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    let mut checksum = Adler32::new();
    checksum.add(data);
    out.extend_from_slice(&checksum.sum().to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::super::decompress;
    use super::*;

    #[test]
    fn what_is_written_can_be_read() {
        for len in [0usize, 1, 7, 8, 9, 300, 65535, 65536, 200_000] {
            let data: Vec<u8> =
                (0..len).map(|i| if i / 77 % 2 == 0 { 0 } else { (i * 31 >> 3) as u8 }).collect();
            let mut compressor = Compressor::new();
            compressor.add(data.as_slice());
            assert_eq!(decompress(&compressor.finish(), usize::MAX), Some(data.clone()));
            assert_eq!(decompress(&store(&data), usize::MAX), Some(data));
        }
    }
}
