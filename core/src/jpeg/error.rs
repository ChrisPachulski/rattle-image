use std::fmt;

/// Why a JPEG could not be decoded. The texts are zune-jpeg's.
#[derive(Debug)]
pub(crate) enum JpegError {
    Format(String),
    FormatStatic(&'static str),
    IllegalMagicBytes(u16),
    HuffmanDecode(String),
    ZeroError,
    DqtError(String),
    SosError(String),
    SofError(String),
    /// The file may be fine, but there is no code for it.
    Unsupported(&'static str),
    ExhaustedData,
    TooSmallOutput(usize, usize),
    /// Fewer bytes were left than were asked for.
    NotEnoughBytes {
        found: usize,
        expected: usize,
    },
}

impl JpegError {
    /// Whether the file stopped too early, and may be fine up to there.
    pub(super) fn is_end_of_data(&self) -> bool {
        matches!(self, JpegError::ExhaustedData | JpegError::NotEnoughBytes { .. })
    }
}

impl fmt::Display for JpegError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JpegError::Format(reason) => write!(f, "{:?}", reason),
            JpegError::FormatStatic(reason) => write!(f, "{:?}", reason),
            JpegError::HuffmanDecode(reason) => {
                write!(f, "Error decoding huffman values: {}", reason)
            }
            JpegError::ZeroError => {
                f.write_str("Image width or height is set to zero, cannot continue")
            }
            JpegError::DqtError(reason) => {
                write!(f, "Error parsing DQT segment. Reason:{}", reason)
            }
            JpegError::SosError(reason) => {
                write!(f, "Error parsing SOS Segment. Reason:{}", reason)
            }
            JpegError::SofError(reason) => {
                write!(f, "Error parsing SOF segment. Reason:{}", reason)
            }
            JpegError::IllegalMagicBytes(bytes) => {
                write!(f, "Error parsing image. Illegal start bytes:{:X}", bytes)
            }
            JpegError::Unsupported(reason) => f.write_str(reason),
            JpegError::ExhaustedData => f.write_str("Exhausted data in the image"),
            JpegError::TooSmallOutput(expected, found) => write!(
                f,
                "Too small output, expected buffer with at least {} bytes but got one with {} bytes",
                expected, found
            ),
            JpegError::NotEnoughBytes { found, expected } => {
                write!(
                    f,
                    "I/O errors Not enough bytes, expected {} but found {}\n",
                    expected, found
                )
            }
        }
    }
}

impl std::error::Error for JpegError {}
