// Made by twin/make.py. Nothing is proved of this copy.
//! The code of webp-rattle without its proofs, for cargo.
#![forbid(unsafe_code)]
#![allow(dead_code, unused, clippy::all)]

pub mod dec_common;
pub mod dec_vp8;
pub mod dec_vp8l;
pub mod dec_webp;
pub mod demux;
pub mod dsp_dec;
pub mod dsp_lossless;
pub mod dsp_yuv;
pub mod utils_vp8;
pub mod utils_vp8l;
pub mod webp;
