//! Windowed-sinc and cosine interpolation, ported from `src/util/interpolator.c`.

/// Samples a source stream at signed frame indices. The C callback returns 0 for
/// negative or out-of-range indices; implementations here are expected to do the same.
pub trait SampleSource {
    fn sample(&self, index: i32) -> i16;
}

impl SampleSource for [i16] {
    fn sample(&self, index: i32) -> i16 {
        if index < 0 {
            return 0;
        }
        self.get(index as usize).copied().unwrap_or(0)
    }
}

impl<const N: usize> SampleSource for [i16; N] {
    fn sample(&self, index: i32) -> i16 {
        self.as_slice().sample(index)
    }
}

/// `mSINC_RESOLUTION`.
const SINC_RESOLUTION: u32 = 8192;
/// `mSINC_WIDTH`.
const SINC_WIDTH: u32 = 8;
/// `mCOSINE_RESOLUTION`.
const COSINE_RESOLUTION: u32 = 8192;

/// `M_PI` from `mgba-util/common.h`: a `float` literal, exactly `f32::consts::PI`.
const M_PI: f32 = std::f32::consts::PI;

fn windowed_sinc(width: f64, t: f64) -> f64 {
    // sinc has a removable singularity at x=0
    let sinc_val = if t == 0.0 { 1.0 } else { t.sin() / t };
    // 4th-order flat-top window, coefficients as used in Matlab
    let y = t / width;
    let window_val = 0.21557895
        + 0.41663158 * y.cos()
        + 0.27723158 * (y * 2.0).cos()
        + 0.083578947 * (y * 3.0).cos()
        + 0.006947368 * (y * 4.0).cos();
    window_val * sinc_val
}

/// Windowed-sinc interpolator (`struct mInterpolatorSinc`).
#[derive(Clone, Debug)]
pub struct SincInterpolator {
    resolution: u32,
    width: u32,
    sinc_lut: Vec<f64>,
}

impl SincInterpolator {
    /// Builds the LUT. A zero `resolution` or `width` selects the C defaults (8192, 8).
    pub fn new(resolution: u32, width: u32) -> Self {
        let resolution = if resolution == 0 {
            SINC_RESOLUTION
        } else {
            resolution
        };
        let width = if width == 0 { SINC_WIDTH } else { width };
        let samples = (resolution * width) as usize;
        let dx = (M_PI / resolution as f32) as f64;
        let mut sinc_lut = Vec::with_capacity(samples);
        for i in 0..samples {
            sinc_lut.push(windowed_sinc(width as f64, i as f64 * dx));
        }
        Self {
            resolution,
            width,
            sinc_lut,
        }
    }

    pub fn resolution(&self) -> u32 {
        self.resolution
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn lut(&self) -> &[f64] {
        &self.sinc_lut
    }

    fn fast_windowed_sinc(&self, x: f64) -> f64 {
        // Both sinc and the flat-top window are symmetric
        let x = if x < 0.0 { -x } else { x };
        // sinc asymptotically approaches 0
        if x >= self.width as f64 {
            return 0.0;
        }
        let index = (x * self.resolution as f64) as usize;
        self.sinc_lut[index]
    }

    /// Interpolates at `time` frames, with the C truncating integer conversions.
    pub fn interpolate(
        &self,
        data: &(impl SampleSource + ?Sized),
        time: f64,
        _sample_step: f64,
    ) -> i16 {
        let x = time as u32;
        let offset = time - x as f64;

        let mut sum = 0.0;
        let start = 1 - self.width as i32;
        let end = self.width as i32;
        for i in start..=end {
            let weight = self.fast_windowed_sinc(i as f64 - offset);
            // `x + i` is unsigned arithmetic in C, then narrowed back to the callback's
            // `int`; wrapping makes the negative indices come back as negative.
            let sample = data.sample(x.wrapping_add(i as u32) as i32);
            sum += sample as f64 * weight;
        }

        if sum > i16::MAX as f64 {
            return i16::MAX;
        }
        if sum < i16::MIN as f64 {
            return i16::MIN;
        }
        sum as i16
    }
}

impl Default for SincInterpolator {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

/// Cosine interpolator (`struct mInterpolatorCosine`).
#[derive(Clone, Debug)]
pub struct CosineInterpolator {
    resolution: u32,
    lut: Vec<f64>,
}

impl CosineInterpolator {
    /// Builds the LUT. A zero `resolution` selects the C default (8192).
    pub fn new(resolution: u32) -> Self {
        let resolution = if resolution == 0 {
            COSINE_RESOLUTION
        } else {
            resolution
        };
        // The C code allocates `resolution + 1` entries but initializes only
        // `resolution`; the last entry stays zero.
        let mut lut = vec![0.0; resolution as usize + 1];
        for (i, value) in lut.iter_mut().take(resolution as usize).enumerate() {
            let angle = (M_PI * i as f32 / resolution as f32) as f64;
            *value = (1.0 - angle.cos()) * 0.5;
        }
        Self { resolution, lut }
    }

    pub fn resolution(&self) -> u32 {
        self.resolution
    }

    pub fn lut(&self) -> &[f64] {
        &self.lut
    }

    /// Interpolates at `time` frames, with the C truncating integer conversions.
    pub fn interpolate(
        &self,
        data: &(impl SampleSource + ?Sized),
        time: f64,
        _sample_step: f64,
    ) -> i16 {
        let left = data.sample(time as i32);
        let right = data.sample((time + 1.0) as i32);
        let weight = time - time.floor();
        let factor = self.lut[(weight * self.resolution as f64) as usize];
        (left as f64 * factor + right as f64 * (1.0 - factor)) as i16
    }
}

impl Default for CosineInterpolator {
    fn default() -> Self {
        Self::new(0)
    }
}

/// Either interpolator, mirroring the C union plus `mInterpolatorType`.
#[derive(Clone, Debug)]
pub enum Interpolator {
    Sinc(SincInterpolator),
    Cosine(CosineInterpolator),
}

impl Interpolator {
    /// Interpolates, discarding the concrete kind like the C function pointer does.
    pub fn interpolate(
        &self,
        data: &(impl SampleSource + ?Sized),
        time: f64,
        sample_step: f64,
    ) -> i16 {
        match self {
            Self::Sinc(interpolator) => interpolator.interpolate(data, time, sample_step),
            Self::Cosine(interpolator) => interpolator.interpolate(data, time, sample_step),
        }
    }
}
