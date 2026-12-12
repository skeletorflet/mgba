//! Game Boy / Game Boy Color machine wiring for the libretro core.
//!
//! The machine is [`gb_core::GbCore`] over `gb-machine`, with the ported software renderer
//! (`gb_software_renderer`) installed as the video unit's [`Renderer`]. That is the same seam
//! `mgba-pure` drives: `gb_video` calls the renderer for register/palette writes, VRAM/OAM
//! mirrors, partial scanlines and frame ends, and the finished 160x144 (or 256x224 SGB) frame is
//! read back with [`Renderer::get_pixels`].

use gb_core::{CoreOptions, File, FsPlatform, GbCore, MemoryFile, Rumble, SeekWhence, Sync};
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

/// `GBModelToName` for the libretro model option.
fn model_name(option: &str) -> Option<&'static str> {
    match option {
        "Game Boy" => Some("DMG"),
        "Super Game Boy" => Some("SGB"),
        "Game Boy Color" => Some("CGB"),
        "Super Game Boy Color" => Some("SCGB"),
        "Game Boy Advance" => Some("AGB"),
        _ => None,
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
    pub fn new(rom: Vec<u8>, options: &Options, system_dir: Option<&str>) -> Result<Self, String> {
        let mut core = GbCore::with_platform(Box::new(FsPlatform));
        core.set_options(CoreOptions {
            use_bios: options.use_bios,
            skip_bios: options.skip_bios,
            ..CoreOptions::default()
        });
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
            let name = model_name(&options.gb_model);
            core.config_mut().set_value(key, name);
        }
        core.config_mut().set_value(
            "sgb.borders",
            Some(if options.sgb_borders { "1" } else { "0" }),
        );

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

        // BIOS lookup in the frontend's system directory, matching `_GBCoreLoadConfig`'s
        // `mCoreConfigDirectory` candidates.
        if options.use_bios
            && let Some(directory) = system_dir
        {
            let mut model = None;
            if let Some(mut system) = core.system_mut() {
                system.detect_model();
                model = Some(system.model);
            }
            let name = match model {
                Some(gb_machine::GbModel::DMG | gb_machine::GbModel::MGB) => "gb_bios.bin",
                Some(gb_machine::GbModel::SGB | gb_machine::GbModel::SGB2) => "sgb_bios.bin",
                Some(gb_machine::GbModel::CGB | gb_machine::GbModel::AGB) => "gbc_bios.bin",
                _ => "",
            };
            if !name.is_empty() {
                let path = crate::join_path(directory, name);
                if let Ok(bytes) = std::fs::read(&path) {
                    let mut file = MemoryFile::new(&bytes);
                    if gb_machine::GbSystem::is_bios(&mut file) {
                        core.load_bios(Box::new(file), 0);
                    }
                }
            }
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

    /// `RETRO_MEMORY_SAVE_RAM` for GB: the cartridge SRAM.
    pub fn save_ram(&mut self) -> Option<(*mut u8, usize)> {
        let mut system = self.core.system_mut()?;
        let size = system.sram_size.min(system.sram.len());
        if size == 0 {
            return None;
        }
        Some((system.sram.as_mut_ptr(), size))
    }

    /// The `RETRO_ENVIRONMENT_SET_MEMORY_MAPS` descriptors for the machine.
    #[must_use]
    pub fn memory_regions(&mut self) -> Vec<crate::MemoryRegion> {
        use crate::MemoryRegion;

        let Some(mut system) = self.core.system_mut() else {
            return Vec::new();
        };
        let sram_size = system.sram_size.min(system.sram.len());
        let mut regions = Vec::new();
        let mut push = |ptr: *mut u8, start: usize, len: usize, select: usize, flags: u64| {
            if len != 0 {
                regions.push(MemoryRegion {
                    flags,
                    ptr,
                    offset: 0,
                    start,
                    select,
                    len,
                });
            }
        };

        let rom_len = system.rom.len().min(0x8000);
        push(
            system.rom.as_mut_ptr(),
            0x0000,
            rom_len.min(0x4000),
            0,
            crate::MEMDESC_CONST,
        );
        if rom_len > 0x4000 {
            push(
                system.rom.as_mut_ptr().wrapping_add(0x4000),
                0x4000,
                rom_len - 0x4000,
                0,
                crate::MEMDESC_CONST,
            );
        }
        push(system.vram.as_mut_ptr(), 0x8000, 0x2000, 0, 0);
        if sram_size > 0 {
            let first = sram_size.min(0x2000);
            push(system.sram.as_mut_ptr(), 0xA000, first, 0, 0);
            if sram_size > 0x2000 {
                push(
                    system.sram.as_mut_ptr().wrapping_add(0x2000),
                    0x16000,
                    sram_size - 0x2000,
                    0,
                    0,
                );
            }
        }
        push(system.oam.as_mut_ptr(), 0xFE00, 0x00A0, 0xFF_FFFF60, 0);

        let has_cgb_wram = system.model.0 >= gb_machine::GbModel::CGB.0;
        {
            let memory = system.memory_mut();
            push(memory.wram.as_mut_ptr(), 0xC000, 0x1000, 0, 0);
            push(
                memory.wram.as_mut_ptr().wrapping_add(0x1000),
                0xD000,
                0x1000,
                0,
                0,
            );
            push(memory.io.as_mut_ptr(), 0xFF00, 0x80, 0, 0);
            push(memory.hram.as_mut_ptr(), 0xFF80, 0x7F, 0xFF_FFFF80, 0);
            push(
                std::ptr::addr_of_mut!(memory.ie).cast::<u8>(),
                0xFFFF,
                1,
                0,
                0,
            );
            if has_cgb_wram {
                push(
                    memory.wram.as_mut_ptr().wrapping_add(0x2000),
                    0x10000,
                    0x6000,
                    0,
                    0,
                );
            }
        }

        regions
    }

    /// Sets the live `allowOpposingDirections` option.
    pub fn set_allow_opposing_directions(&mut self, allow: bool) {
        if let Some(mut system) = self.core.system_mut() {
            system.allow_opposing_directions = allow;
        }
    }

    pub fn cheat_set(&mut self, enabled: bool, code: &str) {
        self.cheats.set(&mut self.core, enabled, code);
    }

    pub fn cheat_reset(&mut self) {
        self.cheats.reset();
    }

    #[must_use]
    pub fn cheat_operations(&self) -> usize {
        self.cheats.operations()
    }

    /// The address space read the cheat tests use.
    pub fn bus_read8(&mut self, address: u32) -> u8 {
        self.core.bus_read8(address) as u8
    }
}
