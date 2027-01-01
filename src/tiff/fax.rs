//! Decompresses CCITT group 4 fax, which has one bit to a pixel. A port of the fax crate.

use std::io;

/// The codes for runs of white pixels: how many bits and which. First those for 0 to 63 pixels, then
/// those for multiples of 64, after which another code follows.
const WHITE: [(u8, u16); 104] = [
    (8, 53),
    (6, 7),
    (4, 7),
    (4, 8),
    (4, 11),
    (4, 12),
    (4, 14),
    (4, 15),
    (5, 19),
    (5, 20),
    (5, 7),
    (5, 8),
    (6, 8),
    (6, 3),
    (6, 52),
    (6, 53),
    (6, 42),
    (6, 43),
    (7, 39),
    (7, 12),
    (7, 8),
    (7, 23),
    (7, 3),
    (7, 4),
    (7, 40),
    (7, 43),
    (7, 19),
    (7, 36),
    (7, 24),
    (8, 2),
    (8, 3),
    (8, 26),
    (8, 27),
    (8, 18),
    (8, 19),
    (8, 20),
    (8, 21),
    (8, 22),
    (8, 23),
    (8, 40),
    (8, 41),
    (8, 42),
    (8, 43),
    (8, 44),
    (8, 45),
    (8, 4),
    (8, 5),
    (8, 10),
    (8, 11),
    (8, 82),
    (8, 83),
    (8, 84),
    (8, 85),
    (8, 36),
    (8, 37),
    (8, 88),
    (8, 89),
    (8, 90),
    (8, 91),
    (8, 74),
    (8, 75),
    (8, 50),
    (8, 51),
    (8, 52),
    (5, 27),
    (5, 18),
    (6, 23),
    (7, 55),
    (8, 54),
    (8, 55),
    (8, 100),
    (8, 101),
    (8, 104),
    (8, 103),
    (9, 204),
    (9, 205),
    (9, 210),
    (9, 211),
    (9, 212),
    (9, 213),
    (9, 214),
    (9, 215),
    (9, 216),
    (9, 217),
    (9, 218),
    (9, 219),
    (9, 152),
    (9, 153),
    (9, 154),
    (6, 24),
    (9, 155),
    (11, 8),
    (11, 12),
    (11, 13),
    (12, 18),
    (12, 19),
    (12, 20),
    (12, 21),
    (12, 22),
    (12, 23),
    (12, 28),
    (12, 29),
    (12, 30),
    (12, 31),
];
const BLACK: [(u8, u16); 104] = [
    (10, 55),
    (3, 2),
    (2, 3),
    (2, 2),
    (3, 3),
    (4, 3),
    (4, 2),
    (5, 3),
    (6, 5),
    (6, 4),
    (7, 4),
    (7, 5),
    (7, 7),
    (8, 4),
    (8, 7),
    (9, 24),
    (10, 23),
    (10, 24),
    (10, 8),
    (11, 103),
    (11, 104),
    (11, 108),
    (11, 55),
    (11, 40),
    (11, 23),
    (11, 24),
    (12, 202),
    (12, 203),
    (12, 204),
    (12, 205),
    (12, 104),
    (12, 105),
    (12, 106),
    (12, 107),
    (12, 210),
    (12, 211),
    (12, 212),
    (12, 213),
    (12, 214),
    (12, 215),
    (12, 108),
    (12, 109),
    (12, 218),
    (12, 219),
    (12, 84),
    (12, 85),
    (12, 86),
    (12, 87),
    (12, 100),
    (12, 101),
    (12, 82),
    (12, 83),
    (12, 36),
    (12, 55),
    (12, 56),
    (12, 39),
    (12, 40),
    (12, 88),
    (12, 89),
    (12, 43),
    (12, 44),
    (12, 90),
    (12, 102),
    (12, 103),
    (10, 15),
    (12, 200),
    (12, 201),
    (12, 91),
    (12, 51),
    (12, 52),
    (12, 53),
    (13, 108),
    (13, 109),
    (13, 74),
    (13, 75),
    (13, 76),
    (13, 77),
    (13, 114),
    (13, 115),
    (13, 116),
    (13, 117),
    (13, 118),
    (13, 119),
    (13, 82),
    (13, 83),
    (13, 84),
    (13, 85),
    (13, 90),
    (13, 91),
    (13, 100),
    (13, 101),
    (11, 8),
    (11, 12),
    (11, 13),
    (12, 18),
    (12, 19),
    (12, 20),
    (12, 21),
    (12, 22),
    (12, 23),
    (12, 28),
    (12, 29),
    (12, 30),
    (12, 31),
];

const LONGEST: u32 = 13;

/// What the next 13 bits stand for.
#[derive(Clone, Copy)]
struct Run {
    pixels: u16,
    /// 0 if there is no such code.
    len: u8,
    /// How many bits have to be left. That can be more than the length, because fax looks at as many as
    /// the longest code has that starts in the same way.
    needed: u8,
}

/// `start` is how many bits decide which codes are looked at together.
fn run_table(codes: &[(u8, u16); 104], start: u32) -> Vec<Run> {
    let mut longest = [start as u8; 32];
    for (len, code) in codes {
        if u32::from(*len) > start {
            let group = usize::from(*code >> (u32::from(*len) - start));
            longest[group] = longest[group].max(*len);
        }
    }
    let mut table: Vec<Run> = (0..1usize << LONGEST)
        .map(|bits| Run { pixels: 0, len: 0, needed: longest[bits >> (LONGEST - start)] })
        .collect();
    for (i, (len, code)) in codes.iter().enumerate() {
        let pixels = if i < 64 { i } else { (i - 63) * 64 };
        let shift = LONGEST - u32::from(*len);
        let first = usize::from(*code) << shift;
        for run in &mut table[first..first + (1 << shift)] {
            run.pixels = pixels as u16;
            run.len = *len;
        }
    }
    table
}

enum Mode {
    Pass,
    Horizontal,
    Vertical(i32),
    Extension,
    End,
}

/// Where the colour changes in the line before, and how far it was looked at.
struct Edges<'a> {
    edges: &'a [u16],
    position: usize,
}

impl Edges<'_> {
    fn seek_back(&mut self, start: u16) {
        self.position = self.position.min(self.edges.len().saturating_sub(1));
        while self.position > 0 && start < self.edges[self.position - 1] {
            self.position -= 1;
        }
    }

    fn next(&mut self) -> Option<u16> {
        let edge = self.edges.get(self.position).copied();
        if edge.is_some() {
            self.position += 1;
        }
        edge
    }

    /// The next change to a colour after `start`.
    fn next_change(&mut self, start: u16, to_black: bool, is_start_of_row: bool) -> Option<u16> {
        if is_start_of_row {
            self.position = if to_black { 0 } else { 1 };
            let edge = self.edges.get(self.position).copied();
            self.position += 1;
            return edge;
        }
        while self.position < self.edges.len() && self.edges[self.position] <= start {
            self.position += 1;
        }
        // Changes to black are at even places.
        if self.position < self.edges.len() && (self.position % 2 == 0) != to_black {
            self.position += 1;
        }
        self.next()
    }
}

pub(super) struct FaxReader<'a> {
    data: &'a [u8],
    /// The next bit.
    position: usize,
    white: Vec<Run>,
    black: Vec<Run>,
    width: u16,
    lines_left: u16,
    /// Where the colour changes in the last line, which starts with white.
    reference: Vec<u16>,
    current: Vec<u16>,
    line: Vec<u8>,
    line_read: usize,
}

fn invalid() -> io::Error {
    io::Error::other("Decode Error")
}

impl<'a> FaxReader<'a> {
    pub(super) fn new(data: &'a [u8], width: u16, height: u16) -> FaxReader<'a> {
        FaxReader {
            data,
            position: 0,
            white: run_table(&WHITE, 4),
            black: run_table(&BLACK, 5),
            width,
            lines_left: height,
            reference: Vec::new(),
            current: Vec::new(),
            line: Vec::new(),
            line_read: 0,
        }
    }

    fn bits_left(&self) -> usize {
        self.data.len() * 8 - self.position
    }

    /// The next bits, of which there can be 16, with zeros after the end of the data.
    fn peek(&self, count: u32) -> u32 {
        let first = self.position / 8;
        let mut bits = 0u32;
        for i in first..first + 3 {
            bits = bits << 8 | self.data.get(i).map_or(0, |byte| u32::from(*byte));
        }
        bits << (8 + self.position % 8) >> (32 - count)
    }

    fn skip(&mut self, count: usize) {
        self.position += count.min(self.bits_left());
    }

    fn mode(&mut self) -> Option<Mode> {
        if self.bits_left() < 7 {
            return None;
        }
        let (mode, len) = match self.peek(7) {
            // Only the first zeros of the code are looked at.
            0b000_0000 => (Mode::End, 12),
            0b000_0001 => (Mode::Extension, 7),
            0b000_0010 => (Mode::Vertical(-3), 7),
            0b000_0011 => (Mode::Vertical(3), 7),
            0b000_0100..=0b000_0101 => (Mode::Vertical(-2), 6),
            0b000_0110..=0b000_0111 => (Mode::Vertical(2), 6),
            0b000_1000..=0b000_1111 => (Mode::Pass, 4),
            0b001_0000..=0b001_1111 => (Mode::Horizontal, 3),
            0b010_0000..=0b010_1111 => (Mode::Vertical(-1), 3),
            0b011_0000..=0b011_1111 => (Mode::Vertical(1), 3),
            _ => (Mode::Vertical(0), 1),
        };
        self.skip(len);
        Some(mode)
    }

    /// Reads how many pixels of a colour follow.
    fn run(&mut self, is_black: bool) -> Option<u16> {
        let mut sum = 0u16;
        loop {
            let table = if is_black { &self.black } else { &self.white };
            let run = table[self.peek(LONGEST) as usize];
            if run.len == 0 || self.bits_left() < usize::from(run.needed) {
                return None;
            }
            self.skip(usize::from(run.len));
            sum = sum.checked_add(run.pixels)?;
            if run.pixels < 64 {
                return Some(sum);
            }
        }
    }

    /// Decodes the changes of a line into `current`. Says whether there was one, or `None` if the data
    /// is damaged.
    fn read_changes(&mut self, reference: &[u16]) -> Option<bool> {
        let mut edges = Edges { edges: reference, position: 0 };
        let mut at = 0u16;
        let mut is_black = false;
        let mut is_start_of_row = true;
        loop {
            match self.mode()? {
                Mode::Pass => {
                    if is_start_of_row && !is_black {
                        edges.position += 1;
                    } else {
                        edges.next_change(at, !is_black, false)?;
                    }
                    if let Some(next) = edges.next() {
                        at = next;
                    }
                }
                Mode::Vertical(delta) => {
                    let above = edges.next_change(at, !is_black, is_start_of_row);
                    let change = i32::from(above.unwrap_or(self.width)) + delta;
                    if change < 0 || change > i32::from(self.width) {
                        return Some(true);
                    }
                    at = change as u16;
                    if at < self.width {
                        self.current.push(at);
                    }
                    is_black = !is_black;
                    if delta < 0 {
                        edges.seek_back(at);
                    }
                }
                Mode::Horizontal => {
                    let first = self.run(is_black)?;
                    let second = self.run(!is_black)?;
                    let change = at.checked_add(first)?;
                    let end = change.checked_add(second)?;
                    if change < self.width {
                        self.current.push(change);
                    }
                    if end >= self.width {
                        return Some(true);
                    }
                    self.current.push(end);
                    at = end;
                }
                Mode::Extension => return None,
                Mode::End => return Some(false),
            }
            is_start_of_row = false;
            if at >= self.width {
                return Some(true);
            }
        }
    }

    /// Makes pixels of the changes in `reference`: 1 is black.
    fn draw_line(&mut self) {
        self.line.clear();
        self.line.resize(usize::from(self.width).div_ceil(8), 0);
        self.line_read = 0;
        let width = usize::from(self.width);
        let mut at = 0usize;
        let mut last = 0u16;
        let mut is_black = false;
        for change in &self.reference {
            // Damaged data can have changes that go back.
            let end = (at + usize::from(change.saturating_sub(last))).min(width);
            if is_black {
                fill_bits(&mut self.line, at, end);
            }
            at = end;
            last = *change;
            is_black = !is_black;
        }
        if is_black {
            fill_bits(&mut self.line, at, width);
        }
    }

    pub(super) fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.line_read == self.line.len() && self.lines_left > 0 {
            let reference = std::mem::take(&mut self.reference);
            let Some(is_line) = self.read_changes(reference.as_slice()) else {
                return Err(invalid());
            };
            if is_line {
                self.lines_left -= 1;
                self.reference = std::mem::replace(&mut self.current, reference);
                self.current.clear();
                self.draw_line();
            } else {
                self.reference = reference;
            }
        }
        let left = &self.line[self.line_read..];
        let count = left.len().min(out.len());
        out[..count].copy_from_slice(&left[..count]);
        self.line_read += count;
        Ok(count)
    }
}

fn fill_bits(line: &mut [u8], start: usize, end: usize) {
    if start >= end {
        return;
    }
    let (first, last) = (start / 8, (end - 1) / 8);
    let from_start = 0xffu8 >> (start % 8);
    let to_end = 0xffu8 << (7 - (end - 1) % 8);
    if first == last {
        line[first] |= from_start & to_end;
        return;
    }
    line[first] |= from_start;
    line[first + 1..last].fill(0xff);
    line[last] |= to_end;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_lines() {
        // Horizontal with 3 white and 5 black pixels, then to the end; the same line again, as three
        // changes right below the ones above; the end.
        let data = [0b0011_0000, 0b0111_1111, 0b0000_0000, 0b0001_0000, 0b0000_0001];
        let mut input = FaxReader::new(&data, 12, 9);
        let mut line = [0u8; 2];
        for _ in 0..2 {
            assert_eq!(input.read(&mut line).unwrap(), 2);
            assert_eq!(line, [0b0001_1111, 0]);
        }
        assert_eq!(input.read(&mut line).unwrap(), 0);
    }

    #[test]
    fn refuses_what_is_no_code() {
        // An extension, which is not supported.
        let mut input = FaxReader::new(&[0b0000_0011, 0xff], 12, 9);
        assert!(input.read(&mut [0; 2]).is_err());
        assert!(FaxReader::new(&[], 12, 9).read(&mut [0; 2]).is_err());
    }

    #[test]
    fn fills_bits() {
        for start in 0..24 {
            for end in 0..24 {
                let mut line = [0u8; 3];
                fill_bits(&mut line, start, end);
                for at in 0..24 {
                    let bit = line[at / 8] >> (7 - at % 8) & 1;
                    assert_eq!(bit == 1, (start..end).contains(&at));
                }
            }
        }
    }
}
