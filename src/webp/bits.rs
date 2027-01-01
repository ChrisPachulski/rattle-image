//! The arithmetic decoder of VP8.

use super::{WebpError, corrupt};

/// What was read but isn't used up yet. A loop that takes many bits keeps a copy in a variable: compilers
/// that test for overflow leave what is behind a reference in memory, and store it for each bit.
#[derive(Clone, Copy)]
pub(super) struct State {
    value: u64,
    range: u32,
    bit_count: i32,
}

/// Reads decisions that were written with a known probability each.
pub(super) struct BoolDecoder<'a> {
    data: &'a [u8],
    position: usize,
    state: State,
    /// libwebp allows reading one byte more than there is.
    has_spare: bool,
    past_end: bool,
}

impl<'a> BoolDecoder<'a> {
    pub(super) fn new(data: &'a [u8]) -> BoolDecoder<'a> {
        BoolDecoder {
            data,
            position: 0,
            state: State { value: 0, range: 255, bit_count: -8 },
            has_spare: true,
            past_end: false,
        }
    }

    /// Reading too much gives zeros, and an error here.
    pub(super) fn check(&self) -> Result<(), WebpError> {
        if self.past_end { corrupt() } else { Ok(()) }
    }

    pub(super) fn state(&self) -> State {
        self.state
    }

    pub(super) fn set_state(&mut self, state: State) {
        self.state = state;
    }

    #[inline(never)]
    fn load(&mut self, mut state: State) -> State {
        let rest = &self.data[self.position..];
        if rest.len() >= 4 {
            let bytes = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
            self.position += 4;
            state.value = state.value << 32 | u64::from(bytes);
            state.bit_count += 32;
        } else if !rest.is_empty() {
            state.value = state.value << 8 | u64::from(rest[0]);
            self.position += 1;
            state.bit_count += 8;
        } else if self.has_spare {
            self.has_spare = false;
            state.value <<= 8;
            state.bit_count += 8;
        } else {
            self.past_end = true;
        }
        state
    }

    /// `probability` is that of `false`, in parts of 256.
    #[inline]
    pub(super) fn bit(&mut self, probability: u8) -> bool {
        let mut state = self.state;
        let bit = self.bit_of(&mut state, probability);
        self.state = state;
        bit
    }

    /// The same for a state that the caller keeps.
    #[inline(always)]
    pub(super) fn bit_of(&mut self, state: &mut State, probability: u8) -> bool {
        if state.bit_count < 0 {
            *state = self.load(*state);
            if self.past_end {
                return false;
            }
        }
        let split = 1 + (((state.range - 1) * u32::from(probability)) >> 8);
        let big_split = u64::from(split) << state.bit_count;
        let bit = state.value >= big_split;
        if bit {
            state.range -= split;
            state.value -= big_split;
        } else {
            state.range = split;
        }
        // Makes the range at least 128 again.
        let shift = state.range.leading_zeros().saturating_sub(24);
        state.range <<= shift;
        state.bit_count -= shift as i32;
        bit
    }

    pub(super) fn flag(&mut self) -> bool {
        self.bit(128)
    }

    /// A number of up to 8 bits, the high one first.
    pub(super) fn literal(&mut self, len: u32) -> u8 {
        let mut number = 0u8;
        for _ in 0..len {
            number = number << 1 | u8::from(self.flag());
        }
        number
    }

    /// Zero, unless a flag says that a number and its sign follow.
    pub(super) fn optional_signed(&mut self, len: u32) -> i32 {
        if !self.flag() {
            return 0;
        }
        let number = i32::from(self.literal(len));
        if self.flag() { -number } else { number }
    }

    /// Walks a tree from its first node. Each node has the places of its two children, or for a
    /// leaf its value, negated.
    #[inline]
    pub(super) fn tree(&mut self, tree: &[i8], probabilities: &[u8]) -> u8 {
        let mut node = 0usize;
        loop {
            let next = tree[node + usize::from(self.bit(probabilities[node / 2]))];
            if next <= 0 {
                return (-next) as u8;
            }
            node = next as usize;
        }
    }
}
