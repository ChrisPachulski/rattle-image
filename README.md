<h1 align="center">rattle_image</h1>

<p align="center"><em>A big picture goes in, and a small one comes out.</em></p>

Decoding, resizing and encoding images in [Rattle](https://github.com/anthropics/rattle) and Rust: a port of the parts that
thumbnail programs call of [image](https://github.com/image-rs/image) 0.25.10,
[fast_image_resize](https://github.com/cykooz/fast_image_resize) 6.2.0 and [webp](https://github.com/jaredforth/webp) 0.3.1,
with the decoders below them, under the same names. No C reads your files: all decoders are memory-safe by proof.

| Format | Reads | Writes |
|---|---|---|
| JPEG | baseline, progressive and lossless | baseline |
| PNG | yes | yes |
| WebP | lossy, lossless, first picture of an animation | lossless here, lossy through libwebp |
| GIF | first picture | no |
| BMP, TIFF | yes | no |

```rust
use rattle_image::{DynamicImage, Encoder, ImageReader, Resizer};

let image = ImageReader::new(std::io::Cursor::new(file)).with_guessed_format()?.decode()?;
let mut small = DynamicImage::new(320, 240, image.color());
Resizer::new().resize(&image, &mut small, None)?;
let webp = Encoder::from_rgb(small.into_rgb8().as_raw(), 320, 240).encode_simple(false, 80.0);
```

## Quick start

It is for x86-64 Linux, like Rattle itself. In your `MODULE.bazel`:

```starlark
bazel_dep(name = "rattle")
local_path_override(module_name = "rattle", path = "/path/to/rattle/rattle")

bazel_dep(name = "rattle_image")
git_override(
    module_name = "rattle_image",
    remote = "https://github.com/ChrisPachulski/rattle-image.git",
    branch = "main",  # or pin it: commit = "..."
)

bazel_dep(name = "rattle_flate2")
git_override(
    module_name = "rattle_flate2",
    remote = "https://github.com/ChrisPachulski/rattle-flate2.git",
    branch = "main",
)
```

and `"@rattle_image//:rattle_image"` among the `deps` of your crate. `rattle` is the `rattle/` folder of a checkout of Rattle
whose compiler is built; change its path in this repository's `MODULE.bazel` too if you build here. Your program's rule needs
`cc_deps = []` and `foreign_stack = 1048576`, see `bench/BUILD.bazel`.

If you only read pictures, or write PNG, JPEG and lossless WebP, depend on `"@rattle_image//core:rattle_image_core"` instead. It has
the same names without `Resizer` and `Encoder`, and no C.

With cargo (Rust 2024 edition; tested with 1.96), clone this repository and
[rattle-flate2](https://github.com/ChrisPachulski/rattle-flate2) into the same folder, and write
`rattle_image = { path = "../rattle-image" }`. A program that resizes or writes lossy WebP also depends on the crate in `link/` and says
`use rattle_image_link as _;`, which compiles the C.

## How it works

```mermaid
%%{init: {"flowchart": {"defaultRenderer": "elk"}} }%%
flowchart TD
    file[/"image file"/] --> reader["core: ImageReader guesses the format"]
    reader --> size["core: size and limits, before memory is taken"]
    size --> decode["core: the decoder of the format"]
    decode --> image["DynamicImage"]
    image --> resizer["Resizer: Lanczos3"]
    resizer --> small["DynamicImage in the new size"]
    small --> own[\"PNG, JPEG, lossless WebP: written by core"/]
    small --> lossy[\"lossy WebP: Encoder, through libwebp"/]
```

## Proof status

**`core/`: no undefined behaviour, and contracts on some parts.** It reads all formats and writes all but lossy WebP. Building
`//core:rattle_image_core` checks the proofs, with Rattle at commit `3237c1496`. It adds no axioms and leaves nothing unproved.

- **WebP pixels: proved to be right.** They come from [webp-rattle](https://github.com/autoformalize-everything/webp-rattle), which
  is in `third_party/webp-rattle` with its proofs. Its theorems say that a file that its specification decodes gets exactly the
  specification's size and pixels, under conditions on the file, and that no call panics on any data.
  [PROOFS-STATUS.md](third_party/webp-rattle/PROOFS-STATUS.md) lists them. Our code around it, which finds the chunks of a file and
  places the first frame of an animation, has no contracts.
- **Sizes and limits.** `ImageReader::decode` asks `admit` before it takes memory for the pixels:

  ```
  pub(crate) fn admit(width: u32, height: u32, pixel: u8, bounds: Bounds) -> Result<Option<u64>, Refusal>
      ensures admitted { (left : Option ℕ) → result ≡ Ok left → twin.IsWithin width height pixel bounds left }
      ensures refused { (why : types.size-Refusal) → result ≡ Err why → twin.IsBeyond width height pixel bounds why }
  ```

  `IsWithin` says that the image's bytes fit one allocation, that they and what is left make up the memory limit, and that both sides are
  within theirs. `IsBeyond` says which limit was passed. The definitions are in `core/specs/Sizes.antt`.
- **PNG filters.** All five are undone as section 9 of the PNG specification defines them:

  ```
  pub(super) fn unfilter(filter: Filter, size: usize, above: &[u8], row: &mut [u8])
      ensures { 1 ≤ size → twin.Undone filter size above.now row.old row.new }
  ```

- **PNG and TIFF data** are inflated, and their checksums made, by [rattle-flate2](https://github.com/ChrisPachulski/rattle-flate2), which
  has contracts of its own.

These functions are also `#[total]`: they end and don't panic.

**What that leaves to tests:** that the decoders of JPEG, GIF, BMP and TIFF, the rest of PNG, and all encoders give the right bytes; that
they don't panic; and that each of their smaller allocations is bounded. They are safe Rust (`#![forbid(unsafe_code)]`).

**`src/`: not proved.** Resizing and lossy WebP encoding call C, and a proof would need an axiom for each C function. It is built with
`proved = False`, so not even memory safety is proved there.

With cargo you get the same code without the proofs: `twin` folders have the proved files as plain Rust, written by `make.py`.

## C code

None of it sees a file that you read.

- **libwebp** writes lossy WebP. It is not in this repository: the build downloads the copy in libwebp-sys 0.9.6 from
  crates.io and checks its SHA-256. See `third_party/libwebp`.
- `c/resize_avx2.c` has AVX2 versions of the loops of the resizer, for processors that have it. The same loops are in Rust.

## Tests

- 23 unit tests, which pass under rustc (`cargo test`, also in `core/`) and under Rattle
  (`bazel test //:rattle_image_test //core:rattle_image_core_test`).
- 19 tests in `oracle/` against the newest versions of the original crates: image 0.25.10 with png 0.18.1, image-webp 0.2.5,
  zune-jpeg 0.5.19, gif 0.14.2 and tiff 0.11.3, fast_image_resize 6.2.0 and webp 0.3.1. All pass: `cd oracle && cargo test --release`.
  - 60,000 files each of PNG, GIF, BMP and TIFF, 90,000 of JPEG, and damaged copies of them, give the same pixels or the same error
    message. So do all 487,322 ways to cut off the end of 300 JPEG files. Where an original panics, as tiff does on 1,506 of the
    60,000, this crate returns an error.
  - 30,000 WebP files that are whole: 29,823 are the same and both refuse 49. This crate refuses 19 more, with a frame of another size than
    its header says. On 109 image-webp panics.
  - WebP files that are damaged are only compared by verdict, since libwebp, which this crate follows, and image-webp differ there: of 90,000,
    88,568 are the same or refused by both, and 1,214 are not. On the other 218 image-webp panics.
  - 100,000 resizes, and the bytes that all encoders write, are the same.
  - The tests that decode and encode also passed with checks for overflow on, which plain arithmetic always has under Rattle. The
    resizer's passed again without AVX2 (`RATTLE_IMAGE_NO_AVX2=1`).
- These tests run the code that cargo builds. For Rattle's own JPEG loops (`core/src/jpeg/vectors.rs`), 6,464 more JPEG files, whole and
  damaged, gave the same checksums as the image crate.
- `bench/` prints the same 17 checksums when rustc or Rattle compiled it, and for the original crates.

## Speed

Milliseconds for a file of 1920x1080 pixels, built by Rattle, against the original crates built by rustc:

| | rattle_image | originals |
|---|---:|---:|
| decode PNG | 13.3 | 11.9 |
| decode JPEG | 8.77 | 5.93 |
| decode lossy WebP | 49.4 | 38.1 |
| decode lossless WebP | 30.0 | 22.8 |

The image crate is about 1.5 times as fast as this one on baseline JPEG files, with full or halved colour (4:4:4 and 4:2:0), and about 1.1 times
on progressive ones. Resizing and writing lossy WebP take about as long as with the originals. Lossy WebP takes 2.7 times as long to decode as in the version before
the proved decoder. [bench/RESULTS.md](bench/RESULTS.md) has all numbers.

## Limits

- Only parts of those crates are here. There is no drawing and no colour management, and `Resizer` has one filter, Lanczos3.
- Resizing equals fast_image_resize's version without SIMD. Its SIMD versions differ from that one in some samples.
- For some WebP files the result is not that of the original crates, see Tests: this crate refuses them, or gives the pixels that libwebp
  does.
- JPEG with arithmetic coding or 12 bits for a sample is refused, as by the image crate.
- x86-64 Linux is the only platform that was tested.

## Credits and licences

This is a port of many people's work. `NOTICE` has all their notices, and has to stay with copies and binaries:

- image, png, image-webp, fdeflate, gif, weezl, tiff, fax, zune-jpeg, zune-core, fast_image_resize and webp, under the MIT
  License.
- webp-rattle by Igor Malovitsa, a port of libwebp's decoder with its proofs, under libwebp's BSD 3-Clause licence. `third_party/webp-rattle`
  has its `LICENSE` and libwebp's `PATENTS`.
- **This software is based in part on the work of the Independent JPEG Group.** `core/src/jpeg/fdct.rs` comes from libjpeg 9a,
  and the inverse DCT, upsampling, smoothing and colour rounding of the JPEG decoder follow libjpeg by way of zune-jpeg. The group's
  conditions are in `NOTICE` and go for these files.
- libwebp, under the same BSD 3-Clause licence, which is linked in to write lossy WebP.
- Pillow-SIMD, under the MIT-CMU licence, which fast_image_resize is partly based on.
- stb_image, in the public domain, which zune-jpeg took its fast decoding of AC coefficients from.

What was added is under the MIT License in `LICENSE`.
