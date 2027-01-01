//! Writes lossless WebP, in a simple way that takes little time.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

struct BitWriter {
    bytes: Vec<u8>,
    buffer: u64,
    len: u32,
}

impl BitWriter {
    /// Writes a number of up to 60 bits, the low one first.
    #[inline]
    fn write(&mut self, bits: u64, len: u32) {
        self.buffer |= bits << self.len;
        self.len += len;
        if self.len >= 64 {
            self.bytes.extend_from_slice(&self.buffer.to_le_bytes());
            self.len -= 64;
            self.buffer = bits.checked_shr(len - self.len).unwrap_or(0);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        let count = self.len.div_ceil(8) as usize;
        self.bytes.extend_from_slice(&self.buffer.to_le_bytes()[..count]);
        self.bytes
    }

    /// A code for one symbol, which then takes no bits.
    fn write_single_code(&mut self, symbol: usize) {
        self.write(1, 2);
        if symbol <= 1 {
            self.write(0, 1);
            self.write(symbol as u64, 1);
        } else {
            self.write(1, 1);
            self.write(symbol as u64, 8);
        }
    }
}

/// How often a node of the tree is used, and which one it is. The rarest is the greatest.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Node(u32, u16);

impl Ord for Node {
    fn cmp(&self, other: &Node) -> Ordering {
        other.0.cmp(&self.0)
    }
}

impl PartialOrd for Node {
    fn partial_cmp(&self, other: &Node) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The code of each symbol, and how many bits it has.
struct Code {
    symbols: Vec<(u16, u32)>,
}

impl Code {
    /// The best code with no more than `limit` bits for a symbol, or `None` for less than two symbols.
    fn new(counts: &[u32], limit: usize) -> Option<Code> {
        let leaves: Vec<Node> = counts
            .iter()
            .enumerate()
            .filter(|(_, count)| **count > 0)
            .map(|(symbol, count)| Node(*count, symbol as u16))
            .collect();
        if leaves.len() < 2 {
            return None;
        }

        // Joins the two rarest nodes until there is one left.
        let mut pairs: Vec<(u16, u16)> = Vec::new();
        let mut nodes = BinaryHeap::from(leaves);
        while let Some(first) = nodes.pop() {
            let Some(mut second) = nodes.peek_mut() else {
                break;
            };
            pairs.push((first.1, second.1));
            *second = Node(first.0 + second.0, (counts.len() + pairs.len() - 1) as u16);
        }
        let mut lengths = vec![0usize; counts.len()];
        let mut stack = vec![(counts.len() + pairs.len() - 1, 0usize)];
        while let Some((node, depth)) = stack.pop() {
            if node < counts.len() {
                lengths[node] = depth;
            } else {
                let (left, right) = pairs[node - counts.len()];
                stack.push((usize::from(left), depth + 1));
                stack.push((usize::from(right), depth + 1));
            }
        }
        if lengths.iter().any(|len| *len > limit) {
            shorten(lengths.as_mut_slice(), counts, limit);
        }

        let mut symbols = vec![(0u16, 0u32); counts.len()];
        let mut code = 0u32;
        for len in 1..=limit {
            for (symbol, _) in symbols.iter_mut().zip(&lengths).filter(|(_, l)| **l == len) {
                *symbol = ((code as u16).reverse_bits() >> (16 - len), len as u32);
                code += 1;
            }
            code <<= 1;
        }
        Some(Code { symbols })
    }
}

/// Makes a code that has no more than `limit` bits for a symbol out of one that has.
fn shorten(lengths: &mut [usize], counts: &[u32], limit: usize) {
    let mut symbols_of = [0u32; 16];
    for len in lengths.iter() {
        symbols_of[(*len).min(limit)] += 1;
    }
    let mut total = (1..=limit).map(|len| symbols_of[len] << (limit - len)).sum::<u32>();
    while total > 1 << limit {
        let mut len = limit - 1;
        while symbols_of[len] == 0 {
            len -= 1;
        }
        symbols_of[len] -= 1;
        symbols_of[limit] -= 1;
        symbols_of[len + 1] += 2;
        total -= 1;
    }
    // The rarest symbols get the longest codes.
    let mut order: Vec<(usize, u32)> = counts.iter().copied().enumerate().collect();
    order.sort_unstable_by_key(|(_, count)| *count);
    let mut len = limit;
    for (symbol, _) in order.iter().filter(|(_, count)| *count > 0) {
        while symbols_of[len] == 0 {
            len -= 1;
        }
        lengths[*symbol] = len;
        symbols_of[len] -= 1;
    }
}

/// Chooses a code for symbols by how often they come, and writes it.
fn write_code(out: &mut BitWriter, counts: &[u32]) -> Code {
    let Some(code) = Code::new(counts, 15) else {
        out.write_single_code(counts.iter().position(|count| *count > 0).unwrap_or(0));
        return Code { symbols: vec![(0u16, 0u32); counts.len()] };
    };
    let mut len_counts = [0u32; 16];
    for (_, len) in &code.symbols {
        len_counts[*len as usize] += 1;
    }
    let len_code = Code::new(&len_counts, 7);

    // Not a simple code, and the lengths of all 19 codes for lengths follow. The last three, for
    // repeated lengths, are not used.
    out.write(0, 1);
    out.write(15, 4);
    for len in [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15usize] {
        let bits = match &len_code {
            _ if len > 15 || len_counts[len] == 0 => 0,
            Some(code) => code.symbols[len].1,
            None => 1,
        };
        out.write(u64::from(bits), 3);
    }
    if counts.len() == 256 {
        // Says how many lengths there are, less 2, in 8 bits.
        out.write(1, 1);
        out.write(3, 3);
        out.write(254, 8);
    } else {
        out.write(0, 1);
    }
    if let Some(len_code) = len_code {
        for (_, len) in &code.symbols {
            let (bits, len) = len_code.symbols[*len as usize];
            out.write(u64::from(bits), len);
        }
    }
    code
}

/// The symbol for repeating a pixel `len` times, and the bits after it.
fn repeat_symbol(len: usize) -> (usize, u64, u32) {
    if len <= 4 {
        return (256 + len - 1, 0, 0);
    }
    let len = len as u32 - 1;
    let extra = len.ilog2() - 1;
    let symbol = 2 * (extra + 1) + (len >> extra & 1);
    (256 + symbol as usize, u64::from(len & ((1 << extra) - 1)), extra)
}

/// How often the pixel at `start` comes again right after it.
#[inline]
fn count_repeats(pixels: &[u32], start: usize) -> usize {
    let pixel = pixels[start];
    pixels[start + 1..].iter().take(4096).take_while(|next| **next == pixel).count()
}

/// Subtracts each byte from the one in the same place, all four at once and each modulo 256, as the format
/// says.
#[inline]
fn subtract(a: u32, b: u32) -> u32 {
    // Each byte is at least 128 on the left and at most 127 on the right, so nothing overflows or borrows
    // from the next byte.
    const HIGH: u32 = 0x8080_8080;
    (a | HIGH).wrapping_sub(b & !HIGH) ^ (a ^ !b) & HIGH
}

/// Encodes pixels of 1 (grey), 2 (grey and alpha), 3 (RGB) or 4 (RGBA) bytes. Both sides have to be
/// 1 to 16384.
fn encode_pixels(data: &[u8], width: u32, height: u32, pixel_len: usize) -> Vec<u8> {
    let (has_color, has_alpha) = (pixel_len > 2, pixel_len % 2 == 0);
    let mut out = BitWriter { bytes: Vec::new(), buffer: 0, len: 0 };
    out.write(0x2f, 8);
    out.write(u64::from(width - 1), 14);
    out.write(u64::from(height - 1), 14);
    out.write(u64::from(has_alpha), 1);
    out.write(0, 3);
    // Green is subtracted from red and blue, and from each pixel the one above.
    out.write(0b101, 3);
    out.write(0b11_1001, 6);
    out.write(0, 1);
    out.write_single_code(2);
    for _ in 0..4 {
        out.write_single_code(0);
    }
    // No more transforms, no cache of colours and the same codes everywhere.
    out.write(0, 3);

    // Red, green, blue and alpha, the first one lowest.
    let mut pixels: Vec<u32> = data
        .chunks_exact(pixel_len)
        .map(|p| {
            let alpha = if has_alpha { p[pixel_len - 1] } else { 255 };
            let color = if has_color { [p[0], p[1], p[2]] } else { [p[0]; 3] };
            let (red, blue) = (color[0].wrapping_sub(color[1]), color[2].wrapping_sub(color[1]));
            u32::from_le_bytes([red, color[1], blue, alpha])
        })
        .collect();
    let width = width as usize;
    for row in (1..pixels.len() / width).rev() {
        let (before, rows) = pixels.split_at_mut(row * width);
        for (pixel, above) in rows[..width].iter_mut().zip(&before[(row - 1) * width..]) {
            *pixel = subtract(*pixel, *above);
        }
    }
    // The first row has nothing above and uses the pixel to the left.
    for i in (1..width).rev() {
        pixels[i] = subtract(pixels[i], pixels[i - 1]);
    }
    pixels[0] = subtract(pixels[0], 0xff00_0000);

    // By colour in the order of the file: green, red, blue and alpha.
    let is_used = [true, has_color, has_color, has_alpha];
    let mut counts = [[0u32; 256]; 4];
    // How often each symbol for the length of a repetition comes, which are after those for green.
    let mut repeat_counts = [0u32; 24];
    let mut i = 0usize;
    while i < pixels.len() {
        let [red, green, blue, alpha] = pixels[i].to_le_bytes();
        counts[0][usize::from(green)] += 1;
        counts[1][usize::from(red)] += 1;
        counts[2][usize::from(blue)] += 1;
        counts[3][usize::from(alpha)] += 1;
        let repeats = count_repeats(pixels.as_slice(), i);
        if repeats > 0 {
            repeat_counts[repeat_symbol(repeats).0 - 256] += 1;
        }
        i += 1 + repeats;
    }
    // The code and the length for each byte. One that isn't used has no bits.
    let mut codes = [[(0u16, 0u8); 256]; 4];
    let mut repeat_codes = [(0u16, 0u32); 24];
    for (place, counts) in counts.iter().enumerate() {
        if !is_used[place] {
            out.write_single_code(0);
            continue;
        }
        let mut counts = counts.to_vec();
        if place == 0 {
            counts.extend_from_slice(&repeat_counts);
        }
        let code = write_code(&mut out, counts.as_slice());
        for (to, (symbol, len)) in codes[place].iter_mut().zip(&code.symbols) {
            *to = (*symbol, *len as u8);
        }
        if place == 0 {
            repeat_codes.copy_from_slice(&code.symbols[256..]);
        }
    }
    // The distance of all repetitions: the pixel to the left.
    out.write_single_code(1);

    let mut i = 0usize;
    while i < pixels.len() {
        let [red, green, blue, alpha] = pixels[i].to_le_bytes();
        let (green, green_len) = codes[0][usize::from(green)];
        let (red, red_len) = codes[1][usize::from(red)];
        let (blue, blue_len) = codes[2][usize::from(blue)];
        let (alpha, alpha_len) = codes[3][usize::from(alpha)];
        let mut len = u32::from(green_len);
        let mut bits = u64::from(green) | u64::from(red) << len;
        len += u32::from(red_len);
        bits |= u64::from(blue) << len;
        len += u32::from(blue_len);
        bits |= u64::from(alpha) << len;
        out.write(bits, len + u32::from(alpha_len));
        let repeats = count_repeats(pixels.as_slice(), i);
        if repeats > 0 {
            let (symbol, extra, extra_len) = repeat_symbol(repeats);
            let (bits, len) = repeat_codes[symbol - 256];
            out.write(u64::from(bits), len);
            out.write(extra, extra_len);
        }
        i += 1 + repeats;
    }
    out.finish()
}

fn write_chunk(file: &mut Vec<u8>, name: &[u8; 4], content: &[u8]) {
    file.extend_from_slice(name);
    file.extend_from_slice(&(content.len() as u32).to_le_bytes());
    file.extend_from_slice(content);
    if content.len() % 2 == 1 {
        file.push(0);
    }
}

/// Writes a file of pixels of 1 (grey), 2 (grey and alpha), 3 (RGB) or 4 (RGBA) bytes. Returns
/// `None` if one of the sides is not 1 to 16384.
pub(crate) fn encode(
    data: &[u8],
    width: u32,
    height: u32,
    pixel_len: usize,
    icc_profile: &[u8],
    exif: &[u8],
) -> Option<Vec<u8>> {
    if !(1..=16384).contains(&width) || !(1..=16384).contains(&height) {
        return None;
    }
    let pixels = encode_pixels(data, width, height, pixel_len);
    let mut chunks = b"WEBP".to_vec();
    if !icc_profile.is_empty() || !exif.is_empty() {
        let flags = u32::from(!icc_profile.is_empty()) << 5
            | u32::from(pixel_len % 2 == 0) << 4
            | u32::from(!exif.is_empty()) << 3;
        let mut header = flags.to_le_bytes().to_vec();
        header.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
        header.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
        write_chunk(&mut chunks, b"VP8X", header.as_slice());
        if !icc_profile.is_empty() {
            write_chunk(&mut chunks, b"ICCP", icc_profile);
        }
    }
    write_chunk(&mut chunks, b"VP8L", pixels.as_slice());
    if !exif.is_empty() {
        write_chunk(&mut chunks, b"EXIF", exif);
    }
    let mut file = Vec::with_capacity(chunks.len() + 8);
    write_chunk(&mut file, b"RIFF", chunks.as_slice());
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtracts_all_bytes() {
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                let left = u32::from_le_bytes([a, b, 0, 255]);
                let right = u32::from_le_bytes([b, a, a, b]);
                let wanted = [(a, b), (b, a), (0, a), (255u8, b)]
                    .map(|(a, b)| ((256 + u32::from(a) - u32::from(b)) % 256) as u8);
                assert_eq!(subtract(left, right).to_le_bytes(), wanted);
            }
        }
    }
}
