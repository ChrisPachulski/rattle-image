// Made by twin/make.py from dec_webp/src/utils.rt, which is the one to edit. Nothing is proved of this copy.
//! The helpers of `src/utils/utils.h` and `src/utils/utils.c` that the container code uses.

/// `WEBP_MAX_ALLOCABLE_MEMORY` for a 64-bit `size_t`: `1ULL << 34`.
pub const WEBP_MAX_ALLOCABLE_MEMORY: u64 = 17179869184;

/// `GetLE16`: reads 16 bits in little-endian order, at `data[pos..]`. The C returns an `int`,
/// which is never negative.
pub fn get_le16(data: &[u8], pos: usize) -> u32 {
    (data[pos] as u32) | ((data[pos + 1] as u32) << 8)
}

/// `GetLE24`.
pub fn get_le24(data: &[u8], pos: usize) -> u32 {
    get_le16(data, pos) | ((data[pos + 2] as u32) << 16)
}

/// `GetLE32`.
pub fn get_le32(data: &[u8], pos: usize) -> u32 {
    get_le16(data, pos) | (get_le16(data, pos + 2) << 16)
}

/// `!memcmp(data + pos, tag, TAG_SIZE)`: whether the four bytes at `data[pos..]` are `tag`.
pub fn has_tag(data: &[u8], pos: usize, tag: [u8; 4]) -> bool {
    data[pos] == tag[0] && data[pos + 1] == tag[1] && data[pos + 2] == tag[2] && data[pos + 3] == tag[3]
}

/// `CheckSizeOverflow`: `size == (size_t)size`, which always holds when `size_t` has 64 bits.
pub fn check_size_overflow(size: u64) -> bool {
    size == ((size as usize) as u64)
}

/// `CheckSizeArgumentsOverflow` of utils.c: the check that `WebPSafeMalloc(nmemb, size)` and
/// `WebPSafeCalloc(nmemb, size)` make before they allocate. Returns false in case of overflow of
/// `nmemb * size`, or if it is more than `WEBP_MAX_ALLOCABLE_MEMORY`; the C function then gives
/// NULL.
pub fn check_size_arguments_overflow(nmemb: u64, size: usize) -> bool {
    // The C multiplies first, in uint64_t, and looks at the product only after the bound below.
    let total_size = nmemb.wrapping_mul(size as u64);
    if nmemb == 0 {
        return true;
    }
    if (size as u64) > WEBP_MAX_ALLOCABLE_MEMORY / nmemb {
        return false;
    }
    if !check_size_overflow(total_size) {
        return false;
    }
    true
}

/// `CheckStride`, for a stride that is not negative (flipping is not ported).
pub fn check_stride(stride: usize, step: usize, width: usize) -> bool {
    if width == 0 || step == 0 {
        return false;
    }
    let min_stride = (step as u64) * (width as u64);
    let abs_stride = stride as u64;
    abs_stride >= min_stride
}
