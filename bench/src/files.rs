//! How long it takes to decode each of some files: the median of eleven times, after one that doesn't count.

use std::time::Instant;

use super::crates::ImageReader;
use super::tools::Checksum;

const TIMES: usize = 11;

pub fn run(paths: &[String]) {
    for path in paths {
        let file = std::fs::read(path.as_str()).expect("reads");
        let mut spent = Vec::new();
        let mut read = Checksum::new();
        for _ in 0..TIMES + 1 {
            let start = Instant::now();
            let reader = ImageReader::new(std::io::Cursor::new(file.as_slice())).with_guessed_format();
            let image = reader.expect("reads").decode().expect("decodes");
            spent.push(start.elapsed().as_micros() as u64);
            read = Checksum::new();
            read.add_bytes(image.into_rgba8().into_raw().as_slice());
        }
        spent.remove(0);
        spent.sort();
        let name = path.rsplit('/').next().unwrap_or("");
        println!("decode:{} 1 {} {:016x}", name, spent[TIMES / 2] * 1000, read.value());
    }
}
