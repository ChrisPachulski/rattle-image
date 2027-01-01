// The arithmetic of a JPEG decoder, compiled with -mavx2: from coefficients to samples, making halved
// colours as large as the image, and from its three components to pixels.
//
// All of it makes the same numbers as the loops in ../src/jpeg, which say what is computed and why. The
// sums there wrap around in 32 bits if a file is damaged, and so do these.

#if defined(__x86_64__)

#include <immintrin.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

static inline __m256i add(__m256i a, __m256i b) { return _mm256_add_epi32(a, b); }
static inline __m256i sub(__m256i a, __m256i b) { return _mm256_sub_epi32(a, b); }
static inline __m256i times(__m256i a, int32_t b) {
  return _mm256_mullo_epi32(a, _mm256_set1_epi32(b));
}

// One pass of the inverse cosine transform over each column, not shifted down yet: `pass` of idct.rs.
static inline __attribute__((always_inline)) void pass(__m256i s[8], int32_t bias) {
  __m256i p1 = times(add(s[2], s[6]), 2217);
  __m256i t2 = add(p1, times(s[6], -7567));
  __m256i t3 = add(p1, times(s[2], 3135));
  __m256i t0 = add(_mm256_slli_epi32(add(s[0], s[4]), 12), _mm256_set1_epi32(bias));
  __m256i t1 = add(_mm256_slli_epi32(sub(s[0], s[4]), 12), _mm256_set1_epi32(bias));
  const __m256i x0 = add(t0, t3), x3 = sub(t0, t3), x1 = add(t1, t2), x2 = sub(t1, t2);

  __m256i p3 = add(s[7], s[3]), p4 = add(s[5], s[1]);
  const __m256i p5 = times(add(p3, p4), 4816);
  p1 = add(p5, times(add(s[7], s[1]), -3685));
  const __m256i p2 = add(p5, times(add(s[5], s[3]), -10497));
  p3 = times(p3, -8034);
  p4 = times(p4, -1597);
  t3 = add(times(s[1], 6149), add(p1, p4));
  t2 = add(times(s[3], 12586), add(p2, p3));
  t1 = add(times(s[5], 8410), add(p2, p4));
  t0 = add(times(s[7], 1223), add(p1, p3));

  s[0] = add(x0, t3);
  s[1] = add(x1, t2);
  s[2] = add(x2, t1);
  s[3] = add(x3, t0);
  s[4] = sub(x3, t0);
  s[5] = sub(x2, t1);
  s[6] = sub(x1, t2);
  s[7] = sub(x0, t3);
}

static inline __attribute__((always_inline)) void transpose(__m256i s[8]) {
  __m256i two[8], four[8];
  for (int i = 0; i < 4; i++) {
    two[2 * i] = _mm256_unpacklo_epi32(s[2 * i], s[2 * i + 1]);
    two[2 * i + 1] = _mm256_unpackhi_epi32(s[2 * i], s[2 * i + 1]);
  }
  for (int i = 0; i < 8; i += 4) {
    four[i] = _mm256_unpacklo_epi64(two[i], two[i + 2]);
    four[i + 1] = _mm256_unpackhi_epi64(two[i], two[i + 2]);
    four[i + 2] = _mm256_unpacklo_epi64(two[i + 1], two[i + 3]);
    four[i + 3] = _mm256_unpackhi_epi64(two[i + 1], two[i + 3]);
  }
  for (int i = 0; i < 4; i++) {
    s[i] = _mm256_permute2x128_si256(four[i], four[i + 4], 0x20);
    s[i + 4] = _mm256_permute2x128_si256(four[i], four[i + 4], 0x31);
  }
}

// Writes a block's 8 lines of samples, `stride` apart.
static inline __attribute__((always_inline)) void block(__m256i s[8], int is_flat, int may_be_flat,
                                                        int16_t *out, size_t stride) {
  if (may_be_flat) {
    __m256i rest = _mm256_andnot_si256(_mm256_setr_epi32(-1, 0, 0, 0, 0, 0, 0, 0), s[0]);
    for (int i = 1; i < 8; i++) {
      rest = _mm256_or_si256(rest, s[i]);
    }
    is_flat = _mm256_testz_si256(rest, rest);
  }
  if (is_flat) {
    uint32_t dc = (uint32_t)_mm256_cvtsi256_si32(s[0]);
    int32_t sample = (int32_t)(dc + 4 + 1024) >> 3;
    sample = sample < 0 ? 0 : sample > 255 ? 255 : sample;
    for (int i = 0; i < 8; i++) {
      _mm_storeu_si128((__m128i *)(out + i * stride), _mm_set1_epi16((int16_t)sample));
    }
    return;
  }

  pass(s, 512);
  for (int i = 0; i < 8; i++) {
    s[i] = _mm256_srai_epi32(s[i], 10);
  }
  transpose(s);
  pass(s, 512 + 65536 + (128 << 17));
  transpose(s);
  const __m256i most = _mm256_set1_epi16(255), zero = _mm256_setzero_si256();
  for (int i = 0; i < 4; i++) {
    __m256i upper = _mm256_srai_epi32(s[i], 17), lower = _mm256_srai_epi32(s[i + 4], 17);
    __m256i lines = _mm256_packs_epi32(upper, lower);
    lines = _mm256_max_epi16(_mm256_min_epi16(lines, most), zero);
    lines = _mm256_permute4x64_epi64(lines, 0xd8);
    _mm_storeu_si128((__m128i *)(out + i * stride), _mm256_castsi256_si128(lines));
    _mm_storeu_si128((__m128i *)(out + (i + 4) * stride), _mm256_extracti128_si256(lines, 1));
  }
}

// Turns `count` blocks of 64 coefficients into samples. Block `i` goes to `places[i]`. `kinds[i]` is 0 if
// only its first coefficient counts, and 2 if it is to be looked whether that is so.
void rattle_image_jpeg_blocks(const int32_t *coefficients, const uint8_t *kinds, const size_t *places,
                     size_t count, int16_t *out, size_t stride) {
  for (size_t n = 0; n < count; n++, coefficients += 64) {
    __m256i s[8];
    for (int i = 0; i < 8; i++) {
      s[i] = _mm256_loadu_si256((const __m256i *)(coefficients + 8 * i));
    }
    block(s, kinds[n] == 0, kinds[n] == 2, out + places[n], stride);
  }
}

// The same for blocks that are next to each other, whose coefficients have not been multiplied with
// those of `table` yet.
void rattle_image_jpeg_block_row(const int16_t *coefficients, const int32_t *table, size_t count, int16_t *out,
                        size_t stride) {
  for (size_t n = 0; n < count; n++, coefficients += 64) {
    __m256i s[8];
    for (int i = 0; i < 8; i++) {
      __m256i row = _mm256_cvtepi16_epi32(_mm_loadu_si128((const __m128i *)(coefficients + 8 * i)));
      s[i] = _mm256_mullo_epi32(row, _mm256_loadu_si256((const __m256i *)(table + 8 * i)));
    }
    block(s, 0, 1, out + 8 * n, stride);
  }
}

static inline int16_t blend(int16_t near, int16_t far) {
  return (int16_t)((int16_t)(near * 3 + far + 2) >> 2);
}

static inline __m256i blend16(__m256i near, __m256i far) {
  __m256i sum = _mm256_add_epi16(_mm256_add_epi16(near, _mm256_slli_epi16(near, 1)), far);
  return _mm256_srai_epi16(_mm256_add_epi16(sum, _mm256_set1_epi16(2)), 2);
}

// Makes the line between two, near the first.
void rattle_image_jpeg_between(const int16_t *near, const int16_t *far, size_t length, int16_t *out) {
  size_t x = 0;
  for (; x + 16 <= length; x += 16) {
    __m256i a = _mm256_loadu_si256((const __m256i *)(near + x));
    __m256i b = _mm256_loadu_si256((const __m256i *)(far + x));
    _mm256_storeu_si256((__m256i *)(out + x), blend16(a, b));
  }
  for (; x < length; x++) {
    out[x] = blend(near[x], far[x]);
  }
}

// Doubles the length of a line, which is at least 1.
void rattle_image_jpeg_widen(const int16_t *in, size_t length, int16_t *out) {
  out[0] = in[0];
  size_t x = 0;
  for (; x + 17 <= length; x += 16) {
    __m256i left = _mm256_loadu_si256((const __m256i *)(in + x));
    __m256i right = _mm256_loadu_si256((const __m256i *)(in + x + 1));
    __m256i a = blend16(left, right), b = blend16(right, left);
    __m256i low = _mm256_unpacklo_epi16(a, b), high = _mm256_unpackhi_epi16(a, b);
    __m256i *to = (__m256i *)(out + 2 * x + 1);
    _mm256_storeu_si256(to, _mm256_permute2x128_si256(low, high, 0x20));
    _mm256_storeu_si256(to + 1, _mm256_permute2x128_si256(low, high, 0x31));
  }
  for (; x + 1 < length; x++) {
    out[2 * x + 1] = blend(in[x], in[x + 1]);
    out[2 * x + 2] = blend(in[x + 1], in[x]);
  }
  out[2 * length - 1] = in[length - 1];
}

// Sums of 16 pairs of numbers of 16 bits times two weights and of as many times two more, shifted down
// and clamped to 8 bits.
static inline __m128i weigh(__m256i a, __m256i b, int16_t wa, int16_t wb, __m256i c, __m256i d,
                            int16_t wc, int16_t wd) {
  const __m256i first = _mm256_set1_epi32((int32_t)((uint32_t)(uint16_t)wb << 16 | (uint16_t)wa));
  const __m256i last = _mm256_set1_epi32((int32_t)((uint32_t)(uint16_t)wd << 16 | (uint16_t)wc));
  __m256i low = _mm256_add_epi32(_mm256_madd_epi16(_mm256_unpacklo_epi16(a, b), first),
                                 _mm256_madd_epi16(_mm256_unpacklo_epi16(c, d), last));
  __m256i high = _mm256_add_epi32(_mm256_madd_epi16(_mm256_unpackhi_epi16(a, b), first),
                                  _mm256_madd_epi16(_mm256_unpackhi_epi16(c, d), last));
  __m256i words = _mm256_packs_epi32(_mm256_srai_epi32(low, 14), _mm256_srai_epi32(high, 14));
  return _mm_packus_epi16(_mm256_castsi256_si128(words), _mm256_extracti128_si256(words, 1));
}

static inline uint8_t clamp(int32_t value) {
  return (uint8_t)(value < 0 ? 0 : value > 255 ? 255 : value);
}

// Makes RGB of the three components, whose samples are from 0 to 255.
void rattle_image_jpeg_to_rgb(const int16_t *y, const int16_t *cb, const int16_t *cr, size_t count,
                     uint8_t *out) {
  enum { ROUNDING = (1 << 13) - 1 };
  const __m256i middle = _mm256_set1_epi16(128), one = _mm256_set1_epi16(1);
  // Where the 16 values of a colour go in 48 bytes. The other two colours' go one and two further.
  const __m128i r0 = _mm_setr_epi8(0, -1, -1, 1, -1, -1, 2, -1, -1, 3, -1, -1, 4, -1, -1, 5);
  const __m128i r1 = _mm_setr_epi8(-1, -1, 6, -1, -1, 7, -1, -1, 8, -1, -1, 9, -1, -1, 10, -1);
  const __m128i r2 = _mm_setr_epi8(-1, 11, -1, -1, 12, -1, -1, 13, -1, -1, 14, -1, -1, 15, -1, -1);
  const __m128i g0 = _mm_setr_epi8(-1, 0, -1, -1, 1, -1, -1, 2, -1, -1, 3, -1, -1, 4, -1, -1);
  const __m128i g1 = _mm_setr_epi8(5, -1, -1, 6, -1, -1, 7, -1, -1, 8, -1, -1, 9, -1, -1, 10);
  const __m128i g2 = _mm_setr_epi8(-1, -1, 11, -1, -1, 12, -1, -1, 13, -1, -1, 14, -1, -1, 15, -1);
  const __m128i b0 = _mm_setr_epi8(-1, -1, 0, -1, -1, 1, -1, -1, 2, -1, -1, 3, -1, -1, 4, -1);
  const __m128i b1 = _mm_setr_epi8(-1, 5, -1, -1, 6, -1, -1, 7, -1, -1, 8, -1, -1, 9, -1, -1);
  const __m128i b2 = _mm_setr_epi8(10, -1, -1, 11, -1, -1, 12, -1, -1, 13, -1, -1, 14, -1, -1, 15);
  size_t x = 0;
  for (; x + 16 <= count; x += 16, out += 48) {
    __m256i l = _mm256_loadu_si256((const __m256i *)(y + x));
    __m256i u = _mm256_sub_epi16(_mm256_loadu_si256((const __m256i *)(cb + x)), middle);
    __m256i v = _mm256_sub_epi16(_mm256_loadu_si256((const __m256i *)(cr + x)), middle);
    __m128i red = weigh(l, v, 16384, 22970, u, one, 0, ROUNDING);
    __m128i green = weigh(l, v, 16384, -11700, u, one, -5638, ROUNDING);
    __m128i blue = weigh(l, u, 16384, 29032, v, one, 0, ROUNDING);
    __m128i a = _mm_or_si128(_mm_shuffle_epi8(red, r0), _mm_shuffle_epi8(green, g0));
    __m128i b = _mm_or_si128(_mm_shuffle_epi8(red, r1), _mm_shuffle_epi8(green, g1));
    __m128i c = _mm_or_si128(_mm_shuffle_epi8(red, r2), _mm_shuffle_epi8(green, g2));
    _mm_storeu_si128((__m128i *)out, _mm_or_si128(a, _mm_shuffle_epi8(blue, b0)));
    _mm_storeu_si128((__m128i *)(out + 16), _mm_or_si128(b, _mm_shuffle_epi8(blue, b1)));
    _mm_storeu_si128((__m128i *)(out + 32), _mm_or_si128(c, _mm_shuffle_epi8(blue, b2)));
  }
  for (; x < count; x++, out += 3) {
    int32_t l = y[x] * 16384 + ROUNDING, u = cb[x] - 128, v = cr[x] - 128;
    out[0] = clamp((l + v * 22970) >> 14);
    out[1] = clamp((l - v * 11700 - u * 5638) >> 14);
    out[2] = clamp((l + u * 29032) >> 14);
  }
}

#endif
