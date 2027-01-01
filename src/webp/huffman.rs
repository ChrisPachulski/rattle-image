//! The prefix codes of lossless WebP.

use super::lossless::BitReader;
use super::{WebpError, corrupt, error};

const MAX_LEN: usize = 15;
/// Codes up to this length are looked up in a table.
const TABLE_BITS: usize = 10;

#[derive(Clone, Copy)]
pub(super) enum Node {
    Empty,
    Leaf(u16),
    /// How much further on its children are.
    Branch(usize),
}

pub(super) enum Code {
    /// A symbol that takes no bits.
    Single(u16),
    Tree {
        /// By the next bits: the length of a code above 16 bits of its symbol, or for longer codes one
        /// more than the place in `nodes` where the rest of them starts.
        table: Vec<u32>,
        nodes: Vec<Node>,
    },
}

fn invalid<T>() -> Result<T, WebpError> {
    error("Invalid Huffman code")
}

impl Code {
    /// The code that follows from the lengths of all codes, zero being for symbols without one.
    pub(super) fn from_lengths(lengths: &[u8]) -> Result<Code, WebpError> {
        let mut counts = [0u16; MAX_LEN + 1];
        for len in lengths.iter().filter(|len| **len != 0) {
            counts[usize::from(*len)] += 1;
        }
        let used = counts.iter().map(|count| usize::from(*count)).sum::<usize>();
        let Some(max_len) = counts.iter().rposition(|count| *count != 0) else {
            return invalid();
        };
        if used == 1 {
            let symbol = lengths.iter().position(|len| *len != 0).unwrap_or(0);
            return Ok(Code::Single(symbol as u16));
        }
        // These numbers wrap: a complete code of the longest length ends at zero.
        let mut next = [0u16; MAX_LEN + 1];
        let mut code = 0u16;
        for len in 1..=max_len {
            next[len] = code;
            code = code.wrapping_add(counts[len]) << 1;
        }
        if code != (2u32 << max_len) as u16 {
            return invalid();
        }

        let table_bits = max_len.min(TABLE_BITS);
        let mut table = vec![0u32; 1 << table_bits];
        let mut nodes: Vec<Node> = Vec::new();
        for (symbol, len) in lengths.iter().enumerate() {
            let len = usize::from(*len);
            if len == 0 {
                continue;
            }
            let code = next[len];
            next[len] = code.wrapping_add(1);
            let reversed = usize::from(code.reverse_bits() >> (16 - len));
            if len <= table_bits {
                for entry in table[reversed..].iter_mut().step_by(1 << len) {
                    *entry = (len as u32) << 16 | symbol as u32;
                }
                continue;
            }
            let entry = &mut table[reversed & ((1 << table_bits) - 1)];
            if *entry == 0 {
                nodes.push(Node::Empty);
                *entry = nodes.len() as u32;
            }
            let mut node = *entry as usize - 1;
            for depth in (0..len - table_bits).rev() {
                let offset = match nodes.get(node) {
                    Some(Node::Branch(offset)) => *offset,
                    Some(Node::Empty) => {
                        let offset = nodes.len() - node;
                        nodes[node] = Node::Branch(offset);
                        nodes.push(Node::Empty);
                        nodes.push(Node::Empty);
                        offset
                    }
                    _ => return invalid(),
                };
                node += offset + (usize::from(code) >> depth & 1);
            }
            match nodes.get(node) {
                Some(Node::Empty) => nodes[node] = Node::Leaf(symbol as u16),
                _ => return invalid(),
            }
        }
        Ok(Code::Tree { table, nodes })
    }

    pub(super) fn of_two(zero: u16, one: u16) -> Code {
        Code::Tree {
            table: vec![1 << 16 | u32::from(zero), 1 << 16 | u32::from(one)],
            nodes: Vec::new(),
        }
    }

    pub(super) fn is_single(&self) -> bool {
        matches!(self, Code::Single(_))
    }

    /// Reads a symbol. The reader has to be filled.
    #[inline]
    pub(super) fn read(&self, bits: &mut BitReader) -> Result<u16, WebpError> {
        let (table, nodes) = match self {
            Code::Single(symbol) => return Ok(*symbol),
            Code::Tree { table, nodes } => (table, nodes),
        };
        let next = bits.next_bits() as u16;
        let entry = table[usize::from(next) & (table.len() - 1)];
        if entry >> 16 != 0 {
            bits.skip(entry >> 16)?;
            return Ok(entry as u16);
        }
        let mut rest = next >> TABLE_BITS;
        let mut len = TABLE_BITS as u32;
        let mut node = (entry as usize).wrapping_sub(1);
        loop {
            match nodes.get(node) {
                Some(Node::Branch(offset)) => {
                    node += offset + usize::from(rest & 1);
                    rest >>= 1;
                    len += 1;
                }
                Some(Node::Leaf(symbol)) => {
                    bits.skip(len)?;
                    return Ok(*symbol);
                }
                Some(Node::Empty) => return invalid(),
                None => return corrupt(),
            }
        }
    }

    /// The length of the next code and its symbol, if it is a short one.
    pub(super) fn peek(&self, bits: &BitReader) -> Option<(u32, u16)> {
        match self {
            Code::Single(symbol) => Some((0, *symbol)),
            Code::Tree { table, .. } => {
                let entry = table[bits.next_bits() as usize & (table.len() - 1)];
                if entry >> 16 == 0 { None } else { Some((entry >> 16, entry as u16)) }
            }
        }
    }
}
