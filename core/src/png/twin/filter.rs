// Made by twin/make.py from src/png/filter.rt, which is the one to edit. Nothing is proved of this copy.
//! Undoing the filters that make rows compress better.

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
}

/// Undoes a filter. `above` is the row before, and what it lacks counts as zeros, so that it is empty for the first
/// row. `size` is how many bytes a pixel has.
pub(super) fn unfilter(filter: Filter, size: usize, above: &[u8], row: &mut [u8]) {
    if size == 0 {
        return;
    }
    if above.len() >= row.len() {
        unfilter_below(filter, size, above, row);
    } else {
        let whole = padded(above, row.len());
        unfilter_below(filter, size, whole.as_slice(), row);
    }
}

/// A row with zeros up to this length.
fn padded(row: &[u8], len: usize) -> Vec<u8> {
    let mut all = Vec::with_capacity(len);
    all.extend_from_slice(row);
    while all.len() < len {
        all.push(0);
    }
    all
}

fn unfilter_below(filter: Filter, size: usize, above: &[u8], row: &mut [u8]) {
    match filter {
        Filter::None => {}
        Filter::Sub => undo_sub(size, row),
        Filter::Up => undo_up(above, row),
        Filter::Average => undo_average(size, above, row),
        Filter::Paeth => undo_paeth(size, above, row),
    }
}

/// Whichever of the three is nearest to `left + above - above_left`. Rows have to be done one byte after the other,
/// so this is in the form that stb_image has, which needs no branches.
#[inline]
pub(super) fn nearest(left: u8, above: u8, above_left: u8) -> u8 {
    let sum = left as u16 + above as u16;
    let triple = above_left as u16 * 3;
    let low = if left < above { left } else { above };
    let high = if left < above { above } else { left };
    let other = if high as u16 + sum <= triple { low } else { above_left };
    if triple <= low as u16 + sum { high } else { other }
}

fn undo_sub(size: usize, row: &mut [u8]) {
    let mut i = size;
    while i < row.len() {
        row[i] = row[i].wrapping_add(row[i - size]);
        i += 1;
    }
}

fn undo_up(above: &[u8], row: &mut [u8]) {
    let mut i = 0;
    while i < row.len() {
        row[i] = row[i].wrapping_add(above[i]);
        i += 1;
    }
}

fn undo_average(size: usize, above: &[u8], row: &mut [u8]) {
    let mut i = 0;
    while i < size && i < row.len() {
        row[i] = row[i].wrapping_add(above[i] / 2);
        i += 1;
    }
    while i < row.len() {
        let sum = row[i - size] as u16 + above[i] as u16;
        row[i] = row[i].wrapping_add((sum / 2) as u8);
        i += 1;
    }
}

fn undo_paeth(size: usize, above: &[u8], row: &mut [u8]) {
    let mut i = 0;
    while i < size && i < row.len() {
        row[i] = row[i].wrapping_add(above[i]);
        i += 1;
    }
    while i < row.len() {
        row[i] = row[i].wrapping_add(nearest(row[i - size], above[i], above[i - size]));
        i += 1;
    }
}
