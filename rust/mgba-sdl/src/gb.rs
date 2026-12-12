//! Game Boy / Game Boy Color machine wiring for the SDL2 frontend.
//! The machine is [`gb_core::GbCore`] over `gb-machine`, with the ported software renderer
//! (`gb_software_renderer`) installed as the video unit's [`Renderer`]. That is the same seam
//! `mgba-pure` drives: `gb_video` calls the renderer for register/palette writes, VRAM/OAM
//! mirrors, partial scanlines and frame ends, and the finished 160x144 (or 256x224 SGB) frame is
//! read back with [`Renderer::get_pixels`].

use gb_core::{File, FsPlatform, GbCore, Rumble, SeekWhence, Sync};
use gb_machine::{Renderer, RendererHandle};
use gb_software_renderer as sw;
use gb_video::{GbModel as VideoModel, SgbMemory, VideoRenderer};

use crate::Options;

/// The renderer the video unit drives: the ported GB software renderer behind the machine seam.
struct SoftwareRenderer {
    renderer: sw::Renderer<sw::OwnedMemory>,
}

impl SoftwareRenderer {
    fn new(model: sw::GbModel, borders: bool) -> Self {
        Self {
            renderer: sw::Renderer::new(model, borders, sw::OwnedMemory::new()),
        }
    }
}

impl VideoRenderer for SoftwareRenderer {
    fn init(&mut self, model: VideoModel, borders: bool) {
        self.renderer.init(sw::GbModel(model.0), borders);
        let memory = self.renderer.memory_mut();
        memory.vram.fill(0);
        memory.oam.fill(0);
    }

    fn write_video_register(&mut self, address: u16, value: u8) -> u8 {
        self.renderer.write_video_register(address, value)
    }

    fn write_sgb_packet(&mut self, data: &[u8]) {
        self.renderer.write_sgb_packet(data);
    }

    fn write_vram(&mut self, address: u16) {
        self.renderer.write_vram(address);
    }

    fn write_oam(&mut self, oam: u16) {
        self.renderer.write_oam(oam);
    }

    fn write_palette(&mut self, index: i32, value: u16) {
        self.renderer.write_palette(index, value);
    }

    fn draw_range(&mut self, start_x: i32, end_x: i32, y: i32) {
        self.renderer.draw_range(start_x, end_x, y);
    }

    fn finish_scanline(&mut self, y: i32) {
        self.renderer.finish_scanline(y);
    }

    fn finish_frame(&mut self) {
        self.renderer.finish_frame();
    }

    fn enable_sgb_border(&mut self, enable: bool) {
        self.renderer.enable_sgb_border(enable);
    }

    fn set_sgb_render_mode(&mut self, mode: i32) {
        self.renderer.sgb_render_mode = mode;
    }
}

impl Renderer for SoftwareRenderer {
    fn get_pixels(&self) -> (usize, &[u32]) {
        let (pixels, stride) = self.renderer.get_pixels();
        (stride, pixels)
    }

    fn sync_vram(&mut self, offset: usize, value: u8) {
        if let Some(byte) = self.renderer.memory_mut().vram.get_mut(offset) {
            *byte = value;
        }
    }

    fn sync_oam(&mut self, offset: usize, value: u8) {
        if let Some(byte) = self.renderer.memory_mut().oam.get_mut(offset) {
            *byte = value;
        }
    }

    fn sync_memory(&mut self, vram: &[u8], oam: &[u8]) {
        let memory = self.renderer.memory_mut();
        let vram_len = memory.vram.len().min(vram.len());
        memory.vram[..vram_len].copy_from_slice(&vram[..vram_len]);
        let oam_len = memory.oam.len().min(oam.len());
        memory.oam[..oam_len].copy_from_slice(&oam[..oam_len]);
    }

    fn sync_sgb_memory(&mut self, sgb: &SgbMemory) {
        let memory = self.renderer.memory_mut();
        copy_sgb_block(&mut memory.sgb_char_ram, sgb.char_ram.as_deref());
        copy_sgb_block(&mut memory.sgb_map_ram, sgb.map_ram.as_deref());
        copy_sgb_block(&mut memory.sgb_pal_ram, sgb.pal_ram.as_deref());
        copy_sgb_block(
            &mut memory.sgb_attribute_files,
            sgb.attribute_files.as_deref(),
        );
        copy_sgb_block(&mut memory.sgb_attributes, sgb.attributes.as_deref());
    }

    fn drain_sgb_transfer(&mut self, sgb: &mut SgbMemory) -> bool {
        let renderer = &mut self.renderer;
        if renderer.take_sgb_transfer_dirty() {
            let memory = renderer.memory();
            store_sgb_block(&mut sgb.char_ram, &memory.sgb_char_ram);
            store_sgb_block(&mut sgb.map_ram, &memory.sgb_map_ram);
            store_sgb_block(&mut sgb.pal_ram, &memory.sgb_pal_ram);
            store_sgb_block(&mut sgb.attribute_files, &memory.sgb_attribute_files);
            store_sgb_block(&mut sgb.attributes, &memory.sgb_attributes);
        }
        renderer.sgb_transfer_active()
    }
}

fn copy_sgb_block(target: &mut [u8], source: Option<&[u8]>) {
    match source {
        Some(source) => {
            let len = target.len().min(source.len());
            target[..len].copy_from_slice(&source[..len]);
            target[len..].fill(0);
        }
        None => target.fill(0),
    }
}

fn store_sgb_block(target: &mut Option<Vec<u8>>, source: &[u8]) {
    match target {
        Some(block) if block.len() == source.len() => block.copy_from_slice(source),
        _ => *target = Some(source.to_vec()),
    }
}

/// `struct mCoreSync` for a single-threaded frontend.
struct LocalSync;

impl Sync for LocalSync {}

/// `struct mRumble` sink that ignores the motor.
struct NullRumble;

impl Rumble for NullRumble {
    fn integrate(&mut self, _samples: u32) {}
}

/// A byte-vector [`File`] for the core's boxed-file entry points.
struct VecFile {
    data: Vec<u8>,
    position: usize,
}

impl VecFile {
    fn new(data: Vec<u8>) -> Self {
        Self { data, position: 0 }
    }
}

impl File for VecFile {
    fn size(&mut self) -> i64 {
        self.data.len() as i64
    }

    fn seek(&mut self, offset: i64, whence: SeekWhence) -> i64 {
        let base = match whence {
            SeekWhence::Start => 0,
            SeekWhence::Current => self.position as i64,
            SeekWhence::End => self.data.len() as i64,
        };
        let target = base.saturating_add(offset);
        if target < 0 {
            return -1;
        }
        self.position = target as usize;
        target
    }

    fn read(&mut self, buffer: &mut [u8]) -> usize {
        let available = self.data.len().saturating_sub(self.position);
        let count = available.min(buffer.len());
        buffer[..count].copy_from_slice(&self.data[self.position..self.position + count]);
        self.position += count;
        count
    }
}

/// The Game Boy machine the libretro core drives.
pub struct GbRunner {
    core: GbCore,
    renderer: RendererHandle,
    cheats: crate::cheats::GbCheats,
}

impl GbRunner {
    /// Creates the machine, loads `rom` and resets it.
    ///
    /// `options.bios` is the explicit `--bios` path; `GbCore::reset` also probes the configured
    /// `gb.bios`/`sgb.bios`/`gbc.bios` keys and the frontend configuration directory, so a
    /// missing image falls back to the HLE boot sequence exactly like the C core.
    pub fn new(rom: Vec<u8>, options: &Options) -> Result<Self, String> {
        let mut core = GbCore::with_platform(Box::new(FsPlatform));
        core.set_options(options.core_options());
        if !core.init() {
            return Err("GB core initialisation failed".to_owned());
        }

        // `_GBCoreLoadConfig` model keys: the reset picks one based on the cartridge header.
        for key in [
            "gb.model",
            "sgb.model",
            "cgb.model",
            "cgb.hybridModel",
            "cgb.sgbModel",
        ] {
            core.config_mut()
                .set_value(key, options.gb_model.as_deref());
        }
        core.config_mut().set_value(
            "sgb.borders",
            Some(if options.sgb_borders { "1" } else { "0" }),
        );
        for (key, value) in &options.overrides {
            core.config_mut().set_value(key, Some(value));
        }

        let renderer = {
            let Some(mut system) = core.system_mut() else {
                return Err("GB core has no machine after init".to_owned());
            };
            system.video.sgb_borders = options.sgb_borders;
            let model = sw::GbModel(system.model.0);
            let borders = system.video.sgb_borders;
            system.set_renderer(Box::new(SoftwareRenderer::new(model, borders)));
            system.renderer_handle()
        };
        core.set_sync(Some(Box::new(LocalSync)));
        core.set_rumble(Some(Box::new(NullRumble)));

        if !core.load_rom(Box::new(VecFile::new(rom))) {
            return Err("failed to load Game Boy ROM".to_owned());
        }

        core.reset();
        Ok(Self {
            core,
            renderer,
            cheats: crate::cheats::GbCheats::new(),
        })
    }

    /// Runs one frame.
    pub fn run_frame(&mut self) {
        self.core.run_frame();
        self.cheats.apply(&mut self.core);
    }

    /// The video frame counter the debugger uses to detect a completed frame while stepping.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.core.frame_counter()
    }

    /// Applies the cheat codes for the frame that just finished.
    pub fn apply_cheats(&mut self) {
        self.cheats.apply(&mut self.core);
    }

    pub fn set_keys(&mut self, keys: u32) {
        self.core.set_keys(keys);
    }

    /// The visible frame size (`GBVideoCurrentVideoSize`).
    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        self.core.current_video_size()
    }

    /// `core->frequency(core) / core->frameCycles(core)`.
    #[must_use]
    pub fn fps(&self) -> f64 {
        f64::from(self.core.frequency()) / f64::from(self.core.frame_cycles())
    }

    #[must_use]
    pub fn audio_rate(&self) -> u32 {
        self.core.audio_sample_rate()
    }

    /// Appends the pending stereo samples, interleaved.
    pub fn drain_audio(&mut self, out: &mut Vec<i16>) {
        if let Some(mut system) = self.core.system_mut() {
            for sample in system.audio_buffer.drain(..) {
                out.push(sample.left);
                out.push(sample.right);
            }
        }
    }

    /// Calls `f` with the renderer's `(stride, pixels)`.
    pub fn with_pixels<R>(&self, f: impl FnOnce(usize, &[u32]) -> R) -> R {
        let guard = self.renderer.borrow();
        match guard.as_ref() {
            Some(renderer) => {
                let (stride, pixels) = renderer.get_pixels();
                f(stride, pixels)
            }
            None => f(0, &[]),
        }
    }

    pub fn reset(&mut self) {
        self.core.reset();
    }

    /// `_GBCoreLoadPatch`, through the ported `patch` crate.
    pub fn apply_patch(&mut self, bytes: Vec<u8>) -> bool {
        if !self.core.load_patch(&mut VecFile::new(bytes)) {
            return false;
        }
        self.reset();
        true
    }

    /// `_GBCoreStateSize`.
    #[must_use]
    pub const fn state_size(&self) -> usize {
        self.core.state_size()
    }

    /// `_GBCoreChecksum(mCHECKSUM_CRC32)`.
    #[must_use]
    pub fn crc32(&mut self) -> u32 {
        let bytes = self.core.checksum(gb_core::ChecksumType::Crc32);
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    pub fn save_state(&mut self) -> Vec<u8> {
        self.core.save_state()
    }

    pub fn load_state(&mut self, state: &[u8]) -> bool {
        if !self.core.load_state(state) {
            return false;
        }
        self.sync_renderer();
        true
    }

    /// `mCore::busRead8`/`busRead16`/`busRead32` for the CLI debugger.
    pub fn bus_read8(&mut self, address: u32) -> u32 {
        self.core.bus_read8(address)
    }

    pub fn bus_read16(&mut self, address: u32) -> u32 {
        self.core.bus_read16(address)
    }

    pub fn bus_read32(&mut self, address: u32) -> u32 {
        self.core.bus_read32(address)
    }

    pub fn bus_write8(&mut self, address: u32, value: u32) {
        self.core.bus_write8(address, value as u8);
    }

    pub fn bus_write16(&mut self, address: u32, value: u32) {
        self.core.bus_write16(address, value as u16);
    }

    pub fn bus_write32(&mut self, address: u32, value: u32) {
        self.core.bus_write32(address, value);
    }

    pub fn raw_read8(&mut self, address: u32, segment: i32) -> u32 {
        self.core.raw_read8(address, segment)
    }

    pub fn raw_read16(&mut self, address: u32, segment: i32) -> u32 {
        self.core.raw_read16(address, segment)
    }

    pub fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        self.core.raw_read32(address, segment)
    }

    pub fn raw_write8(&mut self, address: u32, segment: i32, value: u32) {
        self.core.raw_write8(address, segment, value as u8);
    }

    pub fn raw_write16(&mut self, address: u32, segment: i32, value: u32) {
        self.core.raw_write16(address, segment, value as u16);
    }

    pub fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        self.core.raw_write32(address, segment, value);
    }

    pub fn step(&mut self) {
        self.core.step();
    }

    pub fn read_register(&mut self, name: &str) -> Option<i32> {
        self.core.read_register(name)
    }

    pub fn write_register(&mut self, name: &str, value: i32) -> bool {
        self.core.write_register(name, value)
    }

    /// `mPERIPH_RUMBLE`: installs the rumble sink.
    pub fn set_rumble(&mut self, sink: Option<Box<dyn gb_machine::Rumble>>) {
        self.core.set_rumble(sink);
    }

    /// Refills the renderer's VRAM/OAM mirrors after a state load.
    fn sync_renderer(&self) {
        let Some(system) = self.core.system() else {
            return;
        };
        if let Some(renderer) = self.renderer.borrow_mut().as_mut() {
            renderer.sync_memory(&system.vram, &system.oam);
            renderer.sync_sgb_memory(&system.video.sgb);
        }
    }

    /// Sets the master mute and volume (`opts.mute` / `opts.volume`).
    pub fn set_mute(&mut self, mute: bool) {
        let mut options = self.core.options().clone();
        options.mute = mute;
        self.core.set_options(options);
    }

    pub fn cheat_set(&mut self, enabled: bool, code: &str) {
        self.cheats.set(&mut self.core, enabled, code);
    }

    pub fn cheat_reset(&mut self) {
        self.cheats.reset();
    }
}
