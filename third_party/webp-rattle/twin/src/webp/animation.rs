// Made by twin/make.py from webp/src/animation.rt, which is the one to edit. Nothing is proved of this copy.
//! `AnimationDecoder`: the frames of a WebP file, one after the other, each as the whole canvas.

use crate::dec_common::VP8StatusCode;
use crate::dec_webp::{webp_get_features, WebPBitstreamFeatures};
use crate::demux::{
    webp_anim_decoder_get_info, webp_anim_decoder_get_next, webp_anim_decoder_has_more_frames, webp_anim_decoder_new, WebPAnimDecoder,
};

use crate::webp::demuxing::check_file;
use crate::webp::{decode_webp, is_ok, refuses, Decoding, Error, Image, Warnings, SIZE_LIMIT};

/// What is the same for all frames.
#[derive(Clone, Copy, Debug)]
pub struct AnimationInfo {
    pub width: usize,
    pub height: usize,
    /// 0 is for ever.
    pub loop_count: u32,
    /// Blue, green, red, alpha, from the low byte to the high one. (The canvas starts transparent, not with this color.)
    pub background: u32,
    pub frame_count: usize,
}

/// The canvas while a frame is shown.
#[derive(Clone, Debug)]
pub struct AnimationFrame {
    pub image: Image,
    /// When the frame ends, in milliseconds from the start of the animation.
    pub timestamp: i32,
}

/// The frames that are still to come.
#[derive(Clone, Debug)]
enum Source<'a> {
    Animation(WebPAnimDecoder<'a>),
    /// A still image, which is one frame.
    Still(&'a [u8]),
    /// There are none.
    Over,
}

/// Decodes the frames of a WebP file. A still image is an animation of one frame.
#[derive(Clone, Debug)]
pub struct AnimationDecoder<'a> {
    source: Source<'a>,
    info: AnimationInfo,
    warnings: Warnings,
}

impl<'a> AnimationDecoder<'a> {
    /// Opens a file. `Strict` refuses one that breaks the specification here, before any image is decoded.
    pub fn new(bytes: &'a [u8], mode: Decoding) -> Result<AnimationDecoder<'a>, Error> {
        if bytes.len() >= SIZE_LIMIT {
            return Err(Error::TooLarge);
        }
        let warnings = check_file(bytes);
        if refuses(mode, &warnings) {
            return Err(Error::NotConforming(warnings));
        }
        let mut features = WebPBitstreamFeatures::new();
        let status = webp_get_features(bytes, &mut features);
        if !is_ok(status) {
            return Err(Error::Decode(status));
        }
        if !features.has_animation {
            let info = AnimationInfo { width: features.width, height: features.height, loop_count: 0, background: 0, frame_count: 1 };
            return Ok(AnimationDecoder { source: Source::Still(bytes), info, warnings });
        }
        match webp_anim_decoder_new(bytes) {
            None => Err(Error::Decode(VP8StatusCode::BitstreamError)),
            Some(dec) => {
                if dec.demux.mem.buf.len() >= SIZE_LIMIT {
                    // (Not reached: it is `bytes`. `next_frame` relies on it.)
                    return Err(Error::Decode(VP8StatusCode::InvalidParam));
                }
                let i = webp_anim_decoder_get_info(&dec);
                let info = AnimationInfo {
                    width: i.canvas_width as usize,
                    height: i.canvas_height as usize,
                    loop_count: i.loop_count,
                    background: i.bgcolor,
                    frame_count: i.frame_count as usize,
                };
                Ok(AnimationDecoder { source: Source::Animation(dec), info, warnings })
            }
        }
    }

    pub fn info(&self) -> AnimationInfo {
        self.info
    }

    /// In which ways the file breaks the specification; empty for `Strict`.
    pub fn warnings(&self) -> Warnings {
        self.warnings
    }

    /// The next frame, or `None` after the last one. After an error there are no more frames.
    pub fn next_frame(&mut self) -> Option<Result<AnimationFrame, Error>> {
        let (result, over) = match &mut self.source {
            Source::Over => {
                return None;
            }
            Source::Still(bytes) => (still_frame(*bytes), true),
            Source::Animation(dec) => {
                if !webp_anim_decoder_has_more_frames(dec) {
                    return None;
                }
                match webp_anim_decoder_get_next(dec) {
                    None => (Err(Error::Decode(VP8StatusCode::BitstreamError)), true),
                    Some(timestamp) => {
                        let image = Image { width: self.info.width, height: self.info.height, rgba: dec.curr_frame.clone() };
                        (Ok(AnimationFrame { image, timestamp }), false)
                    }
                }
            }
        };
        if over {
            self.source = Source::Over;
        }
        Some(result)
    }
}

/// The only frame of a still image. (What is wrong with it was found when it was opened.)
fn still_frame(bytes: &[u8]) -> Result<AnimationFrame, Error> {
    match decode_webp(bytes, Decoding::Lenient) {
        Err(error) => Err(error),
        Ok(decoded) => Ok(AnimationFrame { image: decoded.image, timestamp: 0 }),
    }
}
