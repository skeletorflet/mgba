//! Convolution kernels and drivers, ported from `src/util/convolve.c`.

/// `M_PI` from `mgba-util/common.h`: a `float` literal, exactly `f32::consts::PI`.
const M_PI: f32 = std::f32::consts::PI;

/// A rank-`N` `f32` convolution kernel (`struct ConvolutionKernel`).
#[derive(Clone, Debug, PartialEq)]
pub struct ConvolutionKernel {
    dims: Vec<usize>,
    kernel: Vec<f32>,
}

impl ConvolutionKernel {
    /// Creates a zeroed kernel of `dims.len()` dimensions.
    ///
    /// Like `ConvolutionKernelCreate`, the number of elements is the product of the
    /// dimensions (one element for a rank-zero kernel).
    pub fn new(dims: &[usize]) -> Self {
        let size = dims.iter().product();
        Self {
            dims: dims.to_vec(),
            kernel: vec![0.0; size],
        }
    }

    /// Wraps existing coefficients. Returns `None` when the length does not match the
    /// dimension product.
    pub fn from_parts(dims: &[usize], kernel: Vec<f32>) -> Option<Self> {
        let size = dims.iter().product::<usize>();
        if kernel.len() != size {
            return None;
        }
        Some(Self {
            dims: dims.to_vec(),
            kernel,
        })
    }

    pub fn rank(&self) -> usize {
        self.dims.len()
    }

    pub fn dims(&self) -> &[usize] {
        &self.dims
    }

    pub fn kernel(&self) -> &[f32] {
        &self.kernel
    }

    pub fn kernel_mut(&mut self) -> &mut [f32] {
        &mut self.kernel
    }

    /// Fills a 2D kernel with a radial tent, like `ConvolutionKernelFillRadial`.
    ///
    /// Does nothing for other ranks.
    pub fn fill_radial(&mut self, normalize: bool) {
        if self.rank() != 2 {
            return;
        }
        let support = if normalize {
            12.0f32 / (M_PI * (self.dims[0] - 1) as f32 * (self.dims[1] - 1) as f32)
        } else {
            1.0
        };
        let wr = (self.dims[0] - 1) as f32 / 2.0;
        let hr = (self.dims[1] - 1) as f32 / 2.0;
        let mut elem = 0;
        for y in 0..self.dims[1] {
            for x in 0..self.dims[0] {
                let r = (1.0 - (((x as f32 - wr) / wr).hypot((y as f32 - hr) / hr))) * support;
                self.kernel[elem] = r.max(0.0);
                elem += 1;
            }
        }
    }

    /// Fills a 2D kernel with a hard circle, like `ConvolutionKernelFillCircle`.
    ///
    /// Does nothing for other ranks.
    pub fn fill_circle(&mut self, normalize: bool) {
        if self.rank() != 2 {
            return;
        }
        let support = if normalize {
            4.0f32 / (M_PI * (self.dims[0] - 1) as f32 * (self.dims[1] - 1) as f32)
        } else {
            1.0
        };
        let wr = (self.dims[0] - 1) as f32 / 2.0;
        let hr = (self.dims[1] - 1) as f32 / 2.0;
        let mut elem = 0;
        for y in 0..self.dims[1] {
            for x in 0..self.dims[0] {
                let r = ((x as f32 - wr) / wr).hypot((y as f32 - hr) / hr);
                self.kernel[elem] = if r <= 1.0 { support } else { 0.0 };
                elem += 1;
            }
        }
    }
}

/// Convolves packed `i32` samples with zero padding (`Convolve1DPad0PackedS32`).
///
/// `length` is the number of samples in `dst` and `src`; a kernel of another rank
/// leaves `dst` untouched.
pub fn convolve_1d_pad0_packed_s32(
    src: &[i32],
    dst: &mut [i32],
    length: usize,
    kernel: &ConvolutionKernel,
) {
    if kernel.rank() != 1 {
        return;
    }
    let kx2 = kernel.dims[0] / 2;
    for (x, out) in dst.iter_mut().take(length).enumerate() {
        let mut sum = 0.0f32;
        for (kx, &weight) in kernel.kernel.iter().take(kernel.dims[0]).enumerate() {
            if x + kx <= kx2 {
                continue;
            }
            let cx = x + kx - kx2;
            if cx >= length {
                continue;
            }
            sum += src[cx] as f32 * weight;
        }
        *out = truncate_to_i32(sum);
    }
}

/// Convolves packed 8-bit pixels, clamping coordinates (`Convolve2DClampPacked8`).
///
/// `src` and `dst` hold rows of `width` pixels separated by `stride` elements. A kernel
/// of another rank leaves `dst` untouched.
pub fn convolve_2d_clamp_packed8(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    height: usize,
    stride: usize,
    kernel: &ConvolutionKernel,
) {
    if kernel.rank() != 2 {
        return;
    }
    let kx2 = kernel.dims[0] / 2;
    let ky2 = kernel.dims[1] / 2;
    for y in 0..height {
        for x in 0..width {
            let mut sum = 0.0f32;
            for ky in 0..kernel.dims[1] {
                let mut cy = 0;
                if y + ky > ky2 {
                    cy = y + ky - ky2;
                }
                if cy >= height {
                    cy = height - 1;
                }
                let irow = cy * stride;
                for kx in 0..kernel.dims[0] {
                    let mut cx = 0;
                    if x + kx > kx2 {
                        cx = x + kx - kx2;
                    }
                    if cx >= width {
                        cx = width - 1;
                    }
                    sum += src[irow + cx] as f32 * kernel.kernel[ky * kernel.dims[0] + kx];
                }
            }
            dst[y * stride + x] = truncate_to_u8(sum);
        }
    }
}

/// Convolves interleaved `channels`-channel 8-bit pixels, clamping coordinates
/// (`Convolve2DClampChannels8`).
///
/// `src` and `dst` hold rows of `width * channels` samples separated by `stride`
/// elements. A kernel of another rank leaves `dst` untouched.
pub fn convolve_2d_clamp_channels8(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    height: usize,
    stride: usize,
    channels: usize,
    kernel: &ConvolutionKernel,
) {
    if kernel.rank() != 2 {
        return;
    }
    let kx2 = kernel.dims[0] / 2;
    let ky2 = kernel.dims[1] / 2;
    for y in 0..height {
        for x in 0..width {
            for c in 0..channels {
                let mut sum = 0.0f32;
                for ky in 0..kernel.dims[1] {
                    let mut cy = 0;
                    if y + ky > ky2 {
                        cy = y + ky - ky2;
                    }
                    if cy >= height {
                        cy = height - 1;
                    }
                    let irow = cy * stride;
                    for kx in 0..kernel.dims[0] {
                        let mut cx = 0;
                        if x + kx > kx2 {
                            cx = x + kx - kx2;
                        }
                        if cx >= width {
                            cx = width - 1;
                        }
                        let cx = cx * channels;
                        sum += src[irow + cx + c] as f32 * kernel.kernel[ky * kernel.dims[0] + kx];
                    }
                }
                dst[y * stride + x * channels + c] = truncate_to_u8(sum);
            }
        }
    }
}

/// The C assignment `uint8_t = float` truncates toward zero, then stores the low byte.
/// Values outside `u8` are undefined in C; this mirrors the x86/MSVC truncating store.
fn truncate_to_u8(value: f32) -> u8 {
    truncate_to_i32(value) as u8
}

/// The x86 `cvttss2si` result for a `float`-to-`int32_t` conversion: out-of-range values
/// and NaN become `INT32_MIN` (the "integer indefinite" result), as MSVC emits.
fn truncate_to_i32(value: f32) -> i32 {
    if value.is_nan() || value >= 2_147_483_648.0 || value < -2_147_483_648.0 {
        i32::MIN
    } else {
        value as i32
    }
}
