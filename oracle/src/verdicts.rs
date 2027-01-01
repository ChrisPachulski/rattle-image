//! Comparing WebP files that are damaged, of which not every decoder makes the same.

use crate::images::{Outcome, ours, theirs};

/// What became of the files. libwebp, which rattle_image follows, and image-webp can judge damaged pixels differently.
#[derive(Default, Debug)]
pub struct Verdicts {
    same: u64,
    both_refuse: u64,
    only_ours_refuses: u64,
    only_theirs_refuses: u64,
    other_pixels: u64,
    other_header: u64,
    panicked: u64,
    /// Of those on which the two differ and that are no animations: what libwebp itself says.
    as_libwebp: u64,
    unlike_libwebp: u64,
}

/// The pixels that libwebp makes of a picture, without what the header says of its transparency.
fn by_libwebp(bytes: &[u8]) -> Option<Vec<u8>> {
    let image = webp::Decoder::new(bytes).decode()?;
    let size = if image.is_alpha() { 4 } else { 3 };
    Some(image.chunks_exact(size).flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect())
}

fn colors(outcome: &Outcome) -> Option<Vec<u8>> {
    let (about, pixels) = outcome.as_ref().ok()?;
    let size = if about.contains("Rgba8") { 4 } else { 3 };
    Some(pixels.chunks_exact(size).flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect())
}

/// Counts a file, and says whether both gave the same image or none. The texts of two refusals can differ.
pub fn judge(verdicts: &mut Verdicts, bytes: &[u8]) -> bool {
    let (count, agree) = match (ours(bytes), theirs(bytes)) {
        (ours, Some(theirs)) if ours == theirs => (&mut verdicts.same, true),
        (_, None) => (&mut verdicts.panicked, true),
        (Err(_), Some(Err(_))) => (&mut verdicts.both_refuse, true),
        (Err(_), Some(Ok(_))) => (&mut verdicts.only_ours_refuses, false),
        (Ok(_), Some(Err(_))) => (&mut verdicts.only_theirs_refuses, false),
        (Ok(ours), Some(Ok(theirs))) if ours.0 == theirs.0 => (&mut verdicts.other_pixels, false),
        _ => (&mut verdicts.other_header, false),
    };
    *count += 1;
    if !agree && !bytes.windows(4).any(|name| name == b"ANMF") {
        let is_same = colors(&ours(bytes)) == by_libwebp(bytes);
        *(if is_same { &mut verdicts.as_libwebp } else { &mut verdicts.unlike_libwebp }) += 1;
    }
    agree
}
