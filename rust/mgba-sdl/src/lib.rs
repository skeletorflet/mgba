//! Core wiring and host services for the SDL2 frontend.
//!
//! The machine layer reuses the ported cores ([`gba_core`], [`gb_core`]) and their software
//! renderers exactly like the other Rust frontends: [`gba::GbaRunner`] and [`gb::GbRunner`]
//! assemble the board, install the rasterizer behind the video unit's sink seam and supply the
//! CPU executor the core leaves to its host. [`Core`] selects one from the ROM image and exposes
//! the per-frame interface the SDL loop needs.
//!
//! The frontend adds the parts the C SDL port owns: command-line parsing ([`cli`]), input
//! mapping ([`input`]), savestates (through the ported serializers), PNG screenshots (through
//! [`util_image`]) and cheat-file loading.

pub mod audio;
pub mod cheats;
pub mod cli;
pub mod gb;
pub mod gba;
pub mod input;
pub mod video;

use std::path::Path;

/// Options the runners consume, resolved from the command line by [`cli`].
#[derive(Clone, Debug)]
pub struct Options {
    /// `--bios`/`-b`: explicit BIOS image path.
    pub bios: Option<String>,
    /// `useBios`; the SDL frontend enables BIOS use by default.
    pub use_bios: bool,
    /// `skipBios`.
    pub skip_bios: bool,
    /// `gb.model`/`gbc.model` override (`None` autodetects from the cartridge header).
    pub gb_model: Option<String>,
    /// `sgb.borders`.
    pub sgb_borders: bool,
    /// `opts.volume`, `0..=0x100`.
    pub volume: i32,
    /// `opts.mute`.
    pub mute: bool,
    /// `opts.frameskip`.
    pub frameskip: i32,
    /// `-C OPTION=VALUE` pairs, applied to the core configuration.
    pub overrides: Vec<(String, String)>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            bios: None,
            use_bios: true,
            skip_bios: false,
            gb_model: None,
            sgb_borders: true,
            volume: 0x100,
            mute: false,
            frameskip: 0,
            overrides: Vec::new(),
        }
    }
}

impl Options {
    /// The `core-config` option struct the Game Boy core consumes.
    #[must_use]
    pub fn core_options(&self) -> gb_core::CoreOptions {
        gb_core::CoreOptions {
            bios: self.bios.clone(),
            use_bios: self.use_bios,
            skip_bios: self.skip_bios,
            volume: self.volume,
            mute: self.mute,
            frameskip: self.frameskip,
            ..gb_core::CoreOptions::default()
        }
    }
}

/// Normalises the Game Boy model names accepted on the command line.
///
/// Both the libretro option spellings (`"Game Boy"`) and the core configuration values
/// (`"DMG"`) are accepted, so `-C gb.model=DMG` and `-C gb.model="Game Boy"` behave alike.
#[must_use]
pub fn gb_model_name(option: &str) -> Option<&'static str> {
    match option {
        "Game Boy" | "DMG" => Some("DMG"),
        "Super Game Boy" | "SGB" => Some("SGB"),
        "Game Boy Color" | "CGB" => Some("CGB"),
        "Super Game Boy Color" | "SCGB" => Some("SCGB"),
        "Game Boy Advance" | "AGB" => Some("AGB"),
        _ => None,
    }
}

/// A loaded machine.
pub enum Core {
    Gba(Box<gba::GbaRunner>),
    Gb(Box<gb::GbRunner>),
}

impl Core {
    /// Loads `rom` into the GBA or GB machine, choosing from the ROM header like `mCoreFind`.
    pub fn load(rom: Vec<u8>, options: &Options) -> Result<Self, String> {
        if rom.is_empty() {
            return Err("empty ROM".to_owned());
        }
        if gba::is_rom(&rom) {
            Ok(Self::Gba(Box::new(gba::GbaRunner::new(rom, options)?)))
        } else {
            Ok(Self::Gb(Box::new(gb::GbRunner::new(rom, options)?)))
        }
    }

    pub fn run_frame(&mut self) {
        match self {
            Self::Gba(runner) => runner.run_frame(),
            Self::Gb(runner) => runner.run_frame(),
        }
    }

    pub fn set_keys(&mut self, keys: u32) {
        match self {
            Self::Gba(runner) => runner.set_keys(keys),
            Self::Gb(runner) => runner.set_keys(keys),
        }
    }

    pub fn reset(&mut self) {
        match self {
            Self::Gba(runner) => runner.reset(),
            Self::Gb(runner) => runner.reset(),
        }
    }

    /// Visible frame size (`mCore::currentVideoSize`).
    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Gba(runner) => runner.dimensions(),
            Self::Gb(runner) => runner.dimensions(),
        }
    }

    /// The largest frame the renderer can produce; the streaming texture is sized for it.
    #[must_use]
    pub fn max_dimensions(&self) -> (u32, u32) {
        match self {
            Self::Gba(_) => (240, 160),
            Self::Gb(_) => (256, 224),
        }
    }

    #[must_use]
    pub fn fps(&self) -> f64 {
        match self {
            Self::Gba(runner) => runner.fps(),
            Self::Gb(runner) => runner.fps(),
        }
    }

    #[must_use]
    pub fn audio_rate(&self) -> u32 {
        match self {
            Self::Gba(runner) => runner.audio_rate(),
            Self::Gb(runner) => runner.audio_rate(),
        }
    }

    /// Appends the pending interleaved stereo samples.
    pub fn drain_audio(&mut self, out: &mut Vec<i16>) {
        match self {
            Self::Gba(runner) => runner.drain_audio(out),
            Self::Gb(runner) => runner.drain_audio(out),
        }
    }

    /// Calls `f` with the renderer's `(stride, pixels)`.
    pub fn with_pixels<R>(&self, f: impl FnOnce(usize, &[u32]) -> R) -> R {
        match self {
            Self::Gba(runner) => runner.with_pixels(f),
            Self::Gb(runner) => runner.with_pixels(f),
        }
    }

    pub fn save_state(&mut self) -> Vec<u8> {
        match self {
            Self::Gba(runner) => runner.save_state(),
            Self::Gb(runner) => runner.save_state(),
        }
    }

    pub fn load_state(&mut self, state: &[u8]) -> bool {
        match self {
            Self::Gba(runner) => runner.load_state(state),
            Self::Gb(runner) => runner.load_state(state),
        }
    }

    pub fn set_mute(&mut self, mute: bool) {
        match self {
            Self::Gba(runner) => runner.set_mute(mute),
            Self::Gb(runner) => runner.set_mute(mute),
        }
    }

    pub fn cheat_set(&mut self, enabled: bool, code: &str) {
        match self {
            Self::Gba(runner) => runner.cheat_set(enabled, code),
            Self::Gb(runner) => runner.cheat_set(enabled, code),
        }
    }

    pub fn cheat_reset(&mut self) {
        match self {
            Self::Gba(runner) => runner.cheat_reset(),
            Self::Gb(runner) => runner.cheat_reset(),
        }
    }
}

/// Quantises one `0x00BBGGRR` renderer pixel to RGB565 and expands it back to 8-bit channels.
///
/// The cinema baselines are compared after the same 5/6/5 quantisation, so a screenshot written
/// through this conversion matches the C recorder exactly (0 differing pixels).
#[must_use]
pub fn quantise_rgb565(rgb: u32) -> u32 {
    let r = (rgb & 0xFF) >> 3;
    let g = ((rgb >> 8) & 0xFF) >> 2;
    let b = ((rgb >> 16) & 0xFF) >> 3;
    let expanded = |value: u32, bits: u32| (value << (8 - bits)) | (value >> (2 * bits - 8));
    expanded(r, 5) | (expanded(g, 6) << 8) | (expanded(b, 5) << 16)
}

/// Converts the renderer frame to RGB565 bytes for the streaming texture.
///
/// `out` is `texture_width * texture_height * 2` bytes; rows beyond the visible frame are zeroed
/// so a smaller mode (a Game Boy's 160x144 inside the 256x224 texture) leaves no stale pixels.
pub fn frame_to_rgb565(
    pixels: &[u32],
    stride: usize,
    width: usize,
    height: usize,
    texture_width: usize,
    texture_height: usize,
    out: &mut Vec<u8>,
) {
    out.clear();
    out.resize(texture_width * texture_height * 2, 0);
    if stride < width || pixels.len() < stride * height {
        return;
    }
    for y in 0..height {
        let source = &pixels[y * stride..y * stride + width];
        let row = &mut out[y * texture_width * 2..][..width * 2];
        for (x, &color) in source.iter().enumerate() {
            let value = quantise_rgb565(color);
            let r = ((value & 0xFF) >> 3) as u16;
            let g = (((value >> 8) & 0xFF) >> 2) as u16;
            let b = (((value >> 16) & 0xFF) >> 3) as u16;
            let packed = (r << 11) | (g << 5) | b;
            row[x * 2..x * 2 + 2].copy_from_slice(&packed.to_ne_bytes());
        }
    }
}

/// Writes the visible frame as a PNG, quantised the same way as [`frame_to_rgb565`].
pub fn save_frame_png(
    path: &Path,
    pixels: &[u32],
    stride: usize,
    width: u32,
    height: u32,
) -> Result<(), String> {
    use util_image::ColorFormat;

    let (Ok(width_usize), Ok(height_usize)) = (usize::try_from(width), usize::try_from(height))
    else {
        return Err("frame dimensions do not fit usize".to_owned());
    };
    if stride < width_usize || pixels.len() < stride * height_usize {
        return Err(format!(
            "frame buffer is {} pixels but {}x{} needs {}",
            pixels.len(),
            width,
            height,
            stride * height_usize
        ));
    }
    let mut image = util_image::Image::new(width, height, ColorFormat::Rgb8)
        .ok_or_else(|| "cannot allocate screenshot".to_owned())?;
    let image_stride = image.stride() as usize;
    let data = image.data_mut();
    for y in 0..height_usize {
        for x in 0..width_usize {
            let rgb = quantise_rgb565(pixels[y * stride + x]);
            let offset = (y * image_stride + x) * 3;
            // `ColorFormat::Rgb8` stores the packed colour little-endian (`0x00BBGGRR`), and
            // `encode_png` reorders it to PNG's R,G,B; write the packed bytes.
            data[offset] = ((rgb >> 16) & 0xFF) as u8;
            data[offset + 1] = ((rgb >> 8) & 0xFF) as u8;
            data[offset + 2] = (rgb & 0xFF) as u8;
        }
    }
    let file = std::fs::File::create(path)
        .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
    util_image::encode_png(&image, std::io::BufWriter::new(file))
        .map_err(|error| format!("cannot write {}: {error:?}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb565_quantisation_round_trips_the_top_bits() {
        for color in [0x00FF_FFFFu32, 0x0012_3456, 0x0000_00F8, 0x00F8_0000] {
            let quantised = quantise_rgb565(color);
            let r = (quantised & 0xFF) >> 3;
            let g = ((quantised >> 8) & 0xFF) >> 2;
            let b = ((quantised >> 16) & 0xFF) >> 3;
            assert_eq!(r, (color & 0xFF) >> 3);
            assert_eq!(g, ((color >> 8) & 0xFF) >> 2);
            assert_eq!(b, ((color >> 16) & 0xFF) >> 3);
        }
    }

    #[test]
    fn frame_conversion_keeps_pitch_and_clears_padding() {
        let pixels = [0x00FF_FFFFu32, 0x0000_00FF, 0x0000_0000, 0x00FF_0000];
        let mut out = Vec::new();
        frame_to_rgb565(&pixels, 2, 2, 2, 3, 2, &mut out);
        assert_eq!(out.len(), 3 * 2 * 2);
        assert_eq!(u16::from_ne_bytes([out[0], out[1]]), 0xFFFF);
        assert_eq!(u16::from_ne_bytes([out[2], out[3]]), 0xF800);
        // Padding column and no row is left over.
        assert_eq!(&out[4..6], &[0, 0]);
        assert_eq!(&out[10..12], &[0, 0]);
    }
}
