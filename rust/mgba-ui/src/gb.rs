//! Game Boy / Game Boy Color machine wiring.
//!
//! The code is the same seam `mgba-pure` uses: [`SoftwareRenderer`] implements the machine's
//! [`Renderer`] trait over the ported software rasterizer, and the machine receives it through
//! [`gb_machine::GbSystem::set_renderer`]. The frontend only adds the session wrapper the GUI and
//! the Lua host drive.

use gb_core::{
    AvStream, CoreCallbacks, CoreOptions, File, GbCore, Platform, Rumble, SeekWhence, Sync,
};
use gb_machine::{Renderer, RendererHandle};
use gb_software_renderer as sw;
use gb_video::{GbModel as VideoModel, SgbMemory, VideoRenderer};

use crate::audio::Sample;

/// `struct VFile` backed by a byte vector.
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

    fn write(&mut self, buffer: &[u8]) -> usize {
        if self.position > self.data.len() {
            self.data.resize(self.position, 0);
        }
        let end = self.position + buffer.len();
        if end > self.data.len() {
            self.data.resize(end, 0);
        }
        self.data[self.position..end].copy_from_slice(buffer);
        self.position = end;
        buffer.len()
    }

    fn truncate(&mut self, size: u64) {
        self.data.resize(size as usize, 0);
    }

    fn sync(&mut self, _buffer: &[u8]) -> bool {
        true
    }
}

/// `mCorePlatform`: reads a file into memory on demand.
struct MemoryPlatform;

impl Platform for MemoryPlatform {
    fn open_file(&self, path: &str) -> Option<Box<dyn File>> {
        std::fs::read(path)
            .ok()
            .map(|data| Box::new(VecFile::new(data)) as Box<dyn File>)
    }
}

/// `struct mAVStream` with no consumer attached.
struct NullStream;

impl AvStream for NullStream {}

/// `struct mCoreSync` for a single-threaded runner.
struct LocalSync;

impl Sync for LocalSync {}

/// `struct mRumble` sink.
struct NullRumble;

impl Rumble for NullRumble {
    fn integrate(&mut self, _samples: u32) {}
}

/// The renderer the video unit drives: the ported GB software renderer behind the machine seam.
///
/// `gb_video` calls it exactly as the C video unit calls `struct GBVideoRenderer`: registers and
/// palettes as they are written, partial scanline ranges as mode 3 advances, then the scanline and
/// frame ends. VRAM and OAM are mirrored in by the machine (`Renderer::sync_*`), since the ported
/// renderer owns the buffers the C struct reaches through pointers.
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
        // `GBVideoReset` zeroes the machine's VRAM/OAM before initialising the renderer; a
        // renderer installed over live memory is seeded by `GbSystem::set_renderer` right after
        // this call, and state load is followed by a full sync as well.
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
        // `sgbAttributes` is the decoded attribute map, not a transfer target.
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

/// Mirrors one machine SGB block into the renderer's buffer, zero-filling a `None` block.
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

/// Mirrors one renderer SGB buffer back into the machine's block.
fn store_sgb_block(target: &mut Option<Vec<u8>>, source: &[u8]) {
    match target {
        Some(block) if block.len() == source.len() => block.copy_from_slice(source),
        _ => *target = Some(source.to_vec()),
    }
}

/// A running Game Boy: the core plus the renderer handle the machine drives.
pub struct GbSession {
    pub(crate) core: GbCore,
    renderer: RendererHandle,
    /// The audio frames produced by the most recent [`GbSession::run_frame`].
    samples: Vec<Sample>,
}

impl GbSession {
    /// Creates the core, installs the software renderer and resets the machine.
    ///
    /// `model` forces the Game Boy model (`DMG`, `MGB`, `SGB`, `CGB` or `AGB`), the same way the
    /// `gb.model` configuration keys do; `None` keeps header auto-detection.
    pub fn new(rom: Vec<u8>, model: Option<&str>) -> Result<Self, String> {
        let mut core = GbCore::with_platform(Box::new(MemoryPlatform));
        core.set_av_stream(Some(Box::new(NullStream)));
        core.add_core_callbacks(CoreCallbacks {
            video_frame_started: true,
            video_frame_ended: true,
            ..CoreCallbacks::default()
        });
        core.set_options(CoreOptions {
            skip_bios: true,
            ..CoreOptions::default()
        });
        if let Some(model) = model {
            // The core picks one key from the ROM header's valid models, so writing all five
            // makes the choice take effect regardless of which class the cartridge advertises.
            for key in [
                "gb.model",
                "sgb.model",
                "cgb.model",
                "cgb.hybridModel",
                "cgb.sgbModel",
            ] {
                core.config_mut().set_value(key, Some(model));
            }
        }
        if !core.init() {
            return Err("Game Boy core initialisation failed".to_owned());
        }

        let renderer = {
            let Some(mut system) = core.system_mut() else {
                return Err("Game Boy core has no machine after init".to_owned());
            };
            let model = sw::GbModel(system.model.0);
            let borders = system.video.sgb_borders;
            system.set_renderer(Box::new(SoftwareRenderer::new(model, borders)));
            system.renderer_handle()
        };

        core.set_sync(Some(Box::new(LocalSync)));
        core.set_rumble(Some(Box::new(NullRumble)));

        if !core.load_rom(Box::new(VecFile::new(rom))) {
            return Err("failed to load the Game Boy ROM".to_owned());
        }
        core.reset();

        Ok(Self {
            core,
            renderer,
            samples: Vec::new(),
        })
    }

    /// Advances one frame and hands its audio to [`GbSession::audio_samples`].
    pub fn run_frame(&mut self) {
        self.core.run_frame();
        self.samples.clear();
        if let Some(mut system) = self.core.system_mut() {
            self.samples.extend(
                system
                    .audio_buffer
                    .drain(..)
                    .map(|sample| Sample::new(sample.left, sample.right)),
            );
        }
    }

    /// The audio frames produced by the last [`GbSession::run_frame`].
    #[must_use]
    pub fn audio_samples(&self) -> &[Sample] {
        &self.samples
    }

    /// `_GBCoreAudioSampleRate`: the Game Boy audio unit's native rate.
    #[must_use]
    pub fn audio_sample_rate(&self) -> u32 {
        self.core.audio_sample_rate()
    }

    /// The cartridge's save RAM, if it has any.
    pub fn save_media(&mut self) -> Option<Vec<u8>> {
        self.core.savedata_clone()
    }

    /// Loads a `.sav` file into the cartridge's save RAM.
    pub fn load_save_media(&mut self, data: &[u8]) -> bool {
        self.core.load_save(Box::new(VecFile::new(data.to_vec())))
    }

    /// Makes sure the cartridge exposes save RAM, for cartridges that never touch it.
    pub fn ensure_save_media(&mut self) -> bool {
        if self.core.savedata_clone().is_some() {
            return true;
        }
        self.core.savedata_restore(&[0xFF; 0x2000], true)
    }

    /// Resets the machine, keeping the ROM and the installed renderer.
    pub fn reset(&mut self) {
        self.core.reset();
    }

    /// Sets the emulated key bitfield (the low eight bits carry the GB keys).
    pub fn set_keys(&mut self, keys: u32) {
        self.core.set_keys(keys);
    }

    /// The current key bitfield.
    #[must_use]
    pub fn keys(&self) -> u32 {
        self.core.keys()
    }

    /// Frames executed since reset.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.core.frame_counter()
    }

    /// The visible video size: 160x144, or 256x224 with an SGB border composed.
    #[must_use]
    pub fn screen_size(&self) -> (usize, usize) {
        let (width, height) = self.core.current_video_size();
        (width as usize, height as usize)
    }

    /// Whether the loaded model is Super Game Boy (the only one that composes a border).
    #[must_use]
    pub fn is_sgb(&self) -> bool {
        self.core
            .system()
            .is_some_and(|system| system.model.0 & VideoModel::SGB.0 != 0)
    }

    /// Turns SGB border composition on or off in the machine and its renderer.
    pub fn set_sgb_border(&mut self, enable: bool) {
        let Some(mut system) = self.core.system_mut() else {
            return;
        };
        system.video.sgb_borders = enable;
        system.video.renderer_mut().enable_sgb_border(enable);
    }

    /// Serialises the machine.
    pub fn save_state(&mut self) -> Vec<u8> {
        self.core.save_state()
    }

    /// Restores a state and refills the renderer's VRAM/OAM mirrors.
    pub fn load_state(&mut self, state: &[u8]) -> bool {
        if !self.core.load_state(state) {
            return false;
        }
        let Some(system) = self.core.system() else {
            return false;
        };
        let mut guard = self.renderer.borrow_mut();
        let Some(renderer) = guard.as_mut() else {
            return false;
        };
        renderer.sync_memory(&system.vram, &system.oam);
        renderer.sync_sgb_memory(&system.video.sgb);
        true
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

    /// The game title from the cartridge header.
    #[must_use]
    pub fn title(&self) -> String {
        let info = self.core.game_info();
        info.title
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| char::from(byte))
            .collect()
    }

    /// The selected model name (`DMG`, `MGB`, `SGB`, `CGB`, `AGB`).
    #[must_use]
    pub fn model_name(&self) -> &'static str {
        self.core
            .system()
            .and_then(|system| gb_machine::model_to_name(system.model))
            .unwrap_or("unknown")
    }
}
