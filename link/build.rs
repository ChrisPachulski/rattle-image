//! Compiles libwebp with the options of libwebp-sys 0.9.6, and rattle_image's own C. BUILD.bazel and
//! third_party/libwebp/libwebp.BUILD.bazel have the same options.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The encoder and what it needs.
const FOLDERS: [&str; 4] = ["src/enc", "src/dsp", "src/utils", "sharpyuv"];

fn main() {
    let home = Path::new("../third_party/libwebp");
    let script = home.join("fetch.sh");
    println!("cargo:rerun-if-changed={}", script.display());
    println!("cargo:rerun-if-changed=build.rs");

    let mut source = home.to_path_buf();
    if !source.join("src").exists() {
        source = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("libwebp");
        let status = Command::new("sh").arg(&script).arg(&source).status();
        assert!(status.is_ok_and(|status| status.success()), "{} failed", script.display());
    }

    let mut build = cc::Build::new();
    build.include(&source).flag("-fvisibility=hidden").warnings(false);
    for option in ["NDEBUG", "_THREAD_SAFE", "WEBP_HAVE_SSE2"] {
        build.define(option, "1");
    }
    for folder in FOLDERS {
        let files = std::fs::read_dir(source.join(folder)).unwrap();
        let mut files: Vec<PathBuf> = files.map(|file| file.unwrap().path()).collect();
        files.sort();
        build.files(files.iter().filter(|file| file.extension().is_some_and(|e| e == "c")));
    }
    // rattle_image's own C goes into the same library. What needs a newer processor is compiled for it, and
    // is only called on one.
    let own = Path::new("../c");
    println!("cargo:rerun-if-changed={}", own.display());
    build.file(own.join("cpu.c"));
    let mut newer = cc::Build::new();
    newer.flag("-fvisibility=hidden");
    for name in ["resize_avx2.c", "jpeg_avx2.c", "crc_avx2.c"] {
        newer.file(own.join(name));
    }
    if std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch == "x86_64") {
        newer.flag("-mavx2").flag("-mpclmul");
    }
    build.objects(newer.compile_intermediates());
    build.compile("rattle_image_webp");
}
