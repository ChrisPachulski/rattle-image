// The checksum of PNG chunks, compiled with -mavx2 and -mpclmul.

#if defined(__x86_64__)

#include <immintrin.h>
#include <stddef.h>
#include <stdint.h>

// Moves the remainder that `x` stands for on by as many bits as `by` is for, and adds `next`.
static inline __m128i fold(__m128i x, __m128i by, __m128i next) {
  __m128i low = _mm_clmulepi64_si128(x, by, 0x00), high = _mm_clmulepi64_si128(x, by, 0x11);
  return _mm_xor_si128(_mm_xor_si128(low, high), next);
}

static inline __m128i load(const uint8_t *p) { return _mm_loadu_si128((const __m128i *)p); }

// Finds 16 bytes that have the same CRC-32, started at 0, as `length` bytes have when it is started at
// `crc`. The length is a multiple of 16 and at least 64.
void rattle_image_crc32_fold(const uint8_t *bytes, size_t length, uint32_t crc, uint8_t *out) {
  // Powers of x modulo the polynomial, with the lowest bit first: for 512 bits, and for 128.
  const __m128i by_64 = _mm_set_epi64x(0x1c6e41596, 0x154442bd4);
  const __m128i by_16 = _mm_set_epi64x(0x0ccaa009e, 0x1751997d0);
  __m128i a = _mm_xor_si128(load(bytes), _mm_cvtsi32_si128((int32_t)crc));
  __m128i b = load(bytes + 16), c = load(bytes + 32), d = load(bytes + 48);
  size_t at = 64;
  for (; at + 64 <= length; at += 64) {
    a = fold(a, by_64, load(bytes + at));
    b = fold(b, by_64, load(bytes + at + 16));
    c = fold(c, by_64, load(bytes + at + 32));
    d = fold(d, by_64, load(bytes + at + 48));
  }
  a = fold(fold(fold(a, by_16, b), by_16, c), by_16, d);
  for (; at < length; at += 16) {
    a = fold(a, by_16, load(bytes + at));
  }
  _mm_storeu_si128((__m128i *)out, a);
}

#endif
