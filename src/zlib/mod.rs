//! Zlib streams, both ways: a port of fdeflate, which the PNG decoder and encoder use.

mod deflate;
mod inflate;
mod tables;

pub(crate) use deflate::{Compressor, store};
pub(crate) use inflate::{Decompressor, InflateError, decompress};

/// How many bytes are added up before the sums are reduced, and in how many rows.
const BLOCK: usize = 4096;
const LANES: usize = 16;
const ROWS: usize = BLOCK / LANES;
// The sums of a lane start at 0 in each block, so this is the most that one can be. It is what lets
// `add` add without a test for overflow.
const _: () = assert!(255 * ROWS * (ROWS + 1) / 2 <= u32::MAX as usize);

/// The checksum at the end of a zlib stream.
pub(crate) struct Adler32 {
    a: u32,
    b: u32,
}

impl Adler32 {
    pub(crate) fn new() -> Adler32 {
        Adler32 { a: 1, b: 0 }
    }

    /// `b` is the sum of all values of `a`, so a byte counts in it as often as there are bytes from it on.
    /// Each lane adds up every sixteenth byte, which compilers make vectors of.
    pub(crate) fn add(&mut self, bytes: &[u8]) {
        let blocks = bytes.chunks_exact(BLOCK);
        let rest = blocks.remainder();
        for block in blocks {
            let mut sums = [0u32; LANES];
            let mut sums_of_sums = [0u32; LANES];
            // These two sums cannot wrap around, since a block has at most `ROWS` rows: that is asserted
            // above. Compilers that test each for overflow would add up one lane after the other.
            for row in block.chunks_exact(LANES) {
                for lane in 0..LANES {
                    sums[lane] = sums[lane].wrapping_add(u32::from(row[lane]));
                    sums_of_sums[lane] = sums_of_sums[lane].wrapping_add(sums[lane]);
                }
            }
            let mut a = u64::from(self.a);
            let mut b = u64::from(self.b) + a * BLOCK as u64;
            for lane in 0..LANES {
                a += u64::from(sums[lane]);
                b += u64::from(sums_of_sums[lane]) * LANES as u64;
                b -= u64::from(sums[lane]) * lane as u64;
            }
            self.a = (a % 65521) as u32;
            self.b = (b % 65521) as u32;
        }
        // So few that no sum can be too large.
        let (mut a, mut b) = (self.a, self.b);
        for byte in rest {
            a += u32::from(*byte);
            b += a;
        }
        self.a = a % 65521;
        self.b = b % 65521;
    }

    pub(crate) fn sum(&self) -> u32 {
        self.b << 16 | self.a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_of_any_length() {
        let bytes: Vec<u8> =
            (0..20_000u32).map(|i| if i < 9000 { 255 } else { (i * i >> 5) as u8 }).collect();
        // The first 9,000 bytes are as large as can be, and that must stay so for one block, for two, and for
        // one with every rest: the sums of a lane are added without a test for overflow.
        let near_a_block = BLOCK - LANES - 1..=BLOCK + LANES + 1;
        let others = [8191usize, 8192, 8193, 12_345, 20_000];
        for length in (0..=2 * LANES + 1).chain(near_a_block).chain(others) {
            // At once, and in two parts.
            for first in [0, length / 3] {
                let (mut a, mut b) = (1u32, 0u32);
                let mut sum = Adler32::new();
                for part in [&bytes[..first], &bytes[first..length]] {
                    sum.add(part);
                    for byte in part {
                        a = (a + u32::from(*byte)) % 65521;
                        b = (b + a) % 65521;
                    }
                }
                assert_eq!(sum.sum(), b << 16 | a, "{} bytes", length);
            }
        }
    }
}
