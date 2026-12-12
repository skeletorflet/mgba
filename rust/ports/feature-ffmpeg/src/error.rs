//! Errors returned by the encoder, decoder and scaler.
//!
//! The C API reports most failures as a `bool` and leaves the underlying FFmpeg error
//! code implicit. The port returns this enum instead so callers can tell an unavailable
//! codec from an I/O failure, while [`Error::Ffmpeg`] keeps the exact library error code
//! and message.

use std::ffi::{CStr, c_char};
use std::fmt;

use ffmpeg_sys_next as ffi;

/// Result alias used throughout the crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Anything that can go wrong while configuring or driving FFmpeg.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// An FFmpeg entry point returned a negative `AVERROR` code.
    Ffmpeg {
        /// Name of the entry point that failed.
        function: &'static str,
        /// The `AVERROR` code.
        code: i32,
    },
    /// `avcodec_find_encoder_by_name` did not find the requested encoder.
    CodecNotFound(String),
    /// `av_guess_format` did not recognise the requested container.
    ContainerNotFound(String),
    /// The codec supports none of the pixel formats the C implementation understands.
    UnsupportedPixelFormat(String),
    /// The codec supports none of the sample formats the C implementation understands.
    UnsupportedSampleFormat(String),
    /// An audio format with a zero sample rate or channel count, or an unusable sample
    /// format.
    InvalidAudioFormat {
        /// Requested sample rate.
        sample_rate: u32,
        /// Requested channel count.
        channels: u32,
    },
    /// Interleaved audio must hold complete stereo pairs.
    InvalidAudioBuffer {
        /// Number of samples supplied (must be even).
        length: usize,
    },
    /// An option required by the ported C logic is not exposed by the codec.
    UnsupportedOption {
        /// Codec name.
        codec: String,
        /// Option that is missing.
        option: &'static str,
    },
    /// `open` was called while the encoder already owns an output context.
    AlreadyOpen,
    /// A frame was submitted before `open`, or after `close`.
    NotOpen,
    /// The input has neither a decodable audio nor a video stream.
    NoStreams,
    /// Neither an audio nor a video encoder is configured.
    NoCodec,
    /// A width or height was zero.
    InvalidDimensions {
        /// Supplied width.
        width: u32,
        /// Supplied height.
        height: u32,
    },
    /// An input frame rate had a zero numerator or denominator.
    InvalidFrameRate,
    /// The stored frame-skip divisor was zero.
    InvalidFrameskip,
    /// A stride is smaller than one packed row.
    InvalidStride {
        /// Supplied stride.
        stride: usize,
        /// Smallest valid stride for the given width and format.
        minimum: usize,
    },
    /// A pixel buffer cannot hold the requested image.
    BufferTooSmall {
        /// Bytes required for the last row plus stride.
        required: usize,
        /// Bytes supplied.
        actual: usize,
    },
    /// The decoder has not produced a frame yet.
    NoFrame,
    /// A frame's size or pixel format does not match the scaler it was handed to.
    FrameMismatch,
    /// FFmpeg returned a null pointer where one was required.
    NullPointer(&'static str),
    /// The path is not valid UTF-8 and cannot be handed to FFmpeg.
    InvalidPath,
}

impl Error {
    /// Wraps a raw FFmpeg error code.
    pub(crate) fn code(function: &'static str, code: i32) -> Self {
        Self::Ffmpeg { function, code }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ffmpeg { function, code } => {
                write!(f, "{function}: {} ({code})", av_error_string(*code))
            }
            Self::CodecNotFound(name) => write!(f, "codec {name:?} is not available"),
            Self::ContainerNotFound(name) => write!(f, "container {name:?} is not available"),
            Self::UnsupportedPixelFormat(name) => {
                write!(f, "encoder {name:?} supports no supported pixel format")
            }
            Self::UnsupportedOption { codec, option } => {
                write!(
                    f,
                    "encoder {codec:?} does not support the {option:?} option"
                )
            }
            Self::AlreadyOpen => f.write_str("encoder is already open"),
            Self::NotOpen => f.write_str("encoder is not open"),
            Self::UnsupportedSampleFormat(name) => {
                write!(f, "codec {name:?} supports no supported sample format")
            }
            Self::InvalidAudioFormat {
                sample_rate,
                channels,
            } => write!(f, "invalid audio format {sample_rate} Hz, {channels} channels"),
            Self::InvalidAudioBuffer { length } => write!(
                f,
                "interleaved audio buffer holds {length} samples, which is not a whole \
                 number of stereo pairs"
            ),
            Self::NoStreams => f.write_str("input has no audio or video stream"),
            Self::NoCodec => f.write_str("no audio or video codec is configured"),
            Self::InvalidDimensions { width, height } => {
                write!(f, "invalid dimensions {width}x{height}")
            }
            Self::InvalidFrameRate => {
                f.write_str("frame rate numerator and denominator must be non-zero")
            }
            Self::InvalidFrameskip => f.write_str("frame skip divisor must be non-zero"),
            Self::InvalidStride { stride, minimum } => {
                write!(
                    f,
                    "stride {stride} is smaller than one row ({minimum} bytes)"
                )
            }
            Self::BufferTooSmall { required, actual } => {
                write!(f, "buffer holds {actual} bytes, {required} required")
            }
            Self::NoFrame => f.write_str("no decoded frame is available"),
            Self::FrameMismatch => {
                f.write_str("frame size or pixel format does not match the scaler")
            }
            Self::NullPointer(what) => write!(f, "{what} is null"),
            Self::InvalidPath => f.write_str("path is not valid UTF-8"),
        }
    }
}

impl std::error::Error for Error {}

fn av_error_string(code: i32) -> String {
    let mut buffer = [0 as c_char; 64];
    // SAFETY: `buffer` is valid writable storage of the supplied length.
    let result = unsafe { ffi::av_strerror(code, buffer.as_mut_ptr(), buffer.len()) };
    if result < 0 {
        return format!("error {code}");
    }
    // SAFETY: av_strerror NUL-terminates the buffer on success.
    unsafe { CStr::from_ptr(buffer.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}
