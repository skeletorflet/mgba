//! Port of `src/feature/ffmpeg/ffmpeg-scale.c`.
//!
//! The C entry point creates a fresh `SwsContext` for every call. [`scale`] keeps that
//! behaviour, while [`Scaler`] exposes the same conversion with a context that can be
//! reused across frames (and resized) as the encoder and decoder do.

use std::ptr;

use ffmpeg_sys_next as ffi;
use ffmpeg_sys_next::{AVPixelFormat, SwsContext, SwsFlags};

use crate::color::ColorFormat;
use crate::error::{Error, Result};

/// Flags used by quality levels 0 through 5, matching `_qualityToFlags`.
const QUALITY_FLAGS: [i32; 6] = [
    SwsFlags::SWS_POINT as i32,
    SwsFlags::SWS_FAST_BILINEAR as i32,
    SwsFlags::SWS_BILINEAR as i32,
    SwsFlags::SWS_BICUBIC as i32,
    SwsFlags::SWS_LANCZOS as i32,
    SwsFlags::SWS_SINC as i32,
];

/// Maps a quality level to swscale flags.
///
/// Negative values select [`SWS_POINT`](SwsFlags::SWS_POINT); values past the last
/// entry saturate on [`SWS_SINC`](SwsFlags::SWS_SINC), exactly like `FFmpegScale`.
#[must_use]
pub fn quality_flags(quality: i32) -> i32 {
    QUALITY_FLAGS[quality.clamp(0, QUALITY_FLAGS.len() as i32 - 1) as usize]
}

/// A reusable swscale context.
///
/// The context is created by [`Scaler::new`] (or [`Scaler::new_raw`] internally) and
/// reconfigured lazily by `sws_getCachedContext` when [`Scaler::resize`] is used.
pub struct Scaler {
    context: *mut SwsContext,
    src_format: AVPixelFormat,
    dst_format: AVPixelFormat,
    src_width: u32,
    src_height: u32,
    dst_width: u32,
    dst_height: u32,
    flags: i32,
    /// Bytes per pixel for packed formats; `None` for raw planar frame formats.
    src_bpp: Option<usize>,
    /// Bytes per pixel of the destination when it is a packed format.
    dst_bpp: Option<usize>,
}

impl Scaler {
    /// Creates a scaler between two mGBA colour formats of the given sizes.
    ///
    /// This is the safe equivalent of `FFmpegScale`: both ends use `format`.
    pub fn new(
        format: ColorFormat,
        input_width: u32,
        input_height: u32,
        output_width: u32,
        output_height: u32,
        quality: i32,
    ) -> Result<Self> {
        Self::new_packed(
            format,
            input_width,
            input_height,
            format,
            output_width,
            output_height,
            quality,
        )
    }

    /// Creates a scaler between two packed mGBA colour formats.
    #[allow(clippy::too_many_arguments)]
    pub fn new_packed(
        input_format: ColorFormat,
        input_width: u32,
        input_height: u32,
        output_format: ColorFormat,
        output_width: u32,
        output_height: u32,
        quality: i32,
    ) -> Result<Self> {
        Self::build(
            input_format.pixel_format(),
            input_width,
            input_height,
            output_format.pixel_format(),
            output_width,
            output_height,
            quality,
            Some(input_format.bytes_per_pixel()),
            Some(output_format.bytes_per_pixel()),
        )
    }

    /// Creates a scaler from a packed mGBA format into a raw planar frame format.
    pub(crate) fn new_packed_to_raw(
        input_format: ColorFormat,
        input_width: u32,
        input_height: u32,
        output_format: AVPixelFormat,
        output_width: u32,
        output_height: u32,
        quality: i32,
    ) -> Result<Self> {
        Self::build(
            input_format.pixel_format(),
            input_width,
            input_height,
            output_format,
            output_width,
            output_height,
            quality,
            Some(input_format.bytes_per_pixel()),
            None,
        )
    }

    /// Creates a scaler from a raw decoded frame format into a packed mGBA format.
    pub(crate) fn new_raw_to_packed(
        input_format: AVPixelFormat,
        input_width: u32,
        input_height: u32,
        output_format: ColorFormat,
        output_width: u32,
        output_height: u32,
        quality: i32,
    ) -> Result<Self> {
        Self::build(
            input_format,
            input_width,
            input_height,
            output_format.pixel_format(),
            output_width,
            output_height,
            quality,
            None,
            Some(output_format.bytes_per_pixel()),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        src_format: AVPixelFormat,
        src_width: u32,
        src_height: u32,
        dst_format: AVPixelFormat,
        dst_width: u32,
        dst_height: u32,
        quality: i32,
        src_bpp: Option<usize>,
        dst_bpp: Option<usize>,
    ) -> Result<Self> {
        validate_dimensions(src_width, src_height)?;
        validate_dimensions(dst_width, dst_height)?;
        let mut scaler = Self {
            context: ptr::null_mut(),
            src_format,
            dst_format,
            src_width,
            src_height,
            dst_width,
            dst_height,
            flags: quality_flags(quality),
            src_bpp,
            dst_bpp,
        };
        scaler.context()?;
        Ok(scaler)
    }

    /// Changes the source and destination sizes, reusing the context on the next call.
    pub fn resize(
        &mut self,
        input_width: u32,
        input_height: u32,
        output_width: u32,
        output_height: u32,
    ) -> Result<()> {
        validate_dimensions(input_width, input_height)?;
        validate_dimensions(output_width, output_height)?;
        self.src_width = input_width;
        self.src_height = input_height;
        self.dst_width = output_width;
        self.dst_height = output_height;
        Ok(())
    }

    /// Whether this scaler already describes the given conversion.
    pub(crate) fn matches(
        &self,
        src_format: AVPixelFormat,
        src_width: u32,
        src_height: u32,
        dst_format: AVPixelFormat,
        dst_width: u32,
        dst_height: u32,
    ) -> bool {
        self.src_format == src_format
            && self.src_width == src_width
            && self.src_height == src_height
            && self.dst_format == dst_format
            && self.dst_width == dst_width
            && self.dst_height == dst_height
    }

    fn context(&mut self) -> Result<*mut SwsContext> {
        // SAFETY: all arguments are values copied out of `self`; any previous context is
        // owned by this scaler and may be replaced/freed by sws_getCachedContext().
        let context = unsafe {
            ffi::sws_getCachedContext(
                self.context,
                self.src_width as i32,
                self.src_height as i32,
                self.src_format,
                self.dst_width as i32,
                self.dst_height as i32,
                self.dst_format,
                self.flags,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if context.is_null() {
            self.context = ptr::null_mut();
            return Err(Error::NullPointer("SwsContext"));
        }
        self.context = context;
        Ok(context)
    }

    /// Scales a packed image into a packed image.
    ///
    /// `input_stride` and `output_stride` are bytes per row.
    pub fn run(
        &mut self,
        input: &[u8],
        input_stride: usize,
        output: &mut [u8],
        output_stride: usize,
    ) -> Result<()> {
        let (Some(input_bpp), Some(output_bpp)) = (self.src_bpp, self.dst_bpp) else {
            return Err(Error::UnsupportedPixelFormat("raw scaler".into()));
        };
        check_buffer(
            input,
            input_stride,
            self.src_width,
            self.src_height,
            input_bpp,
        )?;
        check_buffer(
            output,
            output_stride,
            self.dst_width,
            self.dst_height,
            output_bpp,
        )?;
        let context = self.context()?;
        let src_data = [input.as_ptr()];
        let src_stride = [stride_i32(input_stride)?];
        let dst_data = [output.as_mut_ptr()];
        let dst_stride = [stride_i32(output_stride)?];
        // SAFETY: the buffers were bounds-checked above and the context is live.
        let rows = unsafe {
            ffi::sws_scale(
                context,
                src_data.as_ptr(),
                src_stride.as_ptr(),
                0,
                self.src_height as i32,
                dst_data.as_ptr(),
                dst_stride.as_ptr(),
            )
        };
        check_scaled_rows(rows)?;
        Ok(())
    }

    /// Scales a decoded FFmpeg frame into a packed image.
    pub(crate) fn run_from_frame(
        &mut self,
        frame: *const ffi::AVFrame,
        output: &mut [u8],
        output_stride: usize,
    ) -> Result<()> {
        if frame.is_null() {
            return Err(Error::NullPointer("AVFrame"));
        }
        // SAFETY: the caller passes a live frame.
        let (width, height, format) = unsafe { ((*frame).width, (*frame).height, (*frame).format) };
        if width != self.src_width as i32
            || height != self.src_height as i32
            || format != self.src_format as i32
        {
            return Err(Error::FrameMismatch);
        }
        let Some(output_bpp) = self.dst_bpp else {
            return Err(Error::FrameMismatch);
        };
        check_buffer(
            output,
            output_stride,
            self.dst_width,
            self.dst_height,
            output_bpp,
        )?;
        let context = self.context()?;
        let dst_data = [output.as_mut_ptr()];
        let dst_stride = [stride_i32(output_stride)?];
        // SAFETY: the frame is checked against this scaler and the destination buffer
        // was bounds-checked; `linesize`/`data` are valid frame planes.
        let rows = unsafe {
            ffi::sws_scale(
                context,
                (*frame).data.as_ptr() as *const *const u8,
                (*frame).linesize.as_ptr(),
                0,
                height,
                dst_data.as_ptr(),
                dst_stride.as_ptr(),
            )
        };
        check_scaled_rows(rows)?;
        Ok(())
    }

    /// Scales a packed image into an FFmpeg frame allocated for the scaler's output.
    pub(crate) fn run_to_frame(
        &mut self,
        input: &[u8],
        input_stride: usize,
        frame: *mut ffi::AVFrame,
    ) -> Result<()> {
        if frame.is_null() {
            return Err(Error::NullPointer("AVFrame"));
        }
        let Some(input_bpp) = self.src_bpp else {
            return Err(Error::FrameMismatch);
        };
        check_buffer(
            input,
            input_stride,
            self.src_width,
            self.src_height,
            input_bpp,
        )?;
        // SAFETY: the caller passes a live, allocated frame.
        let (width, height, format) = unsafe { ((*frame).width, (*frame).height, (*frame).format) };
        if width != self.dst_width as i32
            || height != self.dst_height as i32
            || format != self.dst_format as i32
        {
            return Err(Error::FrameMismatch);
        }
        let context = self.context()?;
        let src_data = [input.as_ptr()];
        let src_stride = [stride_i32(input_stride)?];
        // SAFETY: the frame is allocated for this scaler's output and the source
        // buffer was bounds-checked.
        let rows = unsafe {
            ffi::sws_scale(
                context,
                src_data.as_ptr(),
                src_stride.as_ptr(),
                0,
                self.src_height as i32,
                (*frame).data.as_ptr(),
                (*frame).linesize.as_ptr(),
            )
        };
        check_scaled_rows(rows)?;
        Ok(())
    }
}

impl Drop for Scaler {
    fn drop(&mut self) {
        if !self.context.is_null() {
            // SAFETY: the context is owned by this scaler and freed exactly once.
            unsafe { ffi::sws_freeContext(self.context) };
            self.context = ptr::null_mut();
        }
    }
}

/// One-shot port of `FFmpegScale`.
///
/// `input_stride` and `output_stride` are in bytes per row. The scaler converts between
/// the same colour format at both ends, like the C function.
#[allow(clippy::too_many_arguments)]
pub fn scale(
    input: &[u8],
    input_width: u32,
    input_height: u32,
    input_stride: usize,
    output: &mut [u8],
    output_width: u32,
    output_height: u32,
    output_stride: usize,
    format: ColorFormat,
    quality: i32,
) -> Result<()> {
    let mut scaler = Scaler::new(
        format,
        input_width,
        input_height,
        output_width,
        output_height,
        quality,
    )?;
    scaler.run(input, input_stride, output, output_stride)
}

fn check_scaled_rows(rows: i32) -> Result<()> {
    if rows < 0 {
        return Err(Error::code("sws_scale", rows));
    }
    if rows == 0 {
        return Err(Error::NullPointer("SwsContext"));
    }
    Ok(())
}

fn validate_dimensions(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(Error::InvalidDimensions { width, height });
    }
    Ok(())
}

fn stride_i32(stride: usize) -> Result<i32> {
    i32::try_from(stride).map_err(|_| Error::InvalidStride {
        stride,
        minimum: i32::MAX as usize,
    })
}

fn check_buffer(data: &[u8], stride: usize, width: u32, height: u32, bpp: usize) -> Result<()> {
    let row = (width as usize)
        .checked_mul(bpp)
        .ok_or(Error::BufferTooSmall {
            required: usize::MAX,
            actual: data.len(),
        })?;
    if stride < row {
        return Err(Error::InvalidStride {
            stride,
            minimum: row,
        });
    }
    let required = stride
        .checked_mul(height as usize - 1)
        .and_then(|prefix| prefix.checked_add(row))
        .ok_or(Error::BufferTooSmall {
            required: usize::MAX,
            actual: data.len(),
        })?;
    if data.len() < required {
        return Err(Error::BufferTooSmall {
            required,
            actual: data.len(),
        });
    }
    Ok(())
}
