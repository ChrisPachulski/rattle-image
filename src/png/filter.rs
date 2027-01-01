//! The filters that make rows compress better, and undoing them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Filter {
    None,
    Sub,
    Up,
    Average,
    Paeth,
}

impl Filter {
    pub(super) fn from_u8(number: u8) -> Option<Filter> {
        match number {
            0 => Some(Filter::None),
            1 => Some(Filter::Sub),
            2 => Some(Filter::Up),
            3 => Some(Filter::Average),
            4 => Some(Filter::Paeth),
            _ => None,
        }
    }

    pub(super) fn number(self) -> u8 {
        match self {
            Filter::None => 0,
            Filter::Sub => 1,
            Filter::Up => 2,
            Filter::Average => 3,
            Filter::Paeth => 4,
        }
    }
}

/// Undoes a filter. `above` is the row before, or empty for the first one, which is as if that was all
/// zeros. `size` is how many bytes a pixel has, and at least 1.
pub(super) fn unfilter(filter: Filter, size: usize, above: &[u8], row: &mut [u8]) {
    match size {
        1 => unfilter_sized::<1>(filter, above, row),
        2 => unfilter_sized::<2>(filter, above, row),
        3 => unfilter_sized::<3>(filter, above, row),
        4 => unfilter_sized::<4>(filter, above, row),
        6 => unfilter_sized::<6>(filter, above, row),
        _ => unfilter_sized::<8>(filter, above, row),
    }
}

fn unfilter_sized<const SIZE: usize>(filter: Filter, above: &[u8], row: &mut [u8]) {
    let mut left = [0u8; SIZE];
    match filter {
        Filter::None => {}
        Filter::Paeth | Filter::Sub if filter == Filter::Sub || above.is_empty() => {
            for pixel in row.chunks_exact_mut(SIZE) {
                for i in 0..SIZE {
                    pixel[i] = pixel[i].wrapping_add(left[i]);
                    left[i] = pixel[i];
                }
            }
        }
        Filter::Up => {
            for (byte, above) in row.iter_mut().zip(above) {
                *byte = byte.wrapping_add(*above);
            }
        }
        Filter::Average if above.is_empty() => {
            for pixel in row.chunks_exact_mut(SIZE) {
                for i in 0..SIZE {
                    pixel[i] = pixel[i].wrapping_add(left[i] / 2);
                    left[i] = pixel[i];
                }
            }
        }
        Filter::Average => {
            for (pixel, above) in row.chunks_exact_mut(SIZE).zip(above.chunks_exact(SIZE)) {
                for i in 0..SIZE {
                    let average = (u16::from(above[i]) + u16::from(left[i])) / 2;
                    pixel[i] = pixel[i].wrapping_add(average as u8);
                    left[i] = pixel[i];
                }
            }
        }
        _ => {
            let mut left = [0i16; SIZE];
            let mut above_left = [0i16; SIZE];
            for (pixel, above) in row.chunks_exact_mut(SIZE).zip(above.chunks_exact(SIZE)) {
                for i in 0..SIZE {
                    let above = i16::from(above[i]);
                    pixel[i] = pixel[i].wrapping_add(predict(left[i], above, above_left[i]));
                    left[i] = i16::from(pixel[i]);
                    above_left[i] = above;
                }
            }
        }
    }
}

/// Whichever of the three is nearest to `left + above - above_left`, in a form without branches that
/// stb_image has.
fn predict(left: i16, above: i16, above_left: i16) -> u8 {
    let threshold = above_left * 3 - (left + above);
    let low = left.min(above);
    let high = left.max(above);
    let other = if high <= threshold { low } else { above_left };
    (if threshold <= low { high } else { other }) as u8
}

/// Filters a row into `out`. All of them are equally long, and `above` is zeros for the first row.
fn filter_row(filter: Filter, size: usize, above: &[u8], row: &[u8], out: &mut [u8]) {
    let len = row.len();
    let split = size.min(len);
    let (left, right) = (&row[..len - split], &row[split..]);
    let (first, rest) = out.split_at_mut(split);
    match filter {
        Filter::None => {
            first.copy_from_slice(&row[..split]);
            rest.copy_from_slice(right);
        }
        Filter::Sub => {
            first.copy_from_slice(&row[..split]);
            for ((out, byte), left) in rest.iter_mut().zip(right).zip(left) {
                *out = byte.wrapping_sub(*left);
            }
        }
        Filter::Up => {
            for ((out, byte), above) in out.iter_mut().zip(row).zip(above) {
                *out = byte.wrapping_sub(*above);
            }
        }
        Filter::Average => {
            for i in 0..split {
                first[i] = row[i].wrapping_sub(above[i] / 2);
            }
            for (((out, byte), left), above) in
                rest.iter_mut().zip(right).zip(left).zip(&above[split..])
            {
                // This is half the sum of the two, rounded down, so it is at most 255 and never
                // overflows. A test for that would keep the loop from becoming one of vectors.
                *out = byte.wrapping_sub((left & above).wrapping_add((left ^ above) >> 1));
            }
        }
        Filter::Paeth => {
            for i in 0..split {
                first[i] = row[i].wrapping_sub(predict(0, i16::from(above[i]), 0));
            }
            for ((((out, byte), left), above), above_left) in
                rest.iter_mut().zip(right).zip(left).zip(&above[split..]).zip(above)
            {
                let predicted =
                    predict(i16::from(*left), i16::from(*above), i16::from(*above_left));
                *out = byte.wrapping_sub(predicted);
            }
        }
    }
}

/// Filters a row in the way that leaves the smallest numbers.
pub(super) fn filter_best(size: usize, above: &[u8], row: &[u8], out: &mut [u8]) -> Filter {
    let mut best = Filter::None;
    let mut least = u64::MAX;
    for filter in [Filter::Up, Filter::Sub, Filter::Average, Filter::Paeth] {
        filter_row(filter, size, above, row, out);
        let cost: u64 = out.iter().map(|byte| u64::from((*byte as i8).unsigned_abs())).sum();
        if cost <= least {
            least = cost;
            best = filter;
            if cost == 0 {
                return best;
            }
        }
    }
    if best != Filter::Paeth {
        filter_row(best, size, above, row, out);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pair of a byte to the left and one above.
    #[test]
    fn averages_of_all_bytes() {
        let mut above = vec![0u8];
        above.extend(0..=255u8);
        let mut out = [0u8; 257];
        for left in 0..=255u8 {
            filter_row(Filter::Average, 1, &above, &[left; 257], &mut out);
            for (made, up) in out[1..].iter().zip(&above[1..]) {
                let average = (u32::from(left) + u32::from(*up)) / 2;
                assert_eq!(*made, left.wrapping_sub(average as u8));
            }
            unfilter(Filter::Average, 1, &above, &mut out);
            assert_eq!(out, [left; 257]);
        }
    }

    #[test]
    fn filters_can_be_undone() {
        let bytes: Vec<u8> = (0..480u32).map(|i| (i * i / 7 + i * 91) as u8).collect();
        let (above, row) = bytes.split_at(240);
        for filter in [Filter::None, Filter::Sub, Filter::Up, Filter::Average, Filter::Paeth] {
            assert_eq!(Filter::from_u8(filter.number()), Some(filter));
            for size in [1usize, 2, 3, 4, 6, 8] {
                let mut out = vec![0u8; 240];
                filter_row(filter, size, above, row, out.as_mut_slice());
                unfilter(filter, size, above, out.as_mut_slice());
                assert_eq!(out, row);
                let zeros = [0u8; 240];
                filter_row(filter, size, &zeros, row, out.as_mut_slice());
                unfilter(filter, size, &[], out.as_mut_slice());
                assert_eq!(out, row);
            }
        }
    }
}
