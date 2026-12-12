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
pub mod debugger;
pub mod disasm;
pub mod gb;
pub mod gba;
pub mod input;
pub mod players;
pub mod video;

use std::path::{Path, PathBuf};

/// The final composite texture of the GBA OpenGL renderer, for the GL presenter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlFrame {
    /// The renderer's output texture (`RGB8`).
    pub texture: glow::Texture,
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
}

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
    /// `rewindEnable`; `main.c` enables the rewind buffer by default.
    pub rewind_enable: bool,
    /// `rewindBufferCapacity`, in frames.
    pub rewind_buffer_capacity: i32,
    /// `rewindBufferInterval`, in frames between snapshots.
    pub rewind_buffer_interval: i32,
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
            rewind_enable: true,
            rewind_buffer_capacity: 600,
            rewind_buffer_interval: 1,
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

    /// The video frame counter the cores advance at vblank, used by the debugger to stop its
    /// instruction-stepping loop at the frame boundary.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        match self {
            Self::Gba(runner) => runner.frame_counter(),
            Self::Gb(runner) => runner.frame_counter(),
        }
    }

    /// Applies the cheat codes once for the frame that just finished. The debugger's
    /// instruction-stepping frame loop calls this where [`Self::run_frame`] would.
    pub fn apply_cheats(&mut self) {
        match self {
            Self::Gba(runner) => runner.apply_cheats(),
            Self::Gb(runner) => runner.apply_cheats(),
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

    /// `_GBACoreLoadPatch`/`_GBCoreLoadPatch`: applies an IPS/UPS/BPS patch, then resets.
    pub fn apply_patch(&mut self, bytes: Vec<u8>) -> bool {
        match self {
            Self::Gba(runner) => runner.apply_patch(bytes),
            Self::Gb(runner) => runner.apply_patch(bytes),
        }
    }

    /// `core->stateSize()`: the fixed savestate length of the loaded core.
    #[must_use]
    pub const fn state_size(&self) -> usize {
        match self {
            Self::Gba(runner) => runner.state_size(),
            Self::Gb(runner) => runner.state_size(),
        }
    }

    /// `core->checksum(mCHECKSUM_CRC32)` as a host-endian word.
    pub fn crc32(&mut self) -> u32 {
        match self {
            Self::Gba(runner) => runner.crc32(),
            Self::Gb(runner) => runner.crc32(),
        }
    }

    /// The GBA GL output texture, when the GL renderer is installed.
    #[must_use]
    pub fn gl_frame(&self) -> Option<GlFrame> {
        match self {
            Self::Gba(runner) => runner.gl_frame(),
            Self::Gb(_) => None,
        }
    }

    /// Installs the ported GBA OpenGL renderer. Game Boy stays on the software renderer, as the
    /// C SDL frontend does.
    pub fn enable_gl(&mut self, gl: &'static glow::Context) -> Result<String, String> {
        match self {
            Self::Gba(runner) => runner.enable_gl(gl),
            Self::Gb(_) => Err("the GL renderer only covers Game Boy Advance".to_owned()),
        }
    }

    /// Releases the GL renderer's objects while its context is current.
    pub fn disable_gl(&mut self) {
        if let Self::Gba(runner) = self {
            runner.disable_gl();
        }
    }

    /// `core->busRead8` for the CLI debugger.
    pub fn bus_read8(&mut self, address: u32) -> u8 {
        match self {
            Self::Gba(runner) => runner.bus_read8(address) as u8,
            Self::Gb(runner) => runner.bus_read8(address) as u8,
        }
    }

    pub fn bus_read16(&mut self, address: u32) -> u16 {
        match self {
            Self::Gba(runner) => runner.bus_read16(address) as u16,
            Self::Gb(runner) => runner.bus_read16(address) as u16,
        }
    }

    pub fn bus_read32(&mut self, address: u32) -> u32 {
        match self {
            Self::Gba(runner) => runner.bus_read32(address),
            Self::Gb(runner) => runner.bus_read32(address),
        }
    }

    pub fn bus_write8(&mut self, address: u32, value: u8) {
        match self {
            Self::Gba(runner) => runner.bus_write8(address, u32::from(value)),
            Self::Gb(runner) => runner.bus_write8(address, u32::from(value)),
        }
    }

    pub fn bus_write16(&mut self, address: u32, value: u16) {
        match self {
            Self::Gba(runner) => runner.bus_write16(address, u32::from(value)),
            Self::Gb(runner) => runner.bus_write16(address, u32::from(value)),
        }
    }

    pub fn bus_write32(&mut self, address: u32, value: u32) {
        match self {
            Self::Gba(runner) => runner.bus_write32(address, value),
            Self::Gb(runner) => runner.bus_write32(address, value),
        }
    }

    pub fn raw_read8(&mut self, address: u32, segment: i32) -> u8 {
        match self {
            Self::Gba(runner) => runner.raw_read8(address, segment) as u8,
            Self::Gb(runner) => runner.raw_read8(address, segment) as u8,
        }
    }

    pub fn raw_read16(&mut self, address: u32, segment: i32) -> u16 {
        match self {
            Self::Gba(runner) => runner.raw_read16(address, segment) as u16,
            Self::Gb(runner) => runner.raw_read16(address, segment) as u16,
        }
    }

    pub fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        match self {
            Self::Gba(runner) => runner.raw_read32(address, segment),
            Self::Gb(runner) => runner.raw_read32(address, segment),
        }
    }

    pub fn raw_write8(&mut self, address: u32, segment: i32, value: u8) {
        match self {
            Self::Gba(runner) => runner.raw_write8(address, segment, u32::from(value)),
            Self::Gb(runner) => runner.raw_write8(address, segment, u32::from(value)),
        }
    }

    pub fn raw_write16(&mut self, address: u32, segment: i32, value: u16) {
        match self {
            Self::Gba(runner) => runner.raw_write16(address, segment, u32::from(value)),
            Self::Gb(runner) => runner.raw_write16(address, segment, u32::from(value)),
        }
    }

    pub fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        match self {
            Self::Gba(runner) => runner.raw_write32(address, segment, value),
            Self::Gb(runner) => runner.raw_write32(address, segment, value),
        }
    }

    /// `core->step`: one instruction.
    pub fn step(&mut self) {
        match self {
            Self::Gba(runner) => runner.step(),
            Self::Gb(runner) => runner.step(),
        }
    }

    pub fn read_register(&mut self, name: &str) -> Option<i32> {
        match self {
            Self::Gba(runner) => runner.read_register(name),
            Self::Gb(runner) => runner.read_register(name),
        }
    }

    pub fn write_register(&mut self, name: &str, value: i32) -> bool {
        match self {
            Self::Gba(runner) => runner.write_register(name, value),
            Self::Gb(runner) => runner.write_register(name, value),
        }
    }

    /// Installs the tilt/gyro source on the GBA core.
    pub fn set_rotation_source(&mut self, source: Option<Box<dyn gba_core::RotationSource>>) {
        if let Self::Gba(runner) = self {
            runner.set_rotation_source(source);
        }
    }

    /// Installs the rumble sink on the loaded core.
    pub fn set_rumble(&mut self, sink: crate::RumbleSinkKind) {
        match (self, sink) {
            (Self::Gba(runner), crate::RumbleSinkKind::Gba(sink)) => {
                runner.set_rumble(Some(sink));
            }
            (Self::Gb(runner), crate::RumbleSinkKind::Gb(sink)) => {
                runner.set_rumble(Some(sink));
            }
            _ => {}
        }
    }
}

/// The core-specific rumble sinks `mgba-sdl` can install.
pub enum RumbleSinkKind {
    /// A Game Boy Advance sink (`gba_core::Rumble`).
    Gba(Box<dyn gba_core::Rumble>),
    /// A Game Boy sink (`gb_machine::Rumble`).
    Gb(Box<dyn gb_machine::Rumble>),
}

impl rewind::CoreState for Core {
    fn state_size(&self) -> usize {
        Core::state_size(self)
    }

    fn save_state(&mut self, state: &mut [u8]) {
        let bytes = Core::save_state(self);
        let count = bytes.len().min(state.len());
        state[..count].copy_from_slice(&bytes[..count]);
        state[count..].fill(0);
    }

    fn load_state(&mut self, state: &[u8]) -> bool {
        Core::load_state(self, state)
    }
}

/// Applies an IPS/UPS/BPS patch to a ROM image through the ported `patch` crate.
///
/// This is `mArgumentsApplyFileLoads`'s `core->loadPatch` step, done before the machine is
/// created so the ROM geometry is initialised from the patched image.
pub fn apply_patch(rom: Vec<u8>, patch_bytes: &[u8]) -> Result<Vec<u8>, patch::PatchError> {
    let patch = patch::Patch::load(patch_bytes)?;
    let output_size = patch.output_size(rom.len());
    if output_size == 0 {
        return Err(patch::PatchError::SizeMismatch);
    }
    patch.apply(&rom, output_size)
}

/// `mCoreAutoloadPatch`: the patch next to the ROM.
///
/// The C core tries `core->dirs.patch` (the ROM's directory) with `dirs.baseName` (the file stem)
/// and the suffixes `.bps`, `.ups`, `.ips`, in that order, returning the first that opens. An
/// explicit `-p` replaces this lookup entirely.
#[must_use]
pub fn autoload_patch(rom: &str) -> Option<PathBuf> {
    let path = Path::new(rom);
    let stem = path.file_stem()?;
    [".bps", ".ups", ".ips"].into_iter().find_map(|suffix| {
        let candidate = path.with_file_name(format!("{}{}", stem.to_string_lossy(), suffix));
        candidate.is_file().then_some(candidate)
    })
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
    fn autoload_patch_prefers_bps_then_ups_then_ips() {
        let directory = std::env::temp_dir().join(format!(
            "mgba-sdl-autoload-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&directory).expect("temp directory");
        let rom = directory.join("game.gba");
        let ips = directory.join("game.ips");
        let ups = directory.join("game.ups");
        let bps = directory.join("game.bps");
        std::fs::write(&rom, b"rom").expect("write rom");
        std::fs::write(&ips, b"ips").expect("write ips");
        assert_eq!(autoload_patch(rom.to_str().unwrap()), Some(ips.clone()));
        std::fs::write(&ups, b"ups").expect("write ups");
        assert_eq!(autoload_patch(rom.to_str().unwrap()), Some(ups.clone()));
        std::fs::write(&bps, b"bps").expect("write bps");
        assert_eq!(autoload_patch(rom.to_str().unwrap()), Some(bps));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn autoload_patch_ignores_the_rom_extension_and_missing_siblings() {
        let directory = std::env::temp_dir().join(format!(
            "mgba-sdl-autoload-none-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&directory).expect("temp directory");
        let rom = directory.join("no-patch.gb");
        std::fs::write(&rom, b"rom").expect("write rom");
        // `no-patch.gb.ips` is not a sibling: the suffix replaces the extension.
        std::fs::write(directory.join("no-patch.gb.ips"), b"ips").expect("write decoy");
        assert_eq!(autoload_patch(rom.to_str().unwrap()), None);
        std::fs::write(directory.join("no-patch.ips"), b"ips").expect("write ips");
        assert_eq!(
            autoload_patch(rom.to_str().unwrap()),
            Some(directory.join("no-patch.ips"))
        );
        let _ = std::fs::remove_dir_all(&directory);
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
