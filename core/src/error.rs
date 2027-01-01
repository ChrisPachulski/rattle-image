//! Why an image could not be read, turned or written. The texts are those of the image crate.

use std::fmt;
use std::io;

use crate::color::ExtendedColorType;
use crate::format::ImageFormat;

pub type ImageResult<T> = Result<T, ImageError>;

#[derive(Debug)]
pub enum ImageError {
    /// The file is damaged, or not what it says it is.
    Decoding(DecodingError),
    Encoding(EncodingError),
    Parameter(ParameterError),
    /// The image is larger than what was allowed.
    Limits(LimitError),
    /// The file may be fine, but there is no code for it.
    Unsupported(UnsupportedError),
    IoError(io::Error),
}

#[derive(Debug)]
pub struct DecodingError {
    format: ImageFormat,
    message: String,
}

impl DecodingError {
    pub(crate) fn new<E: fmt::Display>(format: ImageFormat, error: E) -> DecodingError {
        DecodingError { format, message: error.to_string() }
    }
}

#[derive(Debug)]
pub struct EncodingError {
    format: ImageFormat,
    message: String,
}

impl EncodingError {
    pub(crate) fn new<E: fmt::Display>(format: ImageFormat, error: E) -> EncodingError {
        EncodingError { format, message: error.to_string() }
    }
}

#[derive(Debug)]
pub struct ParameterError {
    kind: ParameterErrorKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParameterErrorKind {
    DimensionMismatch,
    FailedAlready,
    NoMoreData,
}

impl ParameterError {
    pub fn from_kind(kind: ParameterErrorKind) -> ParameterError {
        ParameterError { kind }
    }

    pub fn kind(&self) -> ParameterErrorKind {
        self.kind.clone()
    }
}

#[derive(Debug)]
pub struct LimitError {
    kind: LimitErrorKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LimitErrorKind {
    DimensionError,
    InsufficientMemory,
}

impl LimitError {
    pub fn from_kind(kind: LimitErrorKind) -> LimitError {
        LimitError { kind }
    }

    pub fn kind(&self) -> LimitErrorKind {
        self.kind.clone()
    }
}

#[derive(Debug)]
pub struct UnsupportedError {
    /// `None` if it is not known.
    format: Option<ImageFormat>,
    kind: UnsupportedErrorKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnsupportedErrorKind {
    Color(ExtendedColorType),
    /// The format itself.
    Format,
    GenericFeature(String),
}

impl UnsupportedError {
    pub(crate) fn new(format: Option<ImageFormat>, kind: UnsupportedErrorKind) -> UnsupportedError {
        UnsupportedError { format, kind }
    }

    pub fn kind(&self) -> UnsupportedErrorKind {
        self.kind.clone()
    }
}

impl ImageError {
    pub(crate) fn out_of_memory() -> ImageError {
        ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory))
    }

    pub(crate) fn unsupported_color(format: ImageFormat, color: ExtendedColorType) -> ImageError {
        let kind = UnsupportedErrorKind::Color(color);
        ImageError::Unsupported(UnsupportedError::new(Some(format), kind))
    }
}

impl From<io::Error> for ImageError {
    fn from(e: io::Error) -> ImageError {
        ImageError::IoError(e)
    }
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::IoError(e) => write!(f, "{}", e),
            ImageError::Decoding(e) => write!(f, "{}", e),
            ImageError::Encoding(e) => write!(f, "{}", e),
            ImageError::Parameter(e) => write!(f, "{}", e),
            ImageError::Limits(e) => write!(f, "{}", e),
            ImageError::Unsupported(e) => write!(f, "{}", e),
        }
    }
}

impl fmt::Display for DecodingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Format error decoding {:?}: {}", self.format, self.message)
    }
}

impl fmt::Display for EncodingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Format error encoding {:?}:\n{}", self.format, self.message)
    }
}

impl fmt::Display for ParameterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.kind {
            ParameterErrorKind::DimensionMismatch => {
                "The Image's dimensions are either too small or too large"
            }
            ParameterErrorKind::FailedAlready => {
                "The end the image stream has been reached due to a previous error"
            }
            ParameterErrorKind::NoMoreData => "The end of the image has been reached",
        })
    }
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.kind {
            LimitErrorKind::InsufficientMemory => "Memory limit exceeded",
            LimitErrorKind::DimensionError => "Image size exceeds limit",
        })
    }
}

impl fmt::Display for UnsupportedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(format) = self.format else {
            return match &self.kind {
                UnsupportedErrorKind::GenericFeature(message) => {
                    write!(f, "The decoder does not support the format feature {}", message)
                }
                _ => f.write_str("The image format could not be determined"),
            };
        };
        match &self.kind {
            UnsupportedErrorKind::Format => {
                write!(f, "The image format {:?} is not supported", format)
            }
            UnsupportedErrorKind::Color(color) => write!(
                f,
                "The encoder or decoder for {:?} does not support the color type `{:?}`",
                format, color
            ),
            UnsupportedErrorKind::GenericFeature(message) => write!(
                f,
                "The decoder for {:?} does not support the format features {}",
                format, message
            ),
        }
    }
}

impl std::error::Error for ImageError {}
impl std::error::Error for DecodingError {}
impl std::error::Error for EncodingError {}
impl std::error::Error for ParameterError {}
impl std::error::Error for LimitError {}
impl std::error::Error for UnsupportedError {}
