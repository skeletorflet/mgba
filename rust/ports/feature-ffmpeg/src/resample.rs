//! Port of the swresample usage in `ffmpeg-encoder.c` (`_ffmpegOpenResampleContext`).
//!
//! The C encoder opens a `SwrContext` that converts the mGBA audio callback's
//! interleaved 16-bit stereo samples to the encoder's negotiated sample format and
//! rate. [`Resampler`] exposes that context (rate, channel-layout and sample-format
//! conversion) for reuse, and [`resample`] is the one-shot equivalent that builds and
//! frees a context per call, mirroring [`crate::scale`].
//!
//! Input and output are described by [`AudioFormat`], a rate plus a channel count and
//! an FFmpeg [`AVSampleFormat`]. Channel layouts are the FFmpeg defaults for the
//! requested channel count (`av_channel_layout_default`), so stereo uses
//! `AV_CHANNEL_LAYOUT_STEREO` exactly like the C code.
//!
//! Packed formats keep every channel interleaved in a single plane; planar formats
//! keep one plane per channel. [`Resampler::convert_to_frame`] writes the converted
//! samples straight into an `AVFrame`'s planes and [`Resampler::convert_frame_to`]
//! reads a decoded frame's planes, which covers the encoder and decoder directions
//! without intermediate copies.

use std::ptr;

use ffmpeg_sys_next as ffi;
use ffmpeg_sys_next::{AVFrame, AVSampleFormat};

use crate::error::{Error, Result};

/// Description of one side of a resampling operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    /// Samples per second per channel.
    pub sample_rate: u32,
    /// Number of channels (interleaved samples per frame for packed formats).
    pub channels: u32,
    /// FFmpeg sample format.
    pub format: AVSampleFormat,
}

impl AudioFormat {
    /// Builds a format description.
    #[must_use]
    pub const fn new(sample_rate: u32, channels: u32, format: AVSampleFormat) -> Self {
        Self {
            sample_rate,
            channels,
            format,
        }
    }

    /// Bytes in one sample of one channel, or `None` when the format is unknown.
    #[must_use]
    pub fn bytes_per_sample(self) -> Option<usize> {
        let bytes = usize::try_from(unsafe { ffi::av_get_bytes_per_sample(self.format) }).ok()?;
        (bytes > 0).then_some(bytes)
    }

    /// Whether the format stores one plane per channel.
    #[must_use]
    pub fn is_planar(self) -> bool {
        unsafe { ffi::av_sample_fmt_is_planar(self.format) != 0 }
    }

    /// Bytes needed for `samples` samples per channel.
    #[must_use]
    pub fn bytes_for(self, samples: usize) -> Option<usize> {
        samples
            .checked_mul(usize::try_from(self.channels).ok()?)?
            .checked_mul(self.bytes_per_sample()?)
    }

    /// Name of the sample format, for error messages.
    #[must_use]
    pub fn format_name(self) -> &'static str {
        // SAFETY: av_get_sample_fmt_name returns static storage or null.
        let name = unsafe { ffi::av_get_sample_fmt_name(self.format) };
        if name.is_null() {
            return "none";
        }
        // SAFETY: the name is a NUL-terminated static string.
        unsafe { std::ffi::CStr::from_ptr(name) }.to_str().unwrap_or("none")
    }

    fn validate(self) -> Result<()> {
        if self.sample_rate == 0 || self.channels == 0 {
            return Err(Error::InvalidAudioFormat {
                sample_rate: self.sample_rate,
                channels: self.channels,
            });
        }
        if self.bytes_per_sample().is_none() {
            return Err(Error::UnsupportedSampleFormat(self.format_name().into()));
        }
        Ok(())
    }
}

/// A reusable `SwrContext`.
pub struct Resampler {
    context: *mut ffi::SwrContext,
    input: AudioFormat,
    output: AudioFormat,
}

// SAFETY: the context is owned by this resampler and access is exclusive; moving it to
// another thread does not duplicate ownership.
unsafe impl Send for Resampler {}

impl Resampler {
    /// Creates a resampler between two audio formats.
    ///
    /// This is the safe equivalent of the C `_ffmpegOpenResampleContext`:
    /// `swr_alloc_set_opts2` followed by `swr_init`, with `AV_CHANNEL_LAYOUT_STEREO` for
    /// two-channel layouts.
    pub fn new(input: AudioFormat, output: AudioFormat) -> Result<Self> {
        input.validate()?;
        output.validate()?;
        let mut input_layout = default_layout(input.channels)?;
        let mut output_layout = default_layout(output.channels)?;
        let mut context: *mut ffi::SwrContext = ptr::null_mut();
        // SAFETY: both layouts are initialized; swr_alloc_set_opts2 copies them.
        let result = unsafe {
            ffi::swr_alloc_set_opts2(
                &mut context,
                &output_layout,
                output.format,
                i32::try_from(output.sample_rate).map_err(|_| Error::InvalidAudioFormat {
                    sample_rate: output.sample_rate,
                    channels: output.channels,
                })?,
                &input_layout,
                input.format,
                i32::try_from(input.sample_rate).map_err(|_| Error::InvalidAudioFormat {
                    sample_rate: input.sample_rate,
                    channels: input.channels,
                })?,
                0,
                ptr::null_mut(),
            )
        };
        // SAFETY: the layouts were initialized above and are not used again.
        unsafe {
            ffi::av_channel_layout_uninit(&mut input_layout);
            ffi::av_channel_layout_uninit(&mut output_layout);
        }
        if result < 0 {
            // SAFETY: `context` is null or owned here.
            let mut context = context;
            unsafe { ffi::swr_free(&mut context) };
            return Err(Error::code("swr_alloc_set_opts2", result));
        }
        if context.is_null() {
            return Err(Error::NullPointer("SwrContext"));
        }
        // SAFETY: `context` was just allocated.
        let result = unsafe { ffi::swr_init(context) };
        if result < 0 {
            // SAFETY: `context` is owned here.
            let mut context = context;
            unsafe { ffi::swr_free(&mut context) };
            return Err(Error::code("swr_init", result));
        }
        Ok(Self {
            context,
            input,
            output,
        })
    }

    /// The input format this resampler was built for.
    #[must_use]
    pub fn input_format(&self) -> AudioFormat {
        self.input
    }

    /// The output format this resampler was built for.
    #[must_use]
    pub fn output_format(&self) -> AudioFormat {
        self.output
    }

    /// Whether this resampler already describes the given conversion.
    #[must_use]
    pub fn matches(&self, input: AudioFormat, output: AudioFormat) -> bool {
        self.input == input && self.output == output
    }

    /// `swr_get_delay` in `base` units.
    #[must_use]
    pub fn delay(&self, base: u32) -> i64 {
        // SAFETY: the context is initialized and owned by this resampler.
        unsafe { ffi::swr_get_delay(self.context, i64::from(base)) }
    }

    /// Upper bound on the number of output samples `input_samples` produce.
    ///
    /// This is `swr_get_out_samples`; the C encoder compares it with the encoder
    /// frame size before converting.
    pub fn out_samples(&self, input_samples: usize) -> Result<usize> {
        let samples =
            i32::try_from(input_samples).map_err(|_| Error::InvalidAudioFormat {
                sample_rate: self.input.sample_rate,
                channels: self.input.channels,
            })?;
        // SAFETY: the context is initialized and owned by this resampler.
        let result = unsafe { ffi::swr_get_out_samples(self.context, samples) };
        if result < 0 {
            return Err(Error::code("swr_get_out_samples", result));
        }
        Ok(result as usize)
    }

    /// Converts packed input samples into an `AVFrame`'s output planes.
    ///
    /// # Safety
    ///
    /// `frame` must be a live `AVFrame` allocated for [`Self::output_format`]'s format,
    /// channel count and at least `frame.nb_samples` samples per channel.
    ///
    /// `input` holds `input_samples` samples per channel in [`Self::input_format`]'s
    /// packed format; `frame` must be allocated with [`Self::output_format`]'s format,
    /// channel count and a capacity of at least `frame.nb_samples` samples per channel.
    /// Returns the number of samples per channel written.
    pub unsafe fn convert_to_frame(
        &mut self,
        input: &[u8],
        input_samples: usize,
        frame: *mut AVFrame,
    ) -> Result<usize> {
        if frame.is_null() {
            return Err(Error::NullPointer("AVFrame"));
        }
        if self.input.is_planar() {
            return Err(Error::UnsupportedSampleFormat(format!(
                "{} is planar",
                self.input.format_name()
            )));
        }
        check_samples(input, self.input, input_samples)?;
        // SAFETY: `frame` is live and allocated with the output format.
        let capacity = unsafe { (*frame).nb_samples };
        if capacity <= 0 {
            return Err(Error::BufferTooSmall {
                required: 1,
                actual: 0,
            });
        }
        let input_planes = [input.as_ptr()];
        // SAFETY: the frame is live and its data planes are allocated for at least
        // `nb_samples` samples; the input was bounds-checked above.
        let result = unsafe {
            ffi::swr_convert(
                self.context,
                (*frame).data.as_ptr(),
                capacity,
                input_planes.as_ptr(),
                i32::try_from(input_samples).unwrap_or(i32::MAX),
            )
        };
        check_converted(result)
    }

    /// Converts a decoded frame's planes into packed output samples.
    ///
    /// # Safety
    ///
    /// `frame` must be a live decoded `AVFrame`.
    ///
    /// `output` holds `output_samples` samples per channel in
    /// [`Self::output_format`]'s packed format. Returns the number of samples per
    /// channel written.
    pub unsafe fn convert_frame_to(
        &mut self,
        frame: *const AVFrame,
        output: &mut [u8],
        output_samples: usize,
    ) -> Result<usize> {
        if frame.is_null() {
            return Err(Error::NullPointer("AVFrame"));
        }
        if self.output.is_planar() {
            return Err(Error::UnsupportedSampleFormat(format!(
                "{} is planar",
                self.output.format_name()
            )));
        }
        check_samples(output, self.output, output_samples)?;
        // SAFETY: `frame` is a live decoded frame.
        let (offset, samples) = unsafe { ((*frame).extended_data, (*frame).nb_samples) };
        if offset.is_null() || samples <= 0 {
            return Err(Error::FrameMismatch);
        }
        let output_planes = [output.as_mut_ptr()];
        // SAFETY: the input planes come from a live frame and the output buffer was
        // bounds-checked above.
        let result = unsafe {
            ffi::swr_convert(
                self.context,
                output_planes.as_ptr(),
                i32::try_from(output_samples).unwrap_or(i32::MAX),
                offset.cast_const().cast::<*const u8>(),
                samples,
            )
        };
        check_converted(result)
    }

    /// Drains samples the resampler still holds into `frame`'s output planes.
    ///
    /// # Safety
    ///
    /// `frame` must be a live `AVFrame` allocated for [`Self::output_format`].
    ///
    /// This is `swr_convert(context, frame->data, frame->nb_samples, NULL, 0)`, used
    /// when the input ends with a partial buffer. Returns the number of samples per
    /// channel written; `0` means the resampler is empty.
    pub unsafe fn flush_to_frame(&mut self, frame: *mut AVFrame) -> Result<usize> {
        if frame.is_null() {
            return Err(Error::NullPointer("AVFrame"));
        }
        // SAFETY: `frame` is live and allocated with the output format.
        let capacity = unsafe { (*frame).nb_samples };
        if capacity <= 0 {
            return Ok(0);
        }
        // SAFETY: the frame is live and its data planes are allocated for at least
        // `nb_samples` samples.
        let result = unsafe {
            ffi::swr_convert(
                self.context,
                (*frame).data.as_ptr(),
                capacity,
                ptr::null(),
                0,
            )
        };
        check_converted(result)
    }

    /// Buffers input without producing output, matching the C encoder's
    /// `swr_convert(context, NULL, 0, input, samples)` branch.
    pub fn buffer(&mut self, input: &[u8], input_samples: usize) -> Result<()> {
        if self.input.is_planar() {
            return Err(Error::UnsupportedSampleFormat(format!(
                "{} is planar",
                self.input.format_name()
            )));
        }
        check_samples(input, self.input, input_samples)?;
        let input_planes = [input.as_ptr()];
        // SAFETY: the input was bounds-checked; null output means no output space.
        let result = unsafe {
            ffi::swr_convert(
                self.context,
                ptr::null(),
                0,
                input_planes.as_ptr(),
                i32::try_from(input_samples).unwrap_or(i32::MAX),
            )
        };
        if result < 0 {
            return Err(Error::code("swr_convert", result));
        }
        Ok(())
    }

    /// Converts packed input to packed output.
    pub fn convert_packed(
        &mut self,
        input: &[u8],
        input_samples: usize,
        output: &mut [u8],
        output_samples: usize,
    ) -> Result<usize> {
        if self.input.is_planar() || self.output.is_planar() {
            return Err(Error::UnsupportedSampleFormat(
                "convert_packed needs packed sample formats".into(),
            ));
        }
        check_samples(input, self.input, input_samples)?;
        check_samples(output, self.output, output_samples)?;
        let input_planes = [input.as_ptr()];
        let output_planes = [output.as_mut_ptr()];
        // SAFETY: both buffers were bounds-checked above.
        let result = unsafe {
            ffi::swr_convert(
                self.context,
                output_planes.as_ptr(),
                i32::try_from(output_samples).unwrap_or(i32::MAX),
                input_planes.as_ptr(),
                i32::try_from(input_samples).unwrap_or(i32::MAX),
            )
        };
        check_converted(result)
    }
}

impl Drop for Resampler {
    fn drop(&mut self) {
        if !self.context.is_null() {
            // SAFETY: the context is owned by this resampler and freed exactly once.
            unsafe { ffi::swr_free(&mut self.context) };
        }
    }
}

/// One-shot resampling of packed audio.
///
/// Builds a [`Resampler`], converts as many whole samples as both buffers hold and
/// frees the context, mirroring the one-shot [`crate::scale`] helper.
pub fn resample(
    input: &[u8],
    input_format: AudioFormat,
    output: &mut [u8],
    output_format: AudioFormat,
) -> Result<usize> {
    input_format.validate()?;
    output_format.validate()?;
    if input_format.is_planar() || output_format.is_planar() {
        return Err(Error::UnsupportedSampleFormat(
            "resample needs packed sample formats".into(),
        ));
    }
    let input_width = input_format
        .bytes_for(1)
        .ok_or_else(|| Error::UnsupportedSampleFormat(input_format.format_name().into()))?;
    let output_width = output_format
        .bytes_for(1)
        .ok_or_else(|| Error::UnsupportedSampleFormat(output_format.format_name().into()))?;
    if input_width == 0 || output_width == 0 {
        return Err(Error::UnsupportedSampleFormat(input_format.format_name().into()));
    }
    let input_samples = input.len() / input_width;
    let output_samples = output.len() / output_width;
    let mut resampler = Resampler::new(input_format, output_format)?;
    resampler.convert_packed(input, input_samples, output, output_samples)
}

fn check_samples(buffer: &[u8], format: AudioFormat, samples: usize) -> Result<()> {
    let required = format.bytes_for(samples).ok_or(Error::BufferTooSmall {
        required: usize::MAX,
        actual: buffer.len(),
    })?;
    if buffer.len() < required {
        return Err(Error::BufferTooSmall {
            required,
            actual: buffer.len(),
        });
    }
    Ok(())
}

fn check_converted(samples: i32) -> Result<usize> {
    if samples < 0 {
        return Err(Error::code("swr_convert", samples));
    }
    Ok(samples as usize)
}

fn default_layout(channels: u32) -> Result<ffi::AVChannelLayout> {
    let channels = i32::try_from(channels).map_err(|_| Error::InvalidAudioFormat {
        sample_rate: 0,
        channels: u32::MAX,
    })?;
    let mut layout = ffi::AVChannelLayout {
        order: ffi::AVChannelOrder::AV_CHANNEL_ORDER_UNSPEC,
        nb_channels: channels,
        u: ffi::AVChannelLayout__bindgen_ty_1 { mask: 0 },
        opaque: ptr::null_mut(),
    };
    // SAFETY: `layout` is writable storage.
    unsafe { ffi::av_channel_layout_default(&mut layout, channels) };
    // SAFETY: `layout` was initialized by av_channel_layout_default.
    if unsafe { ffi::av_channel_layout_check(&layout) } == 0 {
        // SAFETY: `layout` may own heap storage from the default builder.
        unsafe { ffi::av_channel_layout_uninit(&mut layout) };
        return Err(Error::InvalidAudioFormat {
            sample_rate: 0,
            channels: u32::try_from(channels).unwrap_or(0),
        });
    }
    Ok(layout)
}
