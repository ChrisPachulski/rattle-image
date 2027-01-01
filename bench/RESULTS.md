# Measurements

Measured on 1 January 2027 on an Intel Core i9-10910 (Linux in a container), with no other build in the container and each
program on one core. Rattle at commit 3237c1496 with `o3 = True`, rustc 1.96.1 with `--release`. Each number is the median of 5 runs.
Less is better.

- **now** is this library, and **before** is its commit d3563b6, each compiled by Rattle and by rustc.
- **originals** are image 0.25.10 with image-webp 0.2.5 and zune-jpeg 0.5.19, fast_image_resize 6.2.0 and webp 0.3.1, by rustc.
  `original/` runs the same workloads on them. All results are the same as here.

Milliseconds, for pictures of 4000x3000 pixels if no size is given:

| | now | now, rustc | before | before, rustc | originals |
|---|---:|---:|---:|---:|---:|
| JPEG: encode | 205 | 304 | 200 | 293 | 331 |
| JPEG: decode | 58.3 | 72.8 | 229 | 51.2 | 36.7 |
| PNG: encode | 110 | 182 | 121 | 178 | 95.9 |
| PNG: decode | 68.3 | 74.3 | 63.4 | 58.8 | 67.1 |
| WebP, lossy: encode (libwebp) | 893 | 834 | 7276 | 837 | 849 |
| WebP, lossy: decode | 289 | 240 | 108 | 96.6 | 206 |
| WebP, lossless, 1000x750: encode | 7.95 | 8.08 | 7.67 | 8.11 | 7.12 |
| WebP, lossless, 1000x750: decode | 16.0 | 14.4 | 11.6 | 13.0 | 11.4 |
| BMP, 1001x749: decode | 0.93 | 1.10 | 1.12 | 1.02 | 1.93 |
| TIFF, CMYK, 1000x750: decode | 1.97 | 3.95 | 1.98 | 3.80 | 6.69 |
| resize to 780x585 or 185x139, mean of the two | 18.1 | 19.7 | 111 | 18.9 | 17.8 |

Microseconds, for small pictures:

| | now | now, rustc | before | before, rustc | originals |
|---|---:|---:|---:|---:|---:|
| JPEG, progressive, 37x29 | 18.3 | 19.8 | 44.8 | 12.0 | 36.1 |
| GIF, 65x40 | 14.4 | 13.5 | 13.8 | 14.8 | 18.5 |
| TIFF, LZW, 37x29 | 30.4 | 34.4 | 29.5 | 36.2 | 28.1 |
| TIFF, floats, 37x29 | 16.9 | 25.5 | 16.4 | 24.6 | 36.5 |
| TIFF, fax, 37x29 | 40.3 | 42.7 | 41.0 | 47.6 | 35.6 |
| resize a row to 92 pixels | 116 | 161 | 162 | 162 | 150 |

Files of 1920x1080 pixels, in milliseconds. Each run gives the median of 11 decodes:

| | now | now, rustc | originals | webp-rattle | GPL ports |
|---|---:|---:|---:|---:|---:|
| poster.png | 13.3 | 17.6 | 11.9 | - | 21.9 |
| poster.jpg | 8.77 | 11.2 | 5.93 | - | 17.5 |
| lossy.webp | 49.4 | 45.8 | 38.1 | 46.7 | 84.5 |
| lossless.webp | 30.0 | 37.5 | 22.8 | 26.8 | 89.9 |

The same picture as a JPEG in four ways, from 5 more runs (`jpeg-1` to `jpeg-5` in runs.txt), in milliseconds:

| | now | now, rustc | originals |
|---|---:|---:|---:|
| baseline, full colour (poster.jpg again) | 8.92 | 11.0 | 5.98 |
| baseline, 4:2:0 | 8.11 | 10.2 | 5.63 |
| progressive, full colour | 15.2 | 19.6 | 14.2 |
| progressive, 4:2:0 | 11.3 | 13.8 | 10.3 |

- **webp-rattle** is [the decoder](https://github.com/autoformalize-everything/webp-rattle) that this library has inside, at 0088b96, called directly.
- **GPL ports** are png-rattle, zune-jpeg-rattle and image-webp-rattle by jiayaoqijia, run as programs. Their source was not read.

What it says:

- **Lossy WebP is slower to decode**: 2.7 times as long as before, and 1.3 to 1.4 times as long as image-webp. The proved decoder has no vectors. Its
  loop filter and its colours take most of the time.
- **Lossless WebP** takes a third longer than image-webp to decode.
- **JPEG** takes 1.4 to 1.6 times as long as zune-jpeg to decode, which has AVX2 code. Large progressive files take about a tenth longer. Before, rustc's build with loops in C was faster than now.
- **PNG** takes up to 12% longer than with the original to decode, and 15% longer to encode.
- Rattle's build is much faster than before at resizing, lossy WebP writing and JPEG decoding. Most of that is a mistake mended: Bazel
  compiled the C without optimization. rustc's build always had it.
- Of the Rattle libraries, this one is the fastest for the PNG and the JPEG. webp-rattle alone is a little faster for WebP, since this library
  first looks through the file and then turns the pixels into its own image.

The 5 runs of a number differ by up to 50%, and by more for BMP and CMYK, so small differences say nothing. All runs are in [runs.txt](runs.txt):
run, program, workload, how often, nanoseconds for all, checksum. To repeat them:

```sh
bazel build //bench:bench_image && taskset -c 3 bazel-bin/bench/bench_image
cd bench && cargo build --release && taskset -c 3 target/release/bench_image             # add: files <path>... for the last table
cd bench/original && cargo build --release && taskset -c 3 target/release/bench_original
```

The four files of the last table are not in this repository. They show a drawn picture of ours, written by image and webp: a PNG, a JPEG of
quality 88, a lossy WebP of quality 80 and a lossless one. The other three JPEG files are by jpeg-encoder 0.7.1, also of quality 88.
