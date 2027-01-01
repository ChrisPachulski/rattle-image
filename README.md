<h1 align="center">rattle_image</h1>

<p align="center"><em>A big picture goes in, and a small one comes out.</em></p>

Decoding, resizing and encoding images in [Rattle](https://github.com/anthropics/rattle) and Rust: a port of the parts that
thumbnail programs call of [image](https://github.com/image-rs/image) 0.25.10,
[fast_image_resize](https://github.com/cykooz/fast_image_resize) 6.1.0 and [webp](https://github.com/jaredforth/webp) 0.3.1,
with the decoders below them, under the same names.

| Format | Reads | Writes |
|---|---|---|
| JPEG | baseline and progressive | baseline |
| PNG | yes | yes |
| WebP | lossy, lossless, first picture of an animation | lossless here, lossy through libwebp |
| GIF | first picture | no |
| BMP, TIFF | yes | no |

## Features

- **Six formats in, three out.** The table says which.
- **Resizing.** `Resizer` has the Lanczos3 filter.
- **The names you know.** `ImageReader`, `DynamicImage`, `Resizer` and `Encoder`, as in the crates it replaces.
- **Checked against the originals.** `oracle/` holds it against those crates.

## Usage

With Bazel, in your `MODULE.bazel`:

```starlark
bazel_dep(name = "rattle")
local_path_override(module_name = "rattle", path = "/path/to/rattle/rattle")

bazel_dep(name = "rattle_image")
local_path_override(module_name = "rattle_image", path = "../rattle-image")

bazel_dep(name = "rattle_flate2")
local_path_override(module_name = "rattle_flate2", path = "../rattle-flate2")
```

and `"@rattle_image//:rattle_image"` in the `deps` of your crate. `rattle` is the `rattle/` folder of a checkout of
[Rattle](https://github.com/anthropics/rattle) whose compiler is built; change its path in this repository's
`MODULE.bazel` too if you build here.

With cargo (Rust 2024 edition; tested with 1.96): `rattle_image = { path = "../rattle-image" }`.

`rattle-flate2` is expected beside this folder, as `../rattle-flate2`, both for Bazel and for cargo. Once it is
published, its URL replaces the local path: `git_override` in `MODULE.bazel`, and `git = "..."` in `Cargo.toml`.

A Rattle program that links this crate needs `cc_deps = []` and `foreign_stack = 1048576`, see `bench/BUILD.bazel`.
A cargo program also depends on the crate in `link/` and says `use rattle_image_link as _;`. That compiles the C below.

```rust
use rattle_image::{DynamicImage, Encoder, ImageReader, Resizer};

let image = ImageReader::new(std::io::Cursor::new(file)).with_guessed_format()?.decode()?;
let mut small = DynamicImage::new(320, 240, image.color());
Resizer::new().resize(&image, &mut small, None)?;
let webp = Encoder::from_rgb(small.into_rgb8().as_raw(), 320, 240).encode_simple(false, 80.0);
```

## How it works

```mermaid
%%{init: {"flowchart": {"defaultRenderer": "elk"}} }%%
flowchart TD
    file[/"image file"/] --> reader["ImageReader: guess the format, decode"]
    reader --> image["DynamicImage"]
    image --> resizer["Resizer: Lanczos3"]
    resizer --> small["DynamicImage in the new size"]
    small --> own[\"PNG, JPEG, lossless WebP: written here"/]
    small --> lossy[\"lossy WebP: Encoder, through libwebp"/]
```

## C code

- **libwebp** writes lossy WebP. It is not in this repository: the build downloads the copy in libwebp-sys 0.9.6 from
  crates.io and checks its SHA-256. See `third_party/libwebp`.
- `c/` has AVX2 versions of a few loops, which run only on processors that have AVX2. The same loops are in Rust.

## What was tested

- 22 unit tests, which pass under rustc (`cargo test`) and under Rattle (`bazel test //:rattle_image_test`).
- 16 tests in `oracle/` against the crates above, all passing: `cd oracle && cargo test --release`.
  They compare pixels and error messages for 60,000 files each of PNG, GIF, BMP and TIFF and 30,000 each of JPEG and WebP,
  and for damaged copies of them; 100,000 resizes; and the bytes that the encoders write. They passed once with the AVX2 loops
  and once with the Rust loops, which the tests use if `RATTLE_IMAGE_NO_AVX2=1` is set.
- `bench/` prints the same 17 checksums when rustc and when Rattle compiled it. No speed is claimed here.

## Proof status

Not proved: built with `proved = False`; no contracts. The crate calls foreign C (libwebp and the AVX2 loops), which
Rattle's proofs do not cover. It declares 21 foreign functions. A proved build stops with
20 errors, one for each of them that it calls; the other is only passed on as a pointer.

## Limits

- Only parts of those crates are here. There is no drawing and no colour management, and `Resizer` has one filter, Lanczos3.
- Resizing equals fast_image_resize's version without SIMD. Its SIMD versions differ from that one in some samples.
- For some files the result is not that of the original crates: this crate returns an error for them.
- x86-64 Linux is the only platform that was tested.

## Credits and licences

This is a port of many people's work. `NOTICE` has all their notices, and has to stay with copies and binaries:

- image, png, image-webp, fdeflate, gif, weezl, tiff, fax, zune-jpeg, zune-core, fast_image_resize and webp, under the MIT
  License.
- **This software is based in part on the work of the Independent JPEG Group.** `src/jpeg/fdct.rs` comes from libjpeg 9a
  and keeps the group's conditions.
- libwebp, under a BSD 3-Clause licence, which image-webp is partly based on and which is linked in.
- Pillow-SIMD, under the MIT-CMU licence, which fast_image_resize is partly based on.
- stb_image, in the public domain, which zune-jpeg took its inverse DCT from.

What was added is under the MIT License in `LICENSE`.
