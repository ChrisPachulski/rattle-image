// Which processor this is. In a file of its own, because the others may only run if it says so.

#include <stdint.h>

// 1 if the processor and the system have AVX2.
int32_t rattle_image_has_avx2(void) {
#if defined(__x86_64__)
  __builtin_cpu_init();
  return __builtin_cpu_supports("avx2") != 0;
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
#endif
