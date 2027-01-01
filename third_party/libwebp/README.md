# libwebp

The library that writes lossy WebP for rattle_image. Its files are not in this repository.

They are the ones in the `vendor/` folder of the published crate libwebp-sys 0.9.6. Both ways of getting
them check the archive's SHA-256, `54cd30df7c7165ce74a456e4ca9732c603e8dc5e60784558c1c6dc047f876733`:

- Bazel downloads the archive, see `MODULE.bazel`, and builds it with `libwebp.BUILD.bazel`.
- For cargo, `link/build.rs` calls `fetch.sh`. Call `./fetch.sh` yourself to have the files here.

Only the encoder and what it needs is compiled: `src/enc`, `src/dsp`, `src/utils` and `sharpyuv`. The
options are those of libwebp-sys on x86-64. They are written twice, in `link/build.rs` and in
`libwebp.BUILD.bazel`; keep the two alike.

libwebp is Copyright (c) 2010, Google Inc. and has a BSD licence, whose text is also in this
repository's `NOTICE`. A program that links it has to pass that text on.
