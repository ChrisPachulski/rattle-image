//! The filters that make rows compress better.

use super::filter::{Filter, nearest};

/// What a row with this filter starts with.
pub(super) fn number(filter: Filter) -> u8 {
    match filter {
        Filter::None => 0,
        Filter::Sub => 1,
        Filter::Up => 2,
        Filter::Average => 3,
        Filter::Paeth => 4,
    }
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
                first[i] = row[i].wrapping_sub(above[i]);
            }
            for ((((out, byte), left), above), above_left) in
                rest.iter_mut().zip(right).zip(left).zip(&above[split..]).zip(above)
            {
                *out = byte.wrapping_sub(nearest(*left, *above, *above_left));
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
    use super::super::filter::unfilter;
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
            assert_eq!(Filter::from_u8(number(filter)), Some(filter));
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
