//! The workloads of bench_image, and its decoding of files, for the crates that rattle_image replaces.

#[path = "../../src/files.rs"]
mod files;
#[path = "../../src/pictures.rs"]
mod pictures;
#[path = "../../src/samples.rs"]
mod samples;
#[path = "../../src/tools.rs"]
mod tools;

/// The crate that `files` times.
mod crates {
    pub use rattle_image::ImageReader;
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(2).collect();
    if paths.is_empty() {
        return pictures::run();
    }
    files::run(paths.as_slice());
}
