//! Decompresses LZW, as GIF and TIFF use it. A port of weezl.
//!
//! The data comes and goes in pieces, and how much it reads ahead of what fits into the output is that
//! of weezl, because that decides whether damage further on is noticed.

const MAX_CODE_SIZE: u32 = 12;
const MAX_CODES: usize = 1 << MAX_CODE_SIZE;
/// How many codes are looked at together.
const BURST: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Ok,
    /// Nothing was read, and either nothing written or only what was left over.
    NoProgress,
    /// The code for the end came.
    Done,
    /// A code came that cannot be there yet.
    Invalid,
}

/// What each code stands for: the bytes of an earlier code and one more.
struct Table {
    len: usize,
    before: Vec<u16>,
    last: Vec<u8>,
    first: Vec<u8>,
    depth: Vec<u16>,
}

impl Table {
    fn push(&mut self, before: u16, last: u8, first: u8, depth: u16) {
        self.before[self.len] = before;
        self.last[self.len] = last;
        self.first[self.len] = first;
        self.depth[self.len] = depth;
        self.len += 1;
    }

    /// Adds the bytes of a code and one more.
    fn extend(&mut self, code: u16, last: u8) {
        let code_at = usize::from(code);
        self.push(code, last, self.first[code_at], self.depth[code_at] + 1);
    }

    fn depth(&self, code: u16) -> usize {
        usize::from(self.depth[usize::from(code)])
    }

    /// Writes the bytes of a code into as much space, and returns the first.
    fn write(&self, code: u16, out: &mut [u8]) -> u8 {
        let mut at = usize::from(code);
        for byte in out.iter_mut().rev() {
            *byte = self.last[at];
            at = usize::from(self.before[at]);
        }
        self.first[usize::from(code)]
    }
}

pub(crate) struct Decoder {
    /// Whether codes start at the high bit of a byte.
    high_first: bool,
    /// How many bits a byte has before it is compressed.
    size: u32,
    /// Whether codes get longer one code early, and the output is not read past its end. For TIFF.
    is_tiff: bool,
    table: Table,
    /// The last word if it did not fit, of which some is written already.
    word: Vec<u8>,
    word_read: usize,
    word_len: usize,
    last_code: Option<u16>,
    has_ended: bool,
    buffer: u64,
    buffer_len: u32,
    code_size: u32,
}

impl Decoder {
    pub(crate) fn for_gif(size: u32) -> Decoder {
        Decoder::new(false, size, false)
    }

    pub(crate) fn for_tiff() -> Decoder {
        Decoder::new(true, 8, true)
    }

    fn new(high_first: bool, size: u32, is_tiff: bool) -> Decoder {
        Decoder {
            high_first,
            size,
            is_tiff,
            table: Table {
                len: 0,
                before: vec![0; MAX_CODES],
                last: vec![0; MAX_CODES],
                first: vec![0; MAX_CODES],
                depth: vec![0; MAX_CODES],
            },
            word: vec![0; MAX_CODES],
            word_read: 0,
            word_len: 0,
            last_code: None,
            has_ended: false,
            buffer: 0,
            buffer_len: 0,
            code_size: size + 1,
        }
    }

    pub(crate) fn has_ended(&self) -> bool {
        self.has_ended
    }

    fn clear_code(&self) -> u16 {
        1 << self.size
    }

    /// The code that would be added next, which is the number of codes, two of them special.
    fn next_code(&self) -> u16 {
        self.table.len.max((1 << self.size) + 2) as u16
    }

    /// The last code before codes get longer.
    fn last_of_size(&self) -> u16 {
        ((1u32 << self.code_size) - 1) as u16 - u16::from(self.is_tiff)
    }

    fn start_table(&mut self) {
        self.code_size = self.size + 1;
        if self.table.len == 0 {
            for byte in 0..1u16 << self.size {
                self.table.push(0, byte as u8, byte as u8, 1);
            }
            self.table.push(0, 0, 0, 0);
            self.table.push(0, 0, 0, 0);
        }
        self.table.len = (1 << self.size) + 2;
    }

    fn fill(&mut self, input: &mut &[u8]) {
        let count = (((64 - self.buffer_len) / 8) as usize).min(input.len());
        for byte in &input[..count] {
            let place = if self.high_first { 56 - self.buffer_len } else { self.buffer_len };
            self.buffer |= u64::from(*byte) << place;
            self.buffer_len += 8;
        }
        *input = &input[count..];
    }

    /// The code after `skipped` others, if it is all there.
    fn peek(&self, skipped: u32) -> Option<u16> {
        let start = skipped * self.code_size;
        if start + self.code_size > self.buffer_len {
            return None;
        }
        let bits = if self.high_first {
            self.buffer << start >> (64 - self.code_size)
        } else {
            self.buffer >> start & ((1 << self.code_size) - 1)
        };
        Some(bits as u16)
    }

    fn skip(&mut self, codes: u32) {
        let bits = codes * self.code_size;
        self.buffer = match (bits < 64, self.high_first) {
            (false, _) => 0,
            (true, true) => self.buffer << bits,
            (true, false) => self.buffer >> bits,
        };
        self.buffer_len -= bits;
    }

    /// Writes the bytes of a code to `word`, and returns the first.
    fn write_word(&mut self, code: u16) -> u8 {
        self.word_read = 0;
        self.word_len = self.table.depth(code);
        self.table.write(code, &mut self.word[..self.word_len])
    }

    /// Keeps a word that is written already.
    fn keep_word(&mut self, bytes: &[u8]) {
        self.word[..bytes.len()].copy_from_slice(bytes);
        self.word_len = bytes.len();
        self.word_read = bytes.len();
    }

    /// The first code after the start or after the table was cleared.
    fn read_first(&mut self, input: &mut &[u8]) -> Status {
        if self.buffer_len < self.code_size {
            self.fill(input);
        }
        let Some(code) = self.peek(0) else {
            return Status::NoProgress;
        };
        self.skip(1);
        if code >= self.next_code() {
            return Status::Invalid;
        }
        if code == self.clear_code() {
            self.start_table();
        } else if code == self.clear_code() + 1 {
            self.has_ended = true;
            return Status::Done;
        } else {
            if self.table.len == 0 {
                self.start_table();
            }
            self.write_word(code);
            self.last_code = Some(code);
        }
        Status::Ok
    }

    /// Reads codes until `out` is full or there is nothing left to read. Returns how many bytes it
    /// read and wrote.
    pub(crate) fn decode(&mut self, mut input: &[u8], out: &mut [u8]) -> (usize, usize, Status) {
        if self.has_ended {
            return (0, 0, Status::Done);
        }
        let input_len = input.len();
        let mut status = Status::Ok;
        if self.last_code.is_none() {
            status = self.read_first(&mut input);
        }
        let mut written = 0usize;
        if self.last_code.is_some() {
            let left = &self.word[self.word_read..self.word_len];
            written = left.len().min(out.len());
            out[..written].copy_from_slice(&left[..written]);
            if written == 0 {
                status = Status::NoProgress;
            }
            self.word_read += written;
        }
        // Where the last word is in `out`, if it is there.
        let mut word: Option<(usize, usize)> = None;
        while self.word_read == self.word_len {
            if self.is_tiff && written == out.len() {
                break;
            }
            let Some(mut last) = self.last_code else {
                break;
            };
            self.fill(&mut input);

            // Codes that are known already and fit are independent of each other. The one after them
            // is special, at least because it is the last one looked at.
            let known_codes = self.next_code();
            let mut size_left = self.last_of_size().saturating_sub(known_codes);
            let mut count = 0u32;
            let mut found = None;
            while let Some(code) = self.peek(count).filter(|_| (count as usize) < BURST) {
                if let Some(known) = found.replace(code) {
                    let depth = self.table.depth(known);
                    let first = self.table.write(known, &mut out[written..written + depth]);
                    word = Some((written, written + depth));
                    written += depth;
                    self.table.extend(last, first);
                    last = known;
                }
                count += 1;
                let special = self.clear_code();
                if size_left == 0 || code == special || code == special + 1 || code >= known_codes {
                    break;
                }
                size_left -= 1;
                let (depth, space) = (self.table.depth(code), out.len() - written);
                if space < depth || self.is_tiff && space == depth {
                    break;
                }
            }
            let Some(code) = found else {
                break;
            };
            self.skip(count);
            self.last_code = None;
            if code == self.clear_code() {
                self.start_table();
                word = None;
                break;
            }
            if code == self.clear_code() + 1 {
                self.has_ended = true;
                status = Status::Done;
                word = None;
                break;
            }
            let next_code = self.next_code();
            if code > next_code {
                status = Status::Invalid;
                word = None;
                break;
            }

            // The next code itself is the last word and its first byte again.
            let is_next = code == next_code;
            let depth = if is_next { self.table.depth(last) + 1 } else { self.table.depth(code) };
            let fits = depth <= out.len() - written;
            let first = if is_next {
                if let Some((start, end)) = word.take() {
                    self.keep_word(&out[start..end]);
                }
                let first = self.word[0];
                self.word[self.word_len] = first;
                self.word_len += 1;
                self.word_read = 0;
                first
            } else {
                word = None;
                self.write_word(code)
            };
            if fits {
                out[written..written + depth].copy_from_slice(&self.word[..depth]);
                word = Some((written, written + depth));
                written += depth;
                self.word_read = self.word_len;
            }
            if self.table.len < MAX_CODES {
                let is_last = next_code >= self.last_of_size();
                self.table.extend(last, first);
                if is_last && self.code_size < MAX_CODE_SIZE {
                    self.code_size += 1;
                }
            }
            self.last_code = Some(code);
            if !fits || written == out.len() {
                break;
            }
        }
        if let Some((start, end)) = word {
            self.keep_word(&out[start..end]);
        }
        let read = input_len - input.len();
        if read > 0 && status == Status::NoProgress {
            status = Status::Ok;
        }
        (read, written, status)
    }
}
