// Made by twin/make.py from src/size.rt, which is the one to edit. Nothing is proved of this copy.
//! How much memory an image takes, decided before any is taken.

/// The most bytes that one allocation can have.
const MOST: u128 = 0x7fff_ffff_ffff_ffff;

/// What an image may be. `None` is no limit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds {
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    /// Bytes, of the image and of what its decoder needs besides.
    pub(crate) memory: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Memory,
    Sides,
}

/// The bytes of an image, or `None` if no allocation can have as many.
pub(crate) fn image_len(width: u32, height: u32, pixel: u8) -> Option<usize> {
    let len = width as u128 * height as u128 * pixel as u128;
    if len <= MOST { Some(len as usize) } else { None }
}

/// Whether both sides are within their limits.
pub(crate) fn fits(width: u32, height: u32, bounds: Bounds) -> bool {
    within(width, bounds.width) && within(height, bounds.height)
}

fn within(side: u32, limit: Option<u32>) -> bool {
    match limit {
        Some(most) => side <= most,
        None => true,
    }
}

/// Takes bytes from what may be allocated. `None` if there are fewer.
pub(crate) fn spend(memory: Option<u64>, amount: u64) -> Option<Option<u64>> {
    match memory {
        Some(most) if most < amount => None,
        Some(most) => Some(Some(most - amount)),
        None => Some(None),
    }
}

/// Decides whether an image may be made, and says what is left of the memory after it. Nothing is allocated for its
/// pixels before.
pub(crate) fn admit(width: u32, height: u32, pixel: u8, bounds: Bounds) -> Result<Option<u64>, Refusal> {
    let Some(len) = image_len(width, height, pixel) else {
        return Err(Refusal::Memory);
    };
    let Some(left) = spend(bounds.memory, len as u64) else {
        return Err(Refusal::Memory);
    };
    if !fits(width, height, bounds) {
        return Err(Refusal::Sides);
    }
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_too_large_is_refused() {
        let bounds = Bounds { width: Some(100), height: None, memory: Some(1000) };
        assert_eq!(admit(10, 20, 4, bounds).unwrap(), Some(200));
        assert_eq!(admit(10, 30, 4, bounds).unwrap_err(), Refusal::Memory);
        assert_eq!(admit(101, 1, 1, bounds).unwrap_err(), Refusal::Sides);
        let none = Bounds { width: None, height: None, memory: None };
        assert_eq!(admit(u32::MAX, u32::MAX, 1, none).unwrap_err(), Refusal::Memory);
        assert_eq!(image_len(u32::MAX, 1 << 30, 2), Some((u32::MAX as usize) << 31));
    }
}
