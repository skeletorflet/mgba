//! A libretro core over the pure-Rust mGBA ports.
//!
//! The exported C entry points ([`api`]) drive [`Core`], which selects [`gba::GbaRunner`] or
//! [`gb::GbRunner`] from the ROM image. Both runners use the ported software renderers, so no
//! C mGBA code is linked. The crate builds as a `cdylib` (the libretro core) and as an `rlib`
//! (the integration harness).
//!
//! # Implemented environment commands
//!
//! | Command | Use |
//! | --- | --- |
//! | `SET_PIXEL_FORMAT` | RGB565 preferred, XRGB8888 fallback |
//! | `SET_INPUT_DESCRIPTORS` | A/B/Select/Start/directions/L/R |
//! | `GET_INPUT_BITMASKS` | use the bitmask input API when available |
//! | `SET_VARIABLES` | the core option subset in [`api::VARIABLES`] |
//! | `GET_VARIABLE` / `GET_VARIABLE_UPDATE` | option values and live reload |
//! | `GET_SYSTEM_DIRECTORY` | BIOS lookup (`gba_bios.bin`, `gb_bios.bin`, `gbc_bios.bin`, `sgb_bios.bin`) |
//! | `GET_SAVE_DIRECTORY` | recorded; the frontend owns save-RAM persistence |
//! | `SET_MEMORY_MAPS` | GBA/GB address-space descriptors |
//! | `SET_SYSTEM_AV_INFO` | emitted when the GBA audio rate changes |
//!
//! Streaming video/audio and input use the libretro callbacks; cheats go through the ported
//! `gba-cheats` / `gb-peripherals` devices.

#![allow(clippy::missing_safety_doc)]

pub mod api;
pub mod cheats;
pub mod ffi;
pub mod gb;
pub mod gba;

use std::cell::UnsafeCell;

/// `GBA_SIZE_*`-independent constant: a `RETRO_MEMDESC_CONST` descriptor flag.
pub const MEMDESC_CONST: u64 = ffi::RETRO_MEMDESC_CONST;

/// The pixel format the frontend accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Rgb565,
    Xrgb8888,
}

impl PixelFormat {
    #[must_use]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb565 => 2,
            Self::Xrgb8888 => 4,
        }
    }
}

/// One memory descriptor for `RETRO_ENVIRONMENT_SET_MEMORY_MAPS`.
#[derive(Clone, Copy, Debug)]
pub struct MemoryRegion {
    pub flags: u64,
    pub ptr: *mut u8,
    pub offset: usize,
    pub start: usize,
    pub select: usize,
    pub len: usize,
}

/// The core options the frontend exposes.
#[derive(Clone, Debug)]
pub struct Options {
    /// `mgba_gb_model`: `Autodetect` or one of the libretro model names.
    pub gb_model: String,
    /// `mgba_use_bios`.
    pub use_bios: bool,
    /// `mgba_skip_bios`.
    pub skip_bios: bool,
    /// `mgba_sgb_borders`.
    pub sgb_borders: bool,
    /// `mgba_audio_low_pass_filter`.
    pub audio_low_pass_filter: bool,
    /// `mgba_audio_low_pass_range`, in percent.
    pub audio_low_pass_range: i32,
    /// `mgba_allow_opposing_directions`.
    pub allow_opposing_directions: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            gb_model: "Autodetect".to_owned(),
            use_bios: true,
            skip_bios: false,
            sgb_borders: true,
            audio_low_pass_filter: false,
            audio_low_pass_range: 60,
            allow_opposing_directions: false,
        }
    }
}

/// A converted frame, ready for `retro_video_refresh_t`.
pub struct FrameBuffer {
    width: usize,
    height: usize,
    pitch: usize,
    format: PixelFormat,
    data: Vec<u8>,
}

impl FrameBuffer {
    #[must_use]
    pub fn new(format: PixelFormat) -> Self {
        Self {
            width: 0,
            height: 0,
            pitch: 0,
            format,
            data: Vec::new(),
        }
    }

    #[must_use]
    pub const fn width(&self) -> usize {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> usize {
        self.height
    }

    #[must_use]
    pub const fn pitch(&self) -> usize {
        self.pitch
    }

    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Converts a renderer frame (`0x00BBGGRR` pixels, `stride` pixels per row) into the
    /// negotiated frontend format, cropping to `width`x`height`.
    pub fn fill(&mut self, width: u32, height: u32, stride: usize, pixels: &[u32]) {
        let width = width as usize;
        let height = height as usize;
        let bpp = self.format.bytes_per_pixel();
        self.width = width;
        self.height = height;
        self.pitch = width * bpp;
        self.data.resize(self.pitch * height, 0);

        let usable = stride >= width && pixels.len() >= stride * height;
        if !usable {
            self.data.fill(0);
            return;
        }
        for y in 0..height {
            let source = &pixels[y * stride..y * stride + width];
            let row = &mut self.data[y * self.pitch..][..self.pitch];
            match self.format {
                PixelFormat::Rgb565 => {
                    for (x, &color) in source.iter().enumerate() {
                        let r = ((color & 0xFF) >> 3) as u16;
                        let g = (((color >> 8) & 0xFF) >> 2) as u16;
                        let b = (((color >> 16) & 0xFF) >> 3) as u16;
                        let value = (r << 11) | (g << 5) | b;
                        row[x * 2..x * 2 + 2].copy_from_slice(&value.to_ne_bytes());
                    }
                }
                PixelFormat::Xrgb8888 => {
                    for (x, &color) in source.iter().enumerate() {
                        let value =
                            ((color & 0xFF) << 16) | (color & 0x0000_FF00) | ((color >> 16) & 0xFF);
                        row[x * 4..x * 4 + 4].copy_from_slice(&value.to_ne_bytes());
                    }
                }
            }
        }
    }
}

/// The single-pole low-pass filter `retro_cheat_set`'s C counterpart applies.
#[derive(Default)]
struct LowPass {
    enabled: bool,
    range: i32,
    left: i32,
    right: i32,
}

impl LowPass {
    fn set(&mut self, enabled: bool, percent: i32) {
        self.enabled = enabled;
        self.range = (percent.clamp(0, 100) * 0x1_0000) / 100;
    }

    fn apply(&mut self, samples: &mut [i16]) {
        if !self.enabled || self.range <= 0 {
            return;
        }
        let factor_a = self.range;
        let factor_b = 0x1_0000 - factor_a;
        let mut left = self.left;
        let mut right = self.right;
        for pair in samples.as_chunks_mut::<2>().0 {
            left = (left * factor_a + i32::from(pair[0]) * factor_b) >> 16;
            right = (right * factor_a + i32::from(pair[1]) * factor_b) >> 16;
            pair[0] = left as i16;
            pair[1] = right as i16;
        }
        self.left = left;
        self.right = right;
    }
}

enum System {
    Gba(Box<gba::GbaRunner>),
    Gb(Box<gb::GbRunner>),
}

/// A loaded core instance.
pub struct Core {
    system: System,
    frame: FrameBuffer,
    audio: Vec<i16>,
    low_pass: LowPass,
}

impl Core {
    /// Loads `rom`, choosing GBA when `GBAIsROM` accepts it and Game Boy otherwise.
    pub fn load(
        rom: Vec<u8>,
        options: &Options,
        format: PixelFormat,
        system_dir: Option<&str>,
    ) -> Result<Self, String> {
        if rom.is_empty() {
            return Err("empty ROM".to_owned());
        }
        let mut core = if gba::is_rom(&rom) {
            Self {
                system: System::Gba(Box::new(gba::GbaRunner::new(rom, options, system_dir)?)),
                frame: FrameBuffer::new(format),
                audio: Vec::new(),
                low_pass: LowPass::default(),
            }
        } else {
            Self {
                system: System::Gb(Box::new(gb::GbRunner::new(rom, options, system_dir)?)),
                frame: FrameBuffer::new(format),
                audio: Vec::new(),
                low_pass: LowPass::default(),
            }
        };
        core.low_pass
            .set(options.audio_low_pass_filter, options.audio_low_pass_range);
        core.set_allow_opposing_directions(options.allow_opposing_directions);
        core.capture();
        Ok(core)
    }

    /// Runs one frame and converts its pixels and audio.
    pub fn run_frame(&mut self) {
        match &mut self.system {
            System::Gba(runner) => runner.run_frame(),
            System::Gb(runner) => runner.run_frame(),
        }
        self.capture();
        self.drain_audio();
    }

    fn capture(&mut self) {
        let (width, height) = self.dimensions();
        let frame = &mut self.frame;
        match &self.system {
            System::Gba(runner) => {
                runner.with_pixels(|stride, pixels| frame.fill(width, height, stride, pixels));
            }
            System::Gb(runner) => {
                runner.with_pixels(|stride, pixels| frame.fill(width, height, stride, pixels));
            }
        }
    }

    fn drain_audio(&mut self) {
        let audio = &mut self.audio;
        audio.clear();
        match &mut self.system {
            System::Gba(runner) => runner.drain_audio(audio),
            System::Gb(runner) => runner.drain_audio(audio),
        }
        let low_pass = &mut self.low_pass;
        low_pass.apply(audio);
    }

    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        match &self.system {
            System::Gba(runner) => runner.dimensions(),
            System::Gb(runner) => runner.dimensions(),
        }
    }

    #[must_use]
    pub fn max_dimensions(&self) -> (u32, u32) {
        match &self.system {
            System::Gba(_) => (240, 160),
            System::Gb(_) => (256, 224),
        }
    }

    #[must_use]
    pub fn fps(&self) -> f64 {
        match &self.system {
            System::Gba(runner) => runner.fps(),
            System::Gb(runner) => runner.fps(),
        }
    }

    #[must_use]
    pub fn audio_rate(&self) -> u32 {
        match &self.system {
            System::Gba(runner) => runner.audio_rate(),
            System::Gb(runner) => runner.audio_rate(),
        }
    }

    #[must_use]
    pub fn frame(&self) -> &FrameBuffer {
        &self.frame
    }

    /// The drained stereo samples, interleaved left/right.
    #[must_use]
    pub fn audio(&self) -> &[i16] {
        &self.audio
    }

    pub fn set_keys(&mut self, keys: u32) {
        match &mut self.system {
            System::Gba(runner) => runner.set_keys(keys),
            System::Gb(runner) => runner.set_keys(keys),
        }
    }

    pub fn reset(&mut self) {
        match &mut self.system {
            System::Gba(runner) => runner.reset(),
            System::Gb(runner) => runner.reset(),
        }
        self.capture();
    }

    pub fn save_state(&mut self) -> Vec<u8> {
        match &mut self.system {
            System::Gba(runner) => runner.save_state(),
            System::Gb(runner) => runner.save_state(),
        }
    }

    pub fn load_state(&mut self, state: &[u8]) -> bool {
        let loaded = match &mut self.system {
            System::Gba(runner) => runner.load_state(state),
            System::Gb(runner) => runner.load_state(state),
        };
        if loaded {
            self.capture();
            self.audio.clear();
        }
        loaded
    }

    /// `RETRO_MEMORY_SAVE_RAM` (pointer and size).
    pub fn save_ram(&mut self) -> Option<(*mut u8, usize)> {
        match &mut self.system {
            System::Gba(runner) => runner.save_ram(),
            System::Gb(runner) => runner.save_ram(),
        }
    }

    #[must_use]
    pub fn memory_regions(&mut self) -> Vec<MemoryRegion> {
        match &mut self.system {
            System::Gba(runner) => runner.memory_regions(),
            System::Gb(runner) => runner.memory_regions(),
        }
    }

    pub fn set_allow_opposing_directions(&mut self, allow: bool) {
        match &mut self.system {
            System::Gba(runner) => runner.set_allow_opposing_directions(allow),
            System::Gb(runner) => runner.set_allow_opposing_directions(allow),
        }
    }

    pub fn set_audio_low_pass(&mut self, enabled: bool, percent: i32) {
        self.low_pass.set(enabled, percent);
    }

    pub fn cheat_set(&mut self, enabled: bool, code: &str) {
        match &mut self.system {
            System::Gba(runner) => runner.cheat_set(enabled, code),
            System::Gb(runner) => runner.cheat_set(enabled, code),
        }
    }

    pub fn cheat_reset(&mut self) {
        match &mut self.system {
            System::Gba(runner) => runner.cheat_reset(),
            System::Gb(runner) => runner.cheat_reset(),
        }
    }

    #[must_use]
    pub fn cheat_operations(&self) -> usize {
        match &self.system {
            System::Gba(runner) => runner.cheat_operations(),
            System::Gb(runner) => runner.cheat_operations(),
        }
    }

    /// A bus read, used by the harness to observe cheat writes.
    pub fn bus_read8(&mut self, address: u32) -> u8 {
        match &mut self.system {
            System::Gba(runner) => runner.bus_read8(address),
            System::Gb(runner) => runner.bus_read8(address),
        }
    }
}

/// Joins a frontend directory and a file name with the platform separator.
#[must_use]
pub fn join_path(directory: &str, name: &str) -> String {
    let separator = if directory.ends_with(['/', '\\']) {
        ""
    } else {
        std::path::MAIN_SEPARATOR_STR
    };
    format!("{directory}{separator}{name}")
}

/// The global cell holding the one core instance.
///
/// Libretro cores are single-instance and the frontend drives every entry point from one thread;
/// the C core relies on the same assumptions. [`api`] documents the corresponding safety contract.
pub(crate) struct GlobalCell<T>(UnsafeCell<T>);

// SAFETY: the libretro ABI is single-threaded per core instance; access is serialised by the
// frontend (see the module docs in [`api`]).
unsafe impl<T> Sync for GlobalCell<T> {}

impl<T> GlobalCell<T> {
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    /// Returns the single instance.
    ///
    /// # Safety
    ///
    /// No other reference to the cell's contents may be live.
    #[allow(clippy::mut_from_ref)] // the cell is the owner; `get` is the only accessor
    pub unsafe fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }
}
