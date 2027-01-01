//! The inverse transforms of VP8.

/// Undoes the cosine transform of a block of 4x4.
pub(super) fn inverse_cosine(block: &mut [i32]) {
    let mut b = [0i64; 16];
    for (wide, value) in b.iter_mut().zip(block.iter()) {
        *wide = i64::from(*value);
    }
    let by_cosine = |value: i64| value + (value * 20091 >> 16);
    let by_sine = |value: i64| value * 35468 >> 16;
    for i in 0..4usize {
        let (sum, difference) = (b[i] + b[8 + i], b[i] - b[8 + i]);
        let c = by_sine(b[4 + i]) - by_cosine(b[12 + i]);
        let d = by_cosine(b[4 + i]) + by_sine(b[12 + i]);
        b[i] = i64::from((sum + d) as i32);
        b[4 + i] = i64::from((difference + c) as i32);
        b[8 + i] = i64::from((difference - c) as i32);
        b[12 + i] = i64::from((sum - d) as i32);
    }
    for (row, out) in b.chunks_exact(4).zip(block.chunks_exact_mut(4)) {
        let (sum, difference) = (row[0] + row[2], row[0] - row[2]);
        let c = by_sine(row[1]) - by_cosine(row[3]);
        let d = by_cosine(row[1]) + by_sine(row[3]);
        out[0] = (sum + d + 4 >> 3) as i32;
        out[1] = (difference + c + 4 >> 3) as i32;
        out[2] = (difference - c + 4 >> 3) as i32;
        out[3] = (sum - d + 4 >> 3) as i32;
    }
}

/// Undoes the Walsh-Hadamard transform, which codes the averages of 16 blocks.
pub(super) fn inverse_walsh_hadamard(b: &mut [i32; 16]) {
    for i in 0..4usize {
        let (a1, d1) = (b[i] + b[12 + i], b[i] - b[12 + i]);
        let (b1, c1) = (b[4 + i] + b[8 + i], b[4 + i] - b[8 + i]);
        b[i] = a1 + b1;
        b[4 + i] = c1 + d1;
        b[8 + i] = a1 - b1;
        b[12 + i] = d1 - c1;
    }
    for row in b.chunks_exact_mut(4) {
        let (a1, d1) = (row[0] + row[3], row[0] - row[3]);
        let (b1, c1) = (row[1] + row[2], row[1] - row[2]);
        row[0] = a1 + b1 + 3 >> 3;
        row[1] = c1 + d1 + 3 >> 3;
        row[2] = a1 - b1 + 3 >> 3;
        row[3] = d1 - c1 + 3 >> 3;
    }
}
