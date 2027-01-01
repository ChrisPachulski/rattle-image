//! Fixed workloads over rattle_image. Each prints a line:
//! `<name> <iterations> <total_nanos> <checksum>`.
//!
//! The checksum depends on every result, so two compilers that built this correctly print the same
//! ones. Making the input and mixing the results into the checksum are not timed.

#[cfg(feature = "cargo")]
use rattle_image_link as _;

mod artwork;
mod costs;
mod files;
mod pictures;
mod samples;
mod tools;

/// The crate that `artwork` and `files` time.
mod crates {
    pub use rattle_image::{DynamicImage, Encoder, ImageReader, Resizer};
}

fn main() {
    if let Some(folder) = std::env::args().nth(1) {
        if folder == "files" {
            let paths: Vec<String> = std::env::args().skip(2).collect();
            return files::run(paths.as_slice());
        }
        if folder == "costs" {
            return costs::run(std::env::args().nth(2));
        }
        return artwork::run(folder.as_str());
    }
    pictures::run();
}
