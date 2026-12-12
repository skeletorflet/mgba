//! CPU post-processing effects for the framebuffer (`View > Shader`).
//!
//! The Qt frontend loads GLSL ShaderGen shaders (scanlines, LCD grid, CRT, sharp bilinear)
//! into the OpenGL presenter. This frontend draws through egui, which owns its own painter and
//! exposes no shader hook, so the same looks are implemented on the CPU over the visible
//! `0x00BBGGRR` pixels just before the texture upload. That is the documented trade-off: no
//! GLSL, one pass over 240x160 words (about 150 KiB) per presented frame. CRT and sharp
//! bilinear need neighbourhood reads, so they copy the frame once for sampling; scanlines and
//! the LCD grid work in place. [`smoke`] measures the per-frame cost on a full-size frame.
//!
//! Every effect is deterministic integer/float arithmetic on the input frame: the same pixels
//! and intensity always produce the same output, and [`Effect::None`] leaves the frame
//! byte-identical to the renderer's.

/// The post-processing mode selected in `View > Shader`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effect {
    /// Upload the raw framebuffer.
    #[default]
    None,
    /// Darken every other row, like a CRT's interlaced scanlines.
    Scanlines,
    /// Darken a 2x2 LCD lattice (columns, rows and their crossings).
    LcdGrid,
    /// Barrel curvature, scanlines and a radial vignette.
    Crt,
    /// Unsharp 5-tap sharpen for the integer-scaled edges of the raw framebuffer.
    SharpBilinear,
}

impl Effect {
    /// Every mode, in menu order.
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Scanlines,
        Self::LcdGrid,
        Self::Crt,
        Self::SharpBilinear,
    ];

    /// The menu label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Scanlines => "Scanlines",
            Self::LcdGrid => "LCD grid",
            Self::Crt => "CRT",
            Self::SharpBilinear => "Sharp bilinear",
        }
    }

    /// The settings-file spelling written by `View > Shader`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Scanlines => "scanlines",
            Self::LcdGrid => "lcd-grid",
            Self::Crt => "crt",
            Self::SharpBilinear => "sharp-bilinear",
        }
    }

    /// Parses a settings-file spelling; unknown values are ignored by [`crate::settings`].
    #[must_use]
    pub fn parse(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "scanlines" | "scanline" => Some(Self::Scanlines),
            "lcd-grid" | "lcdgrid" | "lcd" => Some(Self::LcdGrid),
            "crt" => Some(Self::Crt),
            "sharp-bilinear" | "sharpbilinear" | "sharp" => Some(Self::SharpBilinear),
            _ => None,
        }
    }
}

/// Runs effects over the visible frame, reusing one snapshot buffer.
///
/// CRT and sharp bilinear need the unmodified neighbouring pixels, so the processor keeps a
/// scratch copy between frames instead of allocating one per presented frame. [`Effect::None`]
/// and an intensity of `0` are no-ops, so the uploaded pixels stay byte-identical to the
/// renderer's.
#[derive(Clone, Debug, Default)]
pub struct Processor {
    scratch: Vec<u32>,
}

impl Processor {
    /// A processor with no snapshot allocated yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies `effect` at `intensity` percent to `pixels` (`width * height` words).
    ///
    /// The word layout matches the cores' framebuffer: red in the low byte, then green, then
    /// blue. Pixels outside the effect's definition are left untouched.
    pub fn apply(
        &mut self,
        effect: Effect,
        intensity: u8,
        pixels: &mut [u32],
        width: usize,
        height: usize,
    ) {
        if effect == Effect::None || width == 0 || height == 0 || pixels.len() < width * height {
            return;
        }
        let intensity = intensity.min(100);
        let pixels = &mut pixels[..width * height];
        match effect {
            Effect::None => {}
            Effect::Scanlines => scanlines(pixels, width, height, intensity),
            Effect::LcdGrid => lcd_grid(pixels, width, height, intensity),
            Effect::Crt => crt(pixels, width, height, intensity, &mut self.scratch),
            Effect::SharpBilinear => {
                sharp_bilinear(pixels, width, height, intensity, &mut self.scratch);
            }
        }
    }
}

/// Multiplies each RGB channel by `factor / 255`, keeping the word's other bits clear.
fn scale(pixel: u32, factor: u32) -> u32 {
    let red = (pixel & 0xFF) * factor / 255;
    let green = ((pixel >> 8) & 0xFF) * factor / 255;
    let blue = ((pixel >> 16) & 0xFF) * factor / 255;
    red | (green << 8) | (blue << 16)
}

fn scanlines(pixels: &mut [u32], width: usize, height: usize, intensity: u8) {
    let factor = 255 - 96 * u32::from(intensity) / 100;
    for y in (1..height).step_by(2) {
        for pixel in &mut pixels[y * width..(y + 1) * width] {
            *pixel = scale(*pixel, factor);
        }
    }
}

fn lcd_grid(pixels: &mut [u32], width: usize, height: usize, intensity: u8) {
    let intensity = u32::from(intensity);
    let line = 255 - 40 * intensity / 100;
    let crossing = 255 - 80 * intensity / 100;
    for y in 0..height {
        let row = y & 1 == 1;
        for x in 0..width {
            let column = x & 1 == 1;
            let factor = match (row, column) {
                (true, true) => crossing,
                (true, false) | (false, true) => line,
                (false, false) => 255,
            };
            if factor != 255 {
                let index = y * width + x;
                pixels[index] = scale(pixels[index], factor);
            }
        }
    }
}

fn crt(pixels: &mut [u32], width: usize, height: usize, intensity: u8, scratch: &mut Vec<u32>) {
    scratch.clear();
    scratch.extend_from_slice(pixels);
    let source = &scratch[..];
    let strength = f32::from(intensity) / 100.0;
    let curvature = 0.12 * strength;
    let vignette = 0.45 * strength;
    let half_width = width as f32 / 2.0;
    let half_height = height as f32 / 2.0;
    let scan_factor = 255 - 96 * u32::from(intensity) / 100;
    for y in 0..height {
        let v = (y as f32 + 0.5 - half_height) / half_height;
        for x in 0..width {
            let u = (x as f32 + 0.5 - half_width) / half_width;
            let radius2 = u * u + v * v;
            let warp = 1.0 + curvature * radius2;
            let source_x = (u * warp * half_width + half_width - 0.5).round();
            let source_y = (v * warp * half_height + half_height - 0.5).round();
            let index = y * width + x;
            if source_x < 0.0
                || source_y < 0.0
                || source_x >= width as f32
                || source_y >= height as f32
            {
                // Outside the curved screen: the barrel mapping rounds the corners to black.
                pixels[index] = 0;
                continue;
            }
            let mut pixel = source[source_y as usize * width + source_x as usize];
            if y & 1 == 1 {
                pixel = scale(pixel, scan_factor);
            }
            let dim = (1.0 - vignette * radius2).clamp(0.10, 1.0);
            pixels[index] = scale(pixel, (dim * 255.0) as u32);
        }
    }
}

fn sharp_bilinear(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    intensity: u8,
    scratch: &mut Vec<u32>,
) {
    if intensity == 0 || width < 3 || height < 3 {
        return;
    }
    scratch.clear();
    scratch.extend_from_slice(pixels);
    let source = &scratch[..];
    let strength = u32::from(intensity);
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let index = y * width + x;
            let neighbours = [
                source[index - 1],
                source[index + 1],
                source[index - width],
                source[index + width],
            ];
            pixels[index] = sharpen(source[index], neighbours, strength);
        }
    }
}

/// `5 * centre - sum(neighbours)` blended back by `strength / 255`, per channel.
fn sharpen(center: u32, neighbours: [u32; 4], strength: u32) -> u32 {
    let mut result = 0u32;
    for shift in [0u32, 8, 16] {
        let channel = i64::from((center >> shift) & 0xFF);
        let sum: i64 = neighbours
            .iter()
            .map(|pixel| i64::from((pixel >> shift) & 0xFF))
            .sum();
        let sharpened = (channel * 5 - sum).clamp(0, 255);
        let blended =
            (channel * (255 - i64::from(strength)) + sharpened * i64::from(strength)) / 255;
        result |= (blended as u32) << shift;
    }
    result
}

/// FNV-1a over the RGB words, the same digest the rewind ring uses for its frames.
fn frame_hash(pixels: &[u32]) -> u64 {
    let mut hash = crate::rewind::FNV_OFFSET_BASIS;
    for pixel in pixels {
        hash ^= u64::from(*pixel & 0x00FF_FFFF);
        hash = hash.wrapping_mul(crate::rewind::FNV_PRIME);
    }
    hash
}

/// A 240x160 frame with a deterministic gradient and a few saturated patches.
fn test_frame(width: usize, height: usize) -> Vec<u32> {
    (0..width * height)
        .map(|index| {
            let x = (index % width) as u32;
            let y = (index / width) as u32;
            let red = (x * 13 + y * 7) & 0xFF;
            let green = (x * 3 + y * 29) & 0xFF;
            let blue = (x * 11 + y * 5) & 0xFF;
            red | (green << 8) | (blue << 16)
        })
        .collect()
}

/// Runs the shader smoke check: identity for `None`, determinism and a hash change for every
/// other effect, then prints the measured per-frame cost on a full-size frame.
pub fn smoke() -> Result<(), String> {
    const WIDTH: usize = 240;
    const HEIGHT: usize = 160;
    const ITERATIONS: u32 = 20;

    let base = test_frame(WIDTH, HEIGHT);
    let base_hash = frame_hash(&base);
    let mut processor = Processor::new();
    let mut untouched = base.clone();
    processor.apply(Effect::None, 70, &mut untouched, WIDTH, HEIGHT);
    if untouched != base {
        return Err("Effect::None changed the framebuffer".to_owned());
    }

    let mut report = Vec::new();
    for effect in Effect::ALL {
        if effect == Effect::None {
            continue;
        }
        let mut first = base.clone();
        processor.apply(effect, 70, &mut first, WIDTH, HEIGHT);
        let mut second = base.clone();
        processor.apply(effect, 70, &mut second, WIDTH, HEIGHT);
        if first != second {
            return Err(format!("{} is not deterministic", effect.label()));
        }
        let hash = frame_hash(&first);
        if hash == base_hash {
            return Err(format!("{} left the framebuffer unchanged", effect.label()));
        }

        // Measure the cost of the pass itself on an already-allocated full-size frame.
        let mut frame = base.clone();
        let start = std::time::Instant::now();
        for _ in 0..ITERATIONS {
            processor.apply(effect, 70, &mut frame, WIDTH, HEIGHT);
            std::hint::black_box(&frame);
        }
        let elapsed = start.elapsed();
        let micros = elapsed.as_secs_f64() * 1e6 / f64::from(ITERATIONS);
        report.push(format!("{} {micros:.0} us", effect.label()));
    }
    println!(
        "shaders: None identity, all effects deterministic on {WIDTH}x{HEIGHT}; cost per frame: {}",
        report.join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_is_byte_identical() {
        let mut frame = test_frame(32, 18);
        let original = frame.clone();
        Processor::new().apply(Effect::None, 100, &mut frame, 32, 18);
        assert_eq!(frame, original);
    }

    #[test]
    fn every_effect_is_deterministic_and_changes_the_frame() {
        let base = test_frame(32, 18);
        let base_hash = frame_hash(&base);
        let mut processor = Processor::new();
        for effect in Effect::ALL {
            if effect == Effect::None {
                continue;
            }
            let mut first = base.clone();
            processor.apply(effect, 70, &mut first, 32, 18);
            let mut second = base.clone();
            processor.apply(effect, 70, &mut second, 32, 18);
            assert_eq!(first, second, "{} is not deterministic", effect.label());
            assert_ne!(
                frame_hash(&first),
                base_hash,
                "{} did not change the frame",
                effect.label()
            );
        }
    }

    #[test]
    fn zero_intensity_is_a_no_op() {
        let base = test_frame(16, 9);
        let mut processor = Processor::new();
        for effect in [Effect::Scanlines, Effect::LcdGrid] {
            let mut frame = base.clone();
            processor.apply(effect, 0, &mut frame, 16, 9);
            assert_eq!(frame, base, "{} at 0% changed the frame", effect.label());
        }
    }

    #[test]
    fn keys_round_trip() {
        for effect in Effect::ALL {
            assert_eq!(Effect::parse(effect.key()), Some(effect));
        }
        assert_eq!(Effect::parse("unknown"), None);
    }
}
