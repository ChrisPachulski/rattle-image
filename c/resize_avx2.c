// The two convolutions of a resize for samples of 8 bits, compiled with -mavx2.
//
// Both make the same bytes as the loops in ../src/resize.rs: 32-bit sums of samples times 16-bit weights,
// which start with half of what the last bit is worth, shifted down and clamped. All is in whole numbers,
// so the order of the sums does not matter.

#if defined(__x86_64__)

#include <immintrin.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

static inline __m256i two_weights(const int16_t *weights) {
  int32_t both;
  memcpy(&both, weights, 4);
  return _mm256_set1_epi32(both);
}

// Makes one row. Each sample is the sum of those below each other in `count` rows, which are `length`
// samples long and start at `src`, times the row's weight.
void rattle_image_resize_columns(const uint8_t *src, size_t length, const int16_t *weights, size_t count,
                        int32_t precision, uint8_t *out) {
  const __m256i start = _mm256_set1_epi32(1 << (precision - 1));
  const __m256i zero = _mm256_setzero_si256();
  const __m128i shift = _mm_cvtsi32_si128(precision);
  size_t x = 0;
  for (; x + 32 <= length; x += 32) {
    __m256i s0 = start, s1 = start, s2 = start, s3 = start;
    const uint8_t *row = src + x;
    for (size_t i = 0; i < count; i += 2, row += 2 * length) {
      __m256i a = _mm256_loadu_si256((const __m256i *)row);
      __m256i b = zero, w;
      if (i + 1 < count) {
        b = _mm256_loadu_si256((const __m256i *)(row + length));
        w = two_weights(weights + i);
      } else {
        w = _mm256_set1_epi32((uint16_t)weights[i]);
      }
      // Within each half of the vectors, the samples stay in order until they are packed again.
      __m256i low = _mm256_unpacklo_epi8(a, b), high = _mm256_unpackhi_epi8(a, b);
      s0 = _mm256_add_epi32(s0, _mm256_madd_epi16(_mm256_unpacklo_epi8(low, zero), w));
      s1 = _mm256_add_epi32(s1, _mm256_madd_epi16(_mm256_unpackhi_epi8(low, zero), w));
      s2 = _mm256_add_epi32(s2, _mm256_madd_epi16(_mm256_unpacklo_epi8(high, zero), w));
      s3 = _mm256_add_epi32(s3, _mm256_madd_epi16(_mm256_unpackhi_epi8(high, zero), w));
    }
    s0 = _mm256_packs_epi32(_mm256_sra_epi32(s0, shift), _mm256_sra_epi32(s1, shift));
    s2 = _mm256_packs_epi32(_mm256_sra_epi32(s2, shift), _mm256_sra_epi32(s3, shift));
    _mm256_storeu_si256((__m256i *)(out + x), _mm256_packus_epi16(s0, s2));
  }
  for (; x < length; x++) {
    uint32_t sum = (uint32_t)1 << (precision - 1);
    for (size_t i = 0; i < count; i++) {
      sum += (uint32_t)((int32_t)src[i * length + x] * weights[i]);
    }
    int32_t value = (int32_t)sum >> precision;
    out[x] = (uint8_t)(value < 0 ? 0 : value > 255 ? 255 : value);
  }
}

// Four pixels. Those with 3 samples are 12 bytes, and there may be nothing to read after them.
static inline __m128i four_pixels(const uint8_t *p, const uint8_t *end, size_t channels) {
  if (channels == 4 || (channels == 3 && end - p >= 16)) {
    return _mm_loadu_si128((const __m128i *)p);
  }
  if (channels == 3) {
    int32_t last;
    memcpy(&last, p + 8, 4);
    return _mm_insert_epi32(_mm_loadl_epi64((const __m128i *)p), last, 2);
  }
  if (channels == 2) {
    return _mm_loadl_epi64((const __m128i *)p);
  }
  int32_t all;
  memcpy(&all, p, 4);
  return _mm_cvtsi32_si128(all);
}

static inline __m256i of_two_rows(const uint8_t *a, const uint8_t *b, const uint8_t *end,
                                  size_t channels) {
  return _mm256_inserti128_si256(_mm256_castsi128_si256(four_pixels(a, end, channels)),
                                 four_pixels(b, end, channels), 1);
}

// Where the samples of the first and second pixel are, as pairs of 16 bits for each channel. For the
// third and fourth pixel these are `2 * channels` further.
static __m256i pairs(size_t channels, size_t first) {
  int8_t at[16];
  memset(at, -1, 16);
  for (size_t c = 0; c < channels; c++) {
    at[4 * c] = (int8_t)(first * channels + c);
    at[4 * c + 2] = (int8_t)((first + 1) * channels + c);
  }
  return _mm256_broadcastsi128_si256(_mm_loadu_si128((const __m128i *)at));
}

static inline __attribute__((always_inline)) void four_rows(
    const uint8_t *const rows[4], const uint8_t *end, uint8_t *const out[4], size_t channels,
    const uint32_t *starts, const uint32_t *groups, const int16_t *weights, size_t width,
    int32_t precision) {
  const __m256i start = _mm256_set1_epi32(1 << (precision - 1));
  const __m128i shift = _mm_cvtsi32_si128(precision);
  const __m256i near = pairs(channels, 0), far = pairs(channels, 2);
  for (size_t x = 0; x < width; x++) {
    size_t at = (size_t)starts[x] * channels;
    __m256i s01 = start, s23 = start;
    for (uint32_t i = 0; i < groups[x]; i++, weights += 4, at += 4 * channels) {
      const __m256i w0 = two_weights(weights), w1 = two_weights(weights + 2);
      const __m256i p01 = of_two_rows(rows[0] + at, rows[1] + at, end, channels);
      const __m256i p23 = of_two_rows(rows[2] + at, rows[3] + at, end, channels);
      s01 = _mm256_add_epi32(s01, _mm256_madd_epi16(_mm256_shuffle_epi8(p01, near), w0));
      s23 = _mm256_add_epi32(s23, _mm256_madd_epi16(_mm256_shuffle_epi8(p23, near), w0));
      s01 = _mm256_add_epi32(s01, _mm256_madd_epi16(_mm256_shuffle_epi8(p01, far), w1));
      s23 = _mm256_add_epi32(s23, _mm256_madd_epi16(_mm256_shuffle_epi8(p23, far), w1));
    }
    __m256i words = _mm256_packs_epi32(_mm256_sra_epi32(s01, shift), _mm256_sra_epi32(s23, shift));
    __m256i bytes = _mm256_packus_epi16(words, words);
    __m128i low = _mm256_castsi256_si128(bytes), high = _mm256_extracti128_si256(bytes, 1);
    const uint32_t made[4] = {
        (uint32_t)_mm_cvtsi128_si32(low),
        (uint32_t)_mm_cvtsi128_si32(high),
        (uint32_t)_mm_extract_epi32(low, 1),
        (uint32_t)_mm_extract_epi32(high, 1),
    };
    for (size_t r = 0; r < 4; r++) {
      if (channels == 4 || (channels == 3 && x + 1 < width)) {
        // The fourth byte of a pixel with three is written again by the next one.
        memcpy(out[r] + x * channels, &made[r], 4);
      } else {
        memcpy(out[r] + x * channels, &made[r], channels);
      }
    }
  }
}

// Resizes up to four rows of `length` samples, which follow each other at `src`, to `width` pixels.
// Pixel `x` is made of `4 * groups[x]` pixels from `starts[x]` on, all of which are in the row. Their
// weights follow each other in `weights`. `available` bytes can be read from `src` on.
void rattle_image_resize_rows(const uint8_t *src, size_t available, size_t length, size_t count,
                     size_t channels, const uint32_t *starts, const uint32_t *groups,
                     const int16_t *weights, size_t width, int32_t precision, uint8_t *out) {
  const uint8_t *rows[4];
  uint8_t *outs[4];
  for (size_t r = 0; r < 4; r++) {
    // If there are fewer than four, the last one is made more than once.
    size_t row = r < count ? r : count - 1;
    rows[r] = src + row * length;
    outs[r] = out + row * width * channels;
  }
  const uint8_t *end = src + available;
  switch (channels) {
    case 1: four_rows(rows, end, outs, 1, starts, groups, weights, width, precision); break;
    case 2: four_rows(rows, end, outs, 2, starts, groups, weights, width, precision); break;
    case 3: four_rows(rows, end, outs, 3, starts, groups, weights, width, precision); break;
    default: four_rows(rows, end, outs, 4, starts, groups, weights, width, precision); break;
  }
}

// Multiplies the first three samples of each pixel with the fourth, as a part of 255.
void rattle_image_times_alpha(const uint8_t *src, size_t pixels, uint8_t *out) {
  const __m256i zero = _mm256_setzero_si256(), half = _mm256_set1_epi16(128);
  const __m256i alphas = _mm256_broadcastsi128_si256(
      _mm_setr_epi8(3, 3, 3, -1, 7, 7, 7, -1, 11, 11, 11, -1, 15, 15, 15, -1));
  const __m256i keep = _mm256_set1_epi32((int32_t)0xff000000);
  size_t x = 0;
  for (; x + 8 <= pixels; x += 8) {
    __m256i p = _mm256_loadu_si256((const __m256i *)(src + 4 * x));
    // The alpha itself is multiplied with 255, which leaves it as it is.
    __m256i a = _mm256_or_si256(_mm256_shuffle_epi8(p, alphas), keep);
    __m256i low = _mm256_mullo_epi16(_mm256_unpacklo_epi8(p, zero), _mm256_unpacklo_epi8(a, zero));
    __m256i high = _mm256_mullo_epi16(_mm256_unpackhi_epi8(p, zero), _mm256_unpackhi_epi8(a, zero));
    low = _mm256_add_epi16(low, half);
    high = _mm256_add_epi16(high, half);
    low = _mm256_srli_epi16(_mm256_add_epi16(low, _mm256_srli_epi16(low, 8)), 8);
    high = _mm256_srli_epi16(_mm256_add_epi16(high, _mm256_srli_epi16(high, 8)), 8);
    _mm256_storeu_si256((__m256i *)(out + 4 * x), _mm256_packus_epi16(low, high));
  }
  for (; x < pixels; x++) {
    uint32_t alpha = src[4 * x + 3];
    for (size_t c = 0; c < 3; c++) {
      uint32_t product = src[4 * x + c] * alpha + 128;
      out[4 * x + c] = (uint8_t)((product + (product >> 8)) >> 8);
    }
    out[4 * x + 3] = (uint8_t)alpha;
  }
}

// The reverse, in place. A pixel without alpha becomes all zeros.
void rattle_image_divide_alpha(uint8_t *image, size_t pixels) {
  int32_t factors[256];
  factors[0] = 0;
  for (int32_t alpha = 1; alpha < 256; alpha++) {
    factors[alpha] = (255 * 512 / alpha + 1) >> 1;
  }
  const __m256i low = _mm256_set1_epi32(255), half = _mm256_set1_epi32(128);
  size_t x = 0;
  for (; x + 8 <= pixels; x += 8) {
    __m256i p = _mm256_loadu_si256((const __m256i *)(image + 4 * x));
    __m256i alpha = _mm256_srli_epi32(p, 24);
    __m256i factor = _mm256_i32gather_epi32(factors, alpha, 4);
    __m256i made = _mm256_slli_epi32(alpha, 24);
    for (int c = 0; c < 24; c += 8) {
      const __m128i shift = _mm_cvtsi32_si128(c);
      __m256i color = _mm256_and_si256(_mm256_srl_epi32(p, shift), low);
      color = _mm256_add_epi32(_mm256_mullo_epi32(color, factor), half);
      color = _mm256_min_epi32(_mm256_srli_epi32(color, 8), low);
      made = _mm256_or_si256(made, _mm256_sll_epi32(color, shift));
    }
    _mm256_storeu_si256((__m256i *)(image + 4 * x), made);
  }
  for (; x < pixels; x++) {
    int32_t factor = factors[image[4 * x + 3]];
    for (size_t c = 0; c < 3; c++) {
      int32_t color = (image[4 * x + c] * factor + 128) >> 8;
      image[4 * x + c] = (uint8_t)(color > 255 ? 255 : color);
    }
  }
}

#endif
