// Which processor this is. In a file of its own, because the others may only run if it says so.

#include <stdint.h>

// 1 if the processor and the system have AVX2, and the multiplication without carries that has been in
// all processors with it.
int32_t rattle_image_has_avx2(void) {
#if defined(__x86_64__)
  __builtin_cpu_init();
  return __builtin_cpu_supports("avx2") && __builtin_cpu_supports("pclmul");
#else
  return 0;
#endif
}

#if !defined(__x86_64__)
#include <stdlib.h>
// Nothing calls these there, but they are named.
void rattle_image_resize_columns(void) { abort(); }
void rattle_image_resize_rows(void) { abort(); }
void rattle_image_times_alpha(void) { abort(); }
void rattle_image_divide_alpha(void) { abort(); }
void rattle_image_crc32_fold(void) { abort(); }
void rattle_image_jpeg_blocks(void) { abort(); }
void rattle_image_jpeg_block_row(void) { abort(); }
void rattle_image_jpeg_between(void) { abort(); }
void rattle_image_jpeg_widen(void) { abort(); }
void rattle_image_jpeg_to_rgb(void) { abort(); }
#endif
