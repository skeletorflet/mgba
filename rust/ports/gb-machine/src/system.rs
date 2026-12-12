//! `struct GB` and the orchestration from `src/gb/gb.c`.
//!
//! [`GbSystem`] owns the ported units and the machine state `gb.c` keeps beside them: the
//! cartridge image, the boot ROM mapping, the frame callbacks, the key source and the
//! coordinator events. The bus, I/O page, timer, video, audio, serial and mapper are the
//! existing ported crates, wired through their host traits at the same call sites the C
//! files use. The `struct GB*` pointers shared by the C units become host-trait methods, and
//! the scheduler becomes one clock: every unit keeps its own deadline and
//! [`GbSystem::advance_units`] moves them together, firing the globally earliest event first.

use std::cell::RefCell;
use std::rc::Rc;

use gb_audio::{Audio, AudioEvent, AudioStyle, StereoSample};
use gb_io::Io;
use gb_mbc::{ColorFormat, Mbc, MbcState, MbcType as MbcMapper, mbc_from_gbx};
use gb_memory::{
    GB_REG_IF, GB_SIZE_CART_BANK0, GB_SIZE_HRAM, GB_SIZE_IO, GB_SIZE_OAM, GB_SIZE_VRAM, Memory,
    MemoryAccessSource,
};
use gb_peripherals::sio::{GB_REG_SB, GB_REG_SC, Sio};
use gb_peripherals::timer::{GB_DMG_DIV_PERIOD, Timer};
use gb_video::{
    DummyRenderer, GB_VIDEO_TOTAL_LENGTH, GbModel as VideoModel, SgbMemory, Video, VideoRenderer,
};
use sio_drivers::gb_lockstep::{GbLockstep, Node};
use sio_drivers::gb_printer::Printer;
use sio_drivers::link::{GbLink, GbLinkHost, GbLinkSnapshot, GbLinkSync};
use sm83::{CpuState, ExecutionState, Flags};

use crate::vfs::{File, SeekWhence, read_at};

/// `GB_COMPONENT_MAGIC`.
pub const GB_COMPONENT_MAGIC: u32 = 0x40_0000;

/// `DMG_SM83_FREQUENCY`.
pub const DMG_SM83_FREQUENCY: u32 = 0x40_0000;
/// `CGB_SM83_FREQUENCY`.
pub const CGB_SM83_FREQUENCY: u32 = 0x80_0000;
/// `SGB_SM83_FREQUENCY`.
pub const SGB_SM83_FREQUENCY: u32 = 0x41_8B1E;

/// `GB_SIZE_CART_MAX` (8 MiB).
pub const GB_SIZE_CART_MAX: usize = 0x80_0000;

/// `GB_VIDEO_TOTAL_LENGTH` re-exported for frame accounting.
pub const GB_TOTAL_LENGTH: i32 = GB_VIDEO_TOTAL_LENGTH;

/// `GB_AUDIO_DMG` / `GB_AUDIO_MGB`.
pub const GB_AUDIO_DMG: u32 = 0;
/// `GB_AUDIO_CGB`.
pub const GB_AUDIO_CGB: u32 = 1;
/// `GB_AUDIO_AGB`.
pub const GB_AUDIO_AGB: u32 = 2;

/// `GB_IRQ_VBLANK`.
pub const GB_IRQ_VBLANK: u8 = 0x0;
/// `GB_IRQ_LCDSTAT`.
pub const GB_IRQ_LCDSTAT: u8 = 0x1;
/// `GB_IRQ_TIMER`.
pub const GB_IRQ_TIMER: u8 = 0x2;
/// `GB_IRQ_SIO`.
pub const GB_IRQ_SIO: u8 = 0x3;
/// `GB_IRQ_KEYPAD`.
pub const GB_IRQ_KEYPAD: u8 = 0x4;

/// `GB_VECTOR_VBLANK`.
pub const GB_VECTOR_VBLANK: u16 = 0x40;
/// `GB_VECTOR_LCDSTAT`.
pub const GB_VECTOR_LCDSTAT: u16 = 0x48;
/// `GB_VECTOR_TIMER`.
pub const GB_VECTOR_TIMER: u16 = 0x50;
/// `GB_VECTOR_SIO`.
pub const GB_VECTOR_SIO: u16 = 0x58;
/// `GB_VECTOR_KEYPAD`.
pub const GB_VECTOR_KEYPAD: u16 = 0x60;

/// The `_registeredTrademark` bytes.
pub const REGISTERED_TRADEMARK: [u8; 8] = [0x3C, 0x42, 0xB9, 0xA5, 0xB9, 0xA5, 0x42, 0x3C];

/// The CGB boot ROM's HRAM image.
pub const CGB_BIOS_HRAM: [u8; GB_SIZE_HRAM] = [
    0xCE, 0xED, 0x66, 0x66, 0xCC, 0x0D, 0x00, 0x0B, 0x03, 0x73, 0x00, 0x83, 0x00, 0x0C, 0x00, 0x0D,
    0x00, 0x08, 0x11, 0x1F, 0x88, 0x89, 0x00, 0x0E, 0xDC, 0xCC, 0x6E, 0xE6, 0xDD, 0xDD, 0xD9, 0x99,
    0xBB, 0xBB, 0x67, 0x63, 0x6E, 0x0E, 0xEC, 0xCC, 0xDD, 0xDC, 0x99, 0x9F, 0xBB, 0xB9, 0x33, 0x3E,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x71, 0x02, 0x4D, 0x01, 0xC1, 0xFF, 0x0D, 0x00, 0xD3, 0x05, 0xF9, 0x00, 0x00,
];

/// The known Nintendo logo.
pub const KNOWN_HEADER: [u8; 4] = [0xCE, 0xED, 0x66, 0x66];
/// The Sachen logo.
pub const KNOWN_HEADER_SACHEN: [u8; 4] = [0x7C, 0xE7, 0xC0, 0x00];

const DMG0_BIOS_CHECKSUM: u32 = 0xC2F5_CC97;
const DMG_BIOS_CHECKSUM: u32 = 0x59C8_598E;
const MGB_BIOS_CHECKSUM: u32 = 0xE692_0754;
const SGB_BIOS_CHECKSUM: u32 = 0xEC8A_83B9;
const SGB2_BIOS_CHECKSUM: u32 = 0x53D0_DD63;
const CGB_BIOS_CHECKSUM: u32 = 0x4188_4E46;
const CGB0_BIOS_CHECKSUM: u32 = 0xE8EF_5318;
const CGBE_BIOS_CHECKSUM: u32 = 0xE95D_C95D;
const AGB_BIOS_CHECKSUM: u32 = 0xFFD6_B0F1;
const AGB0_BIOS_CHECKSUM: u32 = 0x5703_37EA;
const FORTUNE_BIOS_CHECKSUM: u32 = 0x66CC_6D94;
const GAMEFIGHTER_BIOS_CHECKSUM: u32 = 0x908B_A8DE;
const KONGFENG_GBBC_BIOS_CHECKSUM: u32 = 0x6923_6128;
const MAXSTATION_BIOS_CHECKSUM: u32 = 0x783E_69C2;

/// `struct GBXMetadata`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GbxMetadata {
    /// `mbc`.
    pub mbc: i32,
    /// `battery`.
    pub battery: bool,
    /// `rumble`.
    pub rumble: bool,
    /// `timer`.
    pub timer: bool,
    /// `romSize`.
    pub rom_size: u32,
    /// `ramSize`.
    pub ram_size: u32,
    /// `mapperVars`.
    pub mapper_vars: [u8; 32],
}

impl Default for GbxMetadata {
    fn default() -> Self {
        Self {
            mbc: -1,
            battery: false,
            rumble: false,
            timer: false,
            rom_size: 0,
            ram_size: 0,
            mapper_vars: [0; 32],
        }
    }
}

/// An injected Pocket Cam frame (`mImageSource::requestImage`).
///
/// The host owns the pixels; the mapper samples them when the camera registers start a
/// capture. `stride` is in pixels, like `mImageSource::requestImage`, and `width`/`height`
/// describe the frame the host supplied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraFrame {
    /// Pixel data in `format`.
    pub data: Vec<u8>,
    /// Pixel stride, in pixels.
    pub stride: usize,
    /// Channel packing of `data`.
    pub format: ColorFormat,
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
}

/// `struct GBCartridge`, read from the ROM image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GbCartridge {
    /// `entry`.
    pub entry: [u8; 4],
    /// `logo`.
    pub logo: [u8; 48],
    /// `titleLong`, the 16-byte title field.
    pub title_long: [u8; 16],
    /// `licensee`.
    pub licensee: [u8; 2],
    /// `sgb`.
    pub sgb: u8,
    /// `type`.
    pub mbc_type: u8,
    /// `romSize`.
    pub rom_size: u8,
    /// `ramSize`.
    pub ram_size: u8,
    /// `region`.
    pub region: u8,
    /// `oldLicensee`.
    pub old_licensee: u8,
    /// `version`.
    pub version: u8,
    /// `headerChecksum`.
    pub header_checksum: u8,
    /// `globalChecksum`.
    pub global_checksum: u16,
}

impl Default for GbCartridge {
    fn default() -> Self {
        Self {
            entry: [0; 4],
            logo: [0; 48],
            title_long: [0; 16],
            licensee: [0; 2],
            sgb: 0,
            mbc_type: 0,
            rom_size: 0,
            ram_size: 0,
            region: 0,
            old_licensee: 0,
            version: 0,
            header_checksum: 0,
            global_checksum: 0,
        }
    }
}

impl GbCartridge {
    /// Reads the cartridge header out of `rom` (offset 0x100).
    #[must_use]
    pub fn from_rom(rom: &[u8]) -> Self {
        let mut cart = Self::default();
        let Some(header) = rom.get(0x100..0x150) else {
            return cart;
        };
        cart.entry.copy_from_slice(&header[0..4]);
        cart.logo.copy_from_slice(&header[4..0x34]);
        cart.title_long.copy_from_slice(&header[0x34..0x44]);
        cart.licensee.copy_from_slice(&header[0x44..0x46]);
        cart.sgb = header[0x46];
        cart.mbc_type = header[0x47];
        cart.rom_size = header[0x48];
        cart.ram_size = header[0x49];
        cart.region = header[0x4A];
        cart.old_licensee = header[0x4B];
        cart.version = header[0x4C];
        cart.header_checksum = header[0x4D];
        cart.global_checksum = u16::from_be_bytes([header[0x4E], header[0x4F]]);
        cart
    }

    /// `titleShort`, the first 11 bytes of the title.
    #[must_use]
    pub fn title_short(&self) -> &[u8] {
        &self.title_long[..11]
    }

    /// `maker`, the four title bytes after `titleShort`.
    #[must_use]
    pub fn maker_code(&self) -> &[u8] {
        &self.title_long[11..15]
    }

    /// `cgb`, the CGB flag in the maker union.
    #[must_use]
    pub fn cgb(&self) -> u8 {
        self.title_long[15]
    }
}

/// `struct mGameInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GameInfo {
    /// `title[17]`.
    pub title: [u8; 17],
    /// `system[4]`.
    pub system: [u8; 4],
    /// `code[5]`.
    pub code: [u8; 5],
    /// `maker[3]`.
    pub maker: [u8; 3],
    /// `version`.
    pub version: u8,
}

/// `struct mCoreCallbacks`, reduced to the presence of each function pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoreCallbacks {
    /// `context` (opaque; carried through for equality only).
    pub context: u64,
    /// `videoFrameStarted`.
    pub video_frame_started: bool,
    /// `videoFrameEnded`.
    pub video_frame_ended: bool,
    /// `coreCrashed`.
    pub core_crashed: bool,
    /// `sleep`.
    pub sleep: bool,
    /// `shutdown`.
    pub shutdown: bool,
    /// `keysRead`.
    pub keys_read: bool,
    /// `savedataUpdated`.
    pub savedata_updated: bool,
    /// `alarm`.
    pub alarm: bool,
    /// `memoryBlocksChanged`.
    pub memory_blocks_changed: bool,
}

/// `struct mAVStream`, with safe Rust payloads.
pub trait AvStream {
    /// `videoDimensionsChanged`.
    fn video_dimensions_changed(&mut self, _width: u32, _height: u32) {}
    /// `audioRateChanged`.
    fn audio_rate_changed(&mut self, _rate: u32) {}
    /// `postVideoFrame`.
    fn post_video_frame(&mut self, _pixels: &[u32], _stride: usize) {}
    /// `postAudioFrame`.
    fn post_audio_frame(&mut self, _left: i16, _right: i16) {}
    /// `postAudioBuffer`.
    fn post_audio_buffer(&mut self, _available: usize) {}
    /// Whether `postAudioFrame` is installed.
    fn posts_audio_frame(&self) -> bool {
        false
    }
    /// Whether `postAudioBuffer` is installed.
    fn posts_audio_buffer(&self) -> bool {
        false
    }
}

/// `struct mCoreSync`, the thread hand-off seam.
pub trait Sync {
    /// `mCoreSyncPostFrame`.
    fn post_frame(&mut self) {}
    /// `mCoreSyncLockAudio`.
    fn lock_audio(&mut self) {}
    /// `mCoreSyncUnlockAudio`.
    fn unlock_audio(&mut self) {}
    /// `mCoreSyncConsumeAudio`.
    fn consume_audio(&mut self) {}
    /// `mCoreSyncProduceAudio`; `false` interrupts the core.
    fn produce_audio(&mut self, _available: usize) -> bool {
        true
    }
}

/// The platform seam (`struct mCore` frontend services).
pub trait Platform {
    /// The directory the core uses for optional BIOS lookup.
    fn config_dir(&self) -> Option<String> {
        None
    }
}

/// A rumble device (`struct mRumble`).
pub trait Rumble {
    /// `mRumble::setRumble`: `enable` is the new motor state and `since_last` the cycles since
    /// the previous report. The default folds the report into [`Self::integrate`], matching the
    /// previous host behaviour; devices that need the enable state override it.
    fn set_rumble(&mut self, enable: bool, since_last: u32) {
        self.integrate(since_last.max(u32::from(enable)));
    }

    /// `mRumble::integrate`, called once per frame with the frame length in clock cycles.
    fn integrate(&mut self, _samples: u32) {}
}

/// A renderer that can also expose its framebuffer for `mAVStream::postVideoFrame`.
///
/// In C the renderer reaches `video.vram` and `video.oam` through raw pointers. Rust cannot alias
/// them, so a renderer that keeps its own copy (the ported software renderer) is fed the machine's
/// bytes through [`Renderer::sync_vram`], [`Renderer::sync_oam`] and [`Renderer::sync_memory`].
/// The SGB blocks take the same route: [`Renderer::sync_sgb_memory`] seeds them at reset, and
/// [`Renderer::drain_sgb_transfer`] collects what the renderer captured during an SGB transfer.
/// A renderer that reads no machine memory (`DummyRenderer`) ignores them.
pub trait Renderer: VideoRenderer {
    /// `renderer->getPixels`.
    fn get_pixels(&self) -> (usize, &[u32]) {
        (0, &[])
    }

    /// A machine VRAM byte changed (absolute offset into both banks, new value).
    fn sync_vram(&mut self, _offset: usize, _value: u8) {}

    /// A machine OAM byte changed (offset, new value).
    fn sync_oam(&mut self, _offset: usize, _value: u8) {}

    /// The machine VRAM/OAM was replaced wholesale (`GBVideoReset`, `GBDeserialize`).
    fn sync_memory(&mut self, _vram: &[u8], _oam: &[u8]) {}

    /// The machine SGB RAM was reset or restored (`GBVideoReset`, `GBDeserialize`).
    ///
    /// In C the renderer's `sgbCharRam`/`sgbMapRam`/`sgbPalRam`/`sgbAttributeFiles`/
    /// `sgbAttributes` pointers are the machine's buffers. Here the renderer owns its copies, so
    /// a renderer implementing the SGB paths mirrors the machine's blocks here.
    fn sync_sgb_memory(&mut self, _sgb: &SgbMemory) {}

    /// Copies the SGB RAM the renderer captured during a transfer into the machine's copy and
    /// reports whether a transfer command is still capturing (`false` once the renderer has
    /// completed its five-frame transfer cycle).
    fn drain_sgb_transfer(&mut self, _sgb: &mut SgbMemory) -> bool {
        false
    }
}

impl Renderer for DummyRenderer {}

/// The shared renderer behind the [`Video`] proxy.
pub type RendererHandle = Rc<RefCell<Option<Box<dyn Renderer>>>>;

/// The renderer proxy stored in [`Video`].
pub struct RendererProxy {
    inner: RendererHandle,
}

impl RendererProxy {
    /// A proxy over a shared renderer handle.
    #[must_use]
    pub fn new(inner: RendererHandle) -> Self {
        Self { inner }
    }

    /// Mirrors a machine VRAM write into the installed renderer (`renderer->d.vram`).
    pub fn sync_vram(&mut self, offset: usize, value: u8) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.sync_vram(offset, value);
        }
    }

    /// Mirrors a machine OAM write into the installed renderer (`renderer->d.oam`).
    pub fn sync_oam(&mut self, offset: usize, value: u8) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.sync_oam(offset, value);
        }
    }

    /// Mirrors a wholesale machine VRAM/OAM replacement into the installed renderer.
    pub fn sync_memory(&mut self, vram: &[u8], oam: &[u8]) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.sync_memory(vram, oam);
        }
    }

    /// Mirrors the machine's SGB RAM into the installed renderer.
    pub fn sync_sgb_memory(&mut self, sgb: &SgbMemory) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.sync_sgb_memory(sgb);
        }
    }

    /// Copies the renderer's SGB transfer RAM into the machine's copy.
    pub fn drain_sgb_transfer(&mut self, sgb: &mut SgbMemory) -> bool {
        self.inner
            .borrow_mut()
            .as_mut()
            .is_some_and(|inner| inner.drain_sgb_transfer(sgb))
    }
}

impl VideoRenderer for RendererProxy {
    fn init(&mut self, model: gb_video::GbModel, borders: bool) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.init(model, borders);
        }
    }
    fn deinit(&mut self) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.deinit();
        }
    }
    fn write_video_register(&mut self, address: u16, value: u8) -> u8 {
        self.inner
            .borrow_mut()
            .as_mut()
            .map_or(value, |inner| inner.write_video_register(address, value))
    }
    fn write_sgb_packet(&mut self, data: &[u8]) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.write_sgb_packet(data);
        }
    }
    fn write_vram(&mut self, address: u16) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.write_vram(address);
        }
    }
    fn write_oam(&mut self, oam: u16) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.write_oam(oam);
        }
    }
    fn write_palette(&mut self, index: i32, value: u16) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.write_palette(index, value);
        }
    }
    fn draw_range(&mut self, start_x: i32, end_x: i32, y: i32) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.draw_range(start_x, end_x, y);
        }
    }
    fn finish_scanline(&mut self, y: i32) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.finish_scanline(y);
        }
    }
    fn finish_frame(&mut self) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.finish_frame();
        }
    }
    fn enable_sgb_border(&mut self, enable: bool) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.enable_sgb_border(enable);
        }
    }
    fn set_sgb_render_mode(&mut self, mode: i32) {
        if let Some(inner) = self.inner.borrow_mut().as_mut() {
            inner.set_sgb_render_mode(mode);
        }
    }
}

/// The machine state `gb.c` keeps besides the units.
pub struct GbSystem {
    memory: Option<Memory>,
    /// `gb->memory.mbcType` and the bank controller state.
    pub mbc: Mbc,
    /// `gb->video`.
    pub video: Video<RendererProxy>,
    /// `gb->timer`.
    pub timer: Timer,
    /// `gb->audio`.
    pub audio: Audio,
    /// `gb->sio`.
    pub sio: Sio,
    /// The installed serial driver's machine-side host, when it is a lockstep node.
    pub link: Option<GbLink>,
    /// Pending serial driver event deadline (`node->event.when`).
    pub link_event_at: Option<i32>,
    /// The renderer handle shared with the video proxy.
    pub renderer: RendererHandle,

    /// `memory.io` outside a bus operation.
    pub io: [u8; GB_SIZE_IO],
    /// `memory.ie`.
    pub ie: u8,
    /// `memory.ime`.
    pub ime: bool,
    /// `gb->model`.
    pub model: gb_memory::GbModel,
    /// `gb->doubleSpeed`.
    pub double_speed: u32,
    /// The CPU state units read through `gb->cpu`.
    pub cpu: CpuState,

    /// `video.vram`, both banks.
    pub vram: [u8; GB_SIZE_VRAM],
    /// `video.oam`.
    pub oam: [u8; GB_SIZE_OAM],

    /// `memory.rom`.
    pub rom: Vec<u8>,
    /// `memory.romSize`.
    pub rom_size: usize,
    /// `gb->pristineRomSize`.
    pub pristine_rom_size: usize,
    /// `gb->isPristine`.
    pub is_pristine: bool,
    /// `gb->yankedRomSize`.
    pub yanked_rom_size: usize,
    /// `gb->yankedMbc`.
    pub yanked_mbc: MbcMapper,
    /// `gb->romCrc32`.
    pub rom_crc32: u32,
    /// The mapped boot ROM (`memory.romBase` when it is not the cartridge).
    pub bios: Option<Vec<u8>>,
    /// `gb->romVf`.
    pub rom_file: Option<Box<dyn File>>,
    /// `gb->biosVf`.
    pub bios_file: Option<Box<dyn File>>,
    /// `gb->sramVf`.
    pub sram_file: Option<Box<dyn File>>,
    /// `gb->sramRealVf`.
    pub sram_real_file: Option<Box<dyn File>>,
    /// `memory.sram`, `gb->sramSize` bytes.
    pub sram: Vec<u8>,
    /// `gb->sramSize`.
    pub sram_size: usize,
    /// `gb->sramDirty`.
    pub sram_dirty: i32,
    /// `gb->sramDirtAge`.
    pub sram_dirt_age: u32,
    /// `gb->sramMaskWriteback`.
    pub sram_mask_writeback: bool,
    /// Whether the current save view is a read-only mask.
    pub sram_masked: bool,

    /// `gb->gbx`.
    pub gbx: GbxMetadata,
    /// `gb->keySource`.
    pub key_source: u8,
    /// `gb->allowOpposingDirections`.
    pub allow_opposing_directions: bool,

    /// `gb->sgbBit`.
    pub sgb_bit: i32,
    /// `gb->currentSgbBits`.
    pub current_sgb_bits: u8,
    /// `gb->sgbPacket`.
    pub sgb_packet: [u8; 16],
    /// `gb->sgbControllers`.
    pub sgb_controllers: u8,
    /// `gb->sgbCurrentController`.
    pub sgb_current_controller: u8,
    /// `gb->sgbIncrement`.
    pub sgb_increment: bool,

    /// A transfer command is in flight: [`Video`] dispatched it and the installed renderer is
    /// still capturing the transferred RAM.
    pub sgb_transfer_pending: bool,

    /// A frame ended while the video unit was swapped out of [`GbSystem::video`]; the captured
    /// SGB RAM is collected once the unit is back in place.
    pub(crate) sgb_drain_pending: bool,

    /// `gb->coreCallbacks`.
    pub core_callbacks: Vec<CoreCallbacks>,
    /// `gb->stream`.
    pub stream: Option<Box<dyn AvStream>>,
    /// `gb->sync`.
    pub sync: Option<Box<dyn Sync>>,
    /// `memory.rumble`.
    pub rumble: Option<Box<dyn Rumble>>,
    /// `memory.lastRumble`.
    pub last_rumble: i32,
    /// `memory.cam`: the injected Pocket Cam frame, when the host supplies one.
    pub camera_image: Option<CameraFrame>,
    /// The platform seam.
    pub platform: Option<Box<dyn Platform>>,

    /// `gb->cpuBlocked`.
    pub cpu_blocked: bool,
    /// `gb->earlyExit`.
    pub early_exit: bool,
    /// `cpu->memory.accessSource`.
    pub access_source: MemoryAccessSource,
    /// `gb->eiPending.when` (`None` when descheduled).
    pub ei_pending_when: Option<i32>,
    /// `audio.sampleEvent.when`.
    pub audio_sample_when: Option<i32>,

    /// `mTiming::masterCycles`.
    pub master_cycles: i32,
    /// `mTiming::globalCycles`.
    pub global_cycles: u64,

    /// `memory.isHdma`, kept available while the bus is moved out.
    pub hdma_active: bool,
    /// `cpu->memory.setActiveRegion` requested during a bus operation.
    pub(crate) active_region_dirty: bool,
    /// The mode-3 HDMA restart requested during a bus operation.
    pending_hdma_mode3: bool,
    /// The audio ring buffer (`mAudioBuffer`).
    pub audio_buffer: Vec<StereoSample>,

    /// `videoFrameStarted` invocations.
    pub video_frame_started_count: u32,
    /// `videoFrameEnded` invocations.
    pub video_frame_ended_count: u32,
    /// `sleep` invocations.
    pub sleep_count: u32,
    /// `shutdown` invocations.
    pub shutdown_count: u32,
    /// `keysRead` invocations.
    pub keys_read_count: u32,
    /// `savedataUpdated` invocations.
    pub savedata_updated_count: u32,
    /// `alarm` invocations.
    pub alarm_count: u32,
    /// `mCoreSyncPostFrame` invocations.
    pub post_frame_count: u32,
    /// `GBInterrupt` invocations.
    pub interrupt_count: u32,
    /// `GBUpdateIRQs` invocations.
    pub irq_update_count: u32,
    /// `SM83RaiseIRQ` invocations.
    pub irq_raise_count: u32,
}

impl Default for GbSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl GbSystem {
    /// `GBCreate`'s zeroed machine plus the allocations `GBInit` makes.
    #[must_use]
    pub fn new() -> Self {
        let renderer = Rc::new(RefCell::new(None));
        let mut system = Self {
            memory: Some(Memory::new()),
            mbc: Mbc::new(),
            video: Video::new(RendererProxy::new(renderer.clone())),
            timer: Timer::new(),
            audio: Audio::new(2048, AudioStyle::Dmg),
            sio: Sio::new(),
            link: None,
            link_event_at: None,
            renderer,
            io: [0; GB_SIZE_IO],
            ie: 0,
            ime: false,
            model: gb_memory::GbModel::AUTODETECT,
            double_speed: 0,
            cpu: CpuState::default(),
            vram: [0; GB_SIZE_VRAM],
            oam: [0; GB_SIZE_OAM],
            rom: Vec::new(),
            rom_size: 0,
            pristine_rom_size: 0,
            is_pristine: false,
            yanked_rom_size: 0,
            yanked_mbc: MbcMapper::None,
            rom_crc32: 0,
            bios: None,
            rom_file: None,
            bios_file: None,
            sram_file: None,
            sram_real_file: None,
            sram: Vec::new(),
            sram_size: 0,
            sram_dirty: 0,
            sram_dirt_age: 0,
            sram_mask_writeback: false,
            sram_masked: false,
            gbx: GbxMetadata::default(),
            key_source: 0xFF,
            allow_opposing_directions: true,
            sgb_bit: 0,
            current_sgb_bits: 0,
            sgb_packet: [0; 16],
            sgb_controllers: 0,
            sgb_current_controller: 0,
            sgb_increment: false,
            sgb_transfer_pending: false,
            sgb_drain_pending: false,
            core_callbacks: Vec::new(),
            stream: None,
            sync: None,
            rumble: None,
            last_rumble: 0,
            camera_image: None,
            platform: None,
            cpu_blocked: false,
            early_exit: false,
            access_source: MemoryAccessSource::Unknown,
            ei_pending_when: None,
            audio_sample_when: None,
            master_cycles: 0,
            global_cycles: 0,
            hdma_active: false,
            active_region_dirty: false,
            pending_hdma_mode3: false,
            audio_buffer: Vec::new(),
            video_frame_started_count: 0,
            video_frame_ended_count: 0,
            sleep_count: 0,
            shutdown_count: 0,
            keys_read_count: 0,
            savedata_updated_count: 0,
            alarm_count: 0,
            post_frame_count: 0,
            interrupt_count: 0,
            irq_update_count: 0,
            irq_raise_count: 0,
        };
        // GBInit: GBMemoryInit runs GBIOInit and the unit initialisers.
        Io::init(&mut system);
        system
    }

    /// The bus.
    #[must_use]
    pub fn memory(&self) -> &Memory {
        self.memory.as_ref().expect("memory is present")
    }

    /// The bus, mutably.
    pub fn memory_mut(&mut self) -> &mut Memory {
        self.memory.as_mut().expect("memory is present")
    }

    /// Installs a renderer.
    pub fn set_renderer(&mut self, renderer: Box<dyn Renderer>) {
        if let Some(mut old) = self.renderer.borrow_mut().replace(renderer) {
            old.deinit();
        }
        let model = model_video(self.model);
        let borders = self.video.sgb_borders;
        if let Some(renderer) = self.renderer.borrow_mut().as_mut() {
            renderer.init(model, borders);
            renderer.sync_memory(&self.vram, &self.oam);
            renderer.sync_sgb_memory(&self.video.sgb);
        }
    }

    /// Installs the Pocket Cam frame the mapper samples (`memory.cam`).
    ///
    /// `has_camera` reports the source once a frame is installed, so the mapper requests it at
    /// init and on every capture. The dimensions are the frame the host supplied.
    pub fn set_camera_image(
        &mut self,
        data: Vec<u8>,
        stride: usize,
        format: ColorFormat,
        width: u32,
        height: u32,
    ) {
        self.camera_image = Some(CameraFrame {
            data,
            stride,
            format,
            width,
            height,
        });
    }

    /// Removes the injected frame (`memory.cam->stopRequestImage` semantics: no source).
    pub fn clear_camera_image(&mut self) {
        self.camera_image = None;
    }

    /// The injected frame, when a source is installed.
    #[must_use]
    pub fn camera_image(&self) -> Option<&CameraFrame> {
        self.camera_image.as_ref()
    }

    /// Mirrors the machine's VRAM/OAM into the installed renderer.
    pub(crate) fn sync_renderer_memory(&mut self) {
        if let Some(renderer) = self.renderer.borrow_mut().as_mut() {
            renderer.sync_memory(&self.vram, &self.oam);
        }
    }

    /// Mirrors the machine's SGB RAM into the installed renderer (`GBVideoReset` allocates the C
    /// renderer's blocks).
    pub(crate) fn sync_renderer_sgb(&mut self) {
        if let Some(renderer) = self.renderer.borrow_mut().as_mut() {
            renderer.sync_sgb_memory(&self.video.sgb);
        }
    }

    /// `frame_ended` runs while the video unit is swapped out of `self.video`, so the drain is
    /// deferred until the unit is restored.
    pub(crate) fn request_sgb_drain(&mut self) {
        self.sgb_drain_pending = true;
    }

    /// Collects the deferred SGB transfer RAM, if any.
    pub(crate) fn flush_sgb_drain(&mut self) {
        if !self.sgb_drain_pending {
            return;
        }
        self.sgb_drain_pending = false;
        self.drain_renderer_sgb();
    }

    /// Collects SGB transfer RAM the renderer captured. Clears the in-flight flag once the
    /// renderer has completed its five-frame transfer cycle.
    pub(crate) fn drain_renderer_sgb(&mut self) {
        if !self.sgb_transfer_pending {
            return;
        }
        let mut sgb = core::mem::take(&mut self.video.sgb);
        let (active, sgb) = {
            let mut renderer_ref = self.renderer.borrow_mut();
            let active = renderer_ref
                .as_mut()
                .is_some_and(|renderer| renderer.drain_sgb_transfer(&mut sgb));
            (active, sgb)
        };
        self.video.sgb = sgb;
        if !active {
            self.sgb_transfer_pending = false;
        }
    }

    /// The renderer handle.
    #[must_use]
    pub fn renderer_handle(&self) -> RendererHandle {
        self.renderer.clone()
    }

    /// `mTimingCurrentTime`.
    #[must_use]
    pub fn current_time(&self) -> i32 {
        self.master_cycles.wrapping_add(self.cpu.cycles)
    }

    /// `gb->video.frameCounter`.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.video.frame_counter
    }

    /// Installs a GB lockstep node on the serial unit.
    ///
    /// The board builds the node's machine-side host from its own `SB`/`SC`, scheduler and
    /// timing state; the caller supplies the shared lockstep and its sleep/wake callbacks.
    pub fn attach_lockstep(&mut self, lockstep: &GbLockstep, sync: GbLinkSync) -> bool {
        if self.link.is_some() || self.sio.has_driver() {
            return false;
        }
        let host = GbLinkHost::new();
        let mut node = Node::new(host.host_box());
        lockstep.set_callbacks(Box::new(sync.clone()));
        if !lockstep.attach(&mut node) {
            return false;
        }
        self.link = Some(GbLink::new(host, node.id_handle(), sync));
        self.with_sio(|sio, _| sio.set_driver(Some(Box::new(node))));
        true
    }

    /// Removes the lockstep node from the serial unit and the shared player table.
    pub fn detach_lockstep(&mut self) {
        if self.link.is_none() {
            return;
        }
        self.with_sio(|sio, _| sio.detach_driver());
        self.link = None;
        self.link_event_at = None;
    }

    /// Installs the Game Boy Printer on the serial unit (`GBSIOSetDriver`).
    ///
    /// The printer owns the packet state machine and the converted bitmap; the host supplies
    /// the print callback. A machine that already has a link driver keeps it.
    pub fn attach_printer(&mut self, printer: Printer) -> bool {
        if self.link.is_some() || self.sio.has_driver() {
            return false;
        }
        self.with_sio(|sio, _| sio.set_driver(Some(Box::new(printer))));
        self.sio.has_driver()
    }

    /// Removes the attached serial driver (`GBSIOSetDriver(NULL)`).
    pub fn detach_serial_driver(&mut self) {
        self.with_sio(|sio, _| sio.detach_driver());
    }

    /// The installed lockstep node, when the serial unit has one.
    #[must_use]
    pub const fn link(&self) -> Option<&GbLink> {
        self.link.as_ref()
    }

    /// Whether the lockstep callbacks are sleeping this machine.
    #[must_use]
    pub fn link_asleep(&self) -> bool {
        self.link.as_ref().is_some_and(GbLink::asleep)
    }

    /// The serial driver's next event deadline.
    #[must_use]
    pub const fn link_next_event(&self) -> Option<i32> {
        self.link_event_at
    }

    /// Runs the serial driver's timing event.
    pub fn run_link_event(&mut self, cycles_late: u32) {
        self.link_event_at = None;
        self.with_sio(|sio, _| sio.run_driver_event(cycles_late));
    }

    /// `GBSIOWriteSB` through the I/O path.
    pub fn sio_write_sb(&mut self, value: u8) {
        self.io[usize::from(GB_REG_SB)] = value;
        self.with_sio(|sio, host| sio.write_sb(host, value));
    }

    /// `GBSIOWriteSC` through the I/O path.
    pub fn sio_write_sc(&mut self, value: u8) {
        self.io[usize::from(GB_REG_SC)] = value;
        self.with_sio(|sio, host| sio.write_sc(host, value));
    }

    /// Runs `f` with the bus moved out, syncing shared I/O/IE/IME state around it.
    pub fn with_memory<R>(&mut self, f: impl FnOnce(&mut Memory, &mut Self) -> R) -> R {
        let mut bus = self.memory.take().expect("memory is present");
        bus.io = self.io;
        bus.ie = self.ie;
        bus.ime = self.ime;
        let result = f(&mut bus, self);
        self.io = bus.io;
        self.ie = bus.ie;
        self.ime = bus.ime;
        self.hdma_active = bus.is_hdma;
        if self.active_region_dirty {
            self.active_region_dirty = false;
            bus.set_active_region(self, self.cpu.regs.pc);
        }
        if self.pending_hdma_mode3 {
            self.pending_hdma_mode3 = false;
            bus.hdma_remaining = 0x10;
            self.cpu_blocked = true;
            bus.deschedule_hdma();
            bus.schedule_hdma(self, 0);
        }
        self.memory = Some(bus);
        result
    }

    fn sync_memory_io(&mut self) {
        let io = self.io;
        self.with_memory(|bus, _| bus.io = io);
    }

    pub(crate) fn memory_present(&self) -> bool {
        self.memory.is_some()
    }

    pub(crate) fn take_memory(&mut self) -> Memory {
        self.memory.take().expect("memory is present")
    }

    pub(crate) fn restore_memory(&mut self, memory: Memory) {
        self.memory = Some(memory);
    }

    pub(crate) fn request_hdma_mode3(&mut self) {
        self.pending_hdma_mode3 = true;
    }

    pub(crate) fn fresh_video(&self) -> Video<RendererProxy> {
        Video::new(RendererProxy::new(self.renderer.clone()))
    }

    /* ---- gb.c: construction, reset and boot ---- */

    /// `GBReset`.
    pub fn reset(&mut self) {
        self.mbc.rom_bank0_offset = Some(0);
        self.detect_model();

        self.cpu.regs.b = 0;
        self.cpu.regs.d = 0;
        self.timer.internal_div = 0;
        self.cpu_blocked = false;
        self.early_exit = false;
        self.double_speed = 0;
        self.cpu.t_multiplier = 2;

        if self.yanked_rom_size != 0 {
            self.rom_size = self.yanked_rom_size;
            self.mbc.mbc_type = self.yanked_mbc;
            self.yanked_rom_size = 0;
        }

        self.sgb_bit = -1;
        self.sgb_controllers = 0;
        self.sgb_current_controller = 0;
        self.current_sgb_bits = 0;
        self.sgb_increment = false;
        self.sgb_transfer_pending = false;
        self.sgb_drain_pending = false;
        self.sgb_packet = [0; 16];

        self.timing_clear();
        self.with_memory(|bus, host| bus.reset(host));

        if self.bios_file.is_some() {
            let model = self.model;
            let compatible = self
                .bios_file
                .as_mut()
                .is_some_and(|file| Self::is_compatible_bios(&mut **file, model));
            if compatible {
                self.map_bios();
                self.cpu.regs.a = 0;
                self.cpu.regs.f = Flags(0);
                self.cpu.regs.c = 0;
                self.cpu.regs.e = 0;
                self.cpu.regs.h = 0;
                self.cpu.regs.l = 0;
                self.cpu.regs.sp = 0;
                self.cpu.regs.pc = 0;
            } else {
                self.bios_file = None;
            }
        }

        self.audio.style = match self.model {
            gb_memory::GbModel::MGB | gb_memory::GbModel::SGB2 => AudioStyle::Dmg,
            gb_memory::GbModel::AGB | gb_memory::GbModel::CGB | gb_memory::GbModel::SCGB => {
                AudioStyle::Cgb
            }
            _ => AudioStyle::Dmg,
        };
        self.audio.timing_factor = self.audio.style.timing_factor();

        self.video.deschedule_mode();
        self.video.deschedule_frame();
        self.with_video(|video, host| video.reset(host));
        self.sync_renderer_memory();
        self.sync_renderer_sgb();
        self.timer.deschedule_update();
        self.timer.deschedule_irq();
        self.timer.reset();
        Io::reset(self);
        self.sync_memory_io();
        self.with_audio(|audio, host| audio.reset(host));
        if self.bios_file.is_none() && !self.rom.is_empty() {
            self.skip_bios();
        } else {
            self.with_timer(|timer, host| timer.schedule_update(host, 0));
        }
        self.with_sio(|sio, _| {
            sio.deschedule_event();
            sio.reset();
        });

        self.with_memory(|bus, host| bus.set_active_region(host, host.cpu.regs.pc));

        self.sram_mask_writeback = false;
        self.savedata_unmask();
    }

    /// `GBDetectModel`.
    pub fn detect_model(&mut self) {
        if self.model != gb_memory::GbModel::AUTODETECT {
            return;
        }
        if self.bios_file.is_some() {
            let crc = {
                let file = self.bios_file.as_mut().expect("checked");
                Self::bios_crc32(&mut **file)
            };
            match crc {
                DMG_BIOS_CHECKSUM
                | DMG0_BIOS_CHECKSUM
                | FORTUNE_BIOS_CHECKSUM
                | GAMEFIGHTER_BIOS_CHECKSUM
                | MAXSTATION_BIOS_CHECKSUM => {
                    self.model = gb_memory::GbModel::DMG;
                }
                MGB_BIOS_CHECKSUM => self.model = gb_memory::GbModel::MGB,
                SGB_BIOS_CHECKSUM => self.model = gb_memory::GbModel::SGB,
                SGB2_BIOS_CHECKSUM => self.model = gb_memory::GbModel::SGB2,
                CGB_BIOS_CHECKSUM
                | CGB0_BIOS_CHECKSUM
                | CGBE_BIOS_CHECKSUM
                | KONGFENG_GBBC_BIOS_CHECKSUM => self.model = gb_memory::GbModel::CGB,
                AGB_BIOS_CHECKSUM | AGB0_BIOS_CHECKSUM => self.model = gb_memory::GbModel::AGB,
                _ => {
                    self.bios_file = None;
                }
            }
        }
        if self.model == gb_memory::GbModel::AUTODETECT && !self.rom.is_empty() {
            let cart = GbCartridge::from_rom(&self.rom);
            if cart.cgb() & 0x80 != 0 {
                self.model = gb_memory::GbModel::CGB;
            } else if cart.sgb == 0x03 && cart.old_licensee == 0x33 {
                self.model = gb_memory::GbModel::SGB;
            } else {
                self.model = gb_memory::GbModel::DMG;
            }
        }
    }

    /// `GBMapBIOS`.
    pub fn map_bios(&mut self) {
        let Some(file) = &mut self.bios_file else {
            return;
        };
        file.seek(0, SeekWhence::Start);
        let mut image = vec![0; GB_SIZE_CART_BANK0];
        let size = file.read(&mut image);
        image[size..].fill(0);
        if !self.rom.is_empty() {
            let copy = (GB_SIZE_CART_BANK0 - size).min(self.rom.len().saturating_sub(size));
            if copy > 0 {
                image[size..size + copy].copy_from_slice(&self.rom[size..size + copy]);
            }
            if size > 0x100 && self.rom.len() >= 0x200 {
                image[0x100..0x200].copy_from_slice(&self.rom[0x100..0x200]);
            }
        }
        self.bios = Some(image);
    }

    /// `GBUnmapBIOS`.
    pub fn unmap_bios(&mut self) {
        if self.io[usize::from(gb_io::GB_REG_BANK)] == 0xFF && self.bios.is_some() {
            self.bios = None;
            if self.mbc.mbc_type == MbcMapper::Mmm01 {
                let bank = (self.rom_size / GB_SIZE_CART_BANK0).wrapping_sub(2) as i32;
                self.switch_bank0(bank);
            } else {
                self.switch_bank0(0);
            }
        }
        if self.model == gb_memory::GbModel::AGB && self.cpu.regs.pc == 0x100 {
            self.cpu.regs.b = 1;
        }
    }

    /// `GBSkipBIOS`.
    pub fn skip_bios(&mut self) {
        let cart = GbCartridge::from_rom(&self.rom);
        let mut next_div = 0;

        match self.model {
            gb_memory::GbModel::AUTODETECT | gb_memory::GbModel::DMG => {
                if self.model == gb_memory::GbModel::AUTODETECT {
                    self.model = gb_memory::GbModel::DMG;
                }
                self.cpu.regs.a = 1;
                self.cpu.regs.f = Flags(0xB0);
                self.cpu.regs.c = 0x13;
                self.cpu.regs.e = 0xD8;
                self.cpu.regs.h = 1;
                self.cpu.regs.l = 0x4D;
                self.timer.internal_div = 0xABC;
                next_div = 4;
            }
            gb_memory::GbModel::SGB => {
                self.cpu.regs.a = 1;
                self.cpu.regs.f = Flags(0);
                self.cpu.regs.c = 0x14;
                self.cpu.regs.e = 0;
                self.cpu.regs.h = 0xC0;
                self.cpu.regs.l = 0x60;
                self.timer.internal_div = 0xD85;
                next_div = 8;
            }
            gb_memory::GbModel::MGB => {
                self.cpu.regs.a = 0xFF;
                self.cpu.regs.f = Flags(0xB0);
                self.cpu.regs.c = 0x13;
                self.cpu.regs.e = 0xD8;
                self.cpu.regs.h = 1;
                self.cpu.regs.l = 0x4D;
                self.timer.internal_div = 0xABC;
                next_div = 4;
            }
            gb_memory::GbModel::SGB2 => {
                self.cpu.regs.a = 0xFF;
                self.cpu.regs.f = Flags(0);
                self.cpu.regs.c = 0x14;
                self.cpu.regs.e = 0;
                self.cpu.regs.h = 0xC0;
                self.cpu.regs.l = 0x60;
                self.timer.internal_div = 0xD84;
                next_div = 8;
            }
            gb_memory::GbModel::AGB | gb_memory::GbModel::CGB | gb_memory::GbModel::SCGB => {
                if self.model == gb_memory::GbModel::AGB {
                    self.cpu.regs.b = 1;
                }
                self.cpu.regs.a = 0x11;
                self.cpu.regs.f = if self.model == gb_memory::GbModel::AGB {
                    Flags(0)
                } else {
                    Flags(0x80)
                };
                self.cpu.regs.c = 0;
                self.cpu.regs.h = 0;
                if cart.cgb() & 0x80 != 0 {
                    self.cpu.regs.d = 0xFF;
                    self.cpu.regs.e = 0x56;
                    self.cpu.regs.l = 0x0D;
                    self.timer.internal_div = 0x2F0;
                } else {
                    self.cpu.regs.e = 0x08;
                    self.cpu.regs.l = 0x7C;
                    self.timer.internal_div = 0x260;
                    self.model = gb_memory::GbModel::DMG;
                    self.io[usize::from(gb_io::GB_REG_KEY1)] = 0xFF;
                    self.io[usize::from(gb_io::GB_REG_BCPS)] = 0x88;
                    self.io[usize::from(gb_io::GB_REG_OCPS)] = 0x90;
                    self.io[usize::from(gb_io::GB_REG_SVBK)] = 0xFF;
                    self.with_video(|video, host| video.disable_cgb(host));
                }
                self.with_memory(|bus, _| bus.hram = CGB_BIOS_HRAM);
                next_div = 0xC;
            }
            _ => {}
        }

        for i in 0..cart.logo.len() {
            let byte = self.rom.get(0x104 + i).copied().unwrap_or(0);
            let mut output0 = 0;
            let mut output1 = 0;
            output0 |= byte & 0x80;
            output0 |= (byte & 0x40) >> 1;
            output0 |= (byte & 0x20) >> 2;
            output0 |= (byte & 0x10) >> 3;
            output0 |= output0 >> 1;
            output1 |= (byte & 0x08) << 3;
            output1 |= (byte & 0x04) << 2;
            output1 |= (byte & 0x02) << 1;
            output1 |= byte & 0x01;
            output1 |= output1 << 1;

            let patches = [
                (0x8010 + i as u16 * 8, output0),
                (0x8012 + i as u16 * 8, output0),
                (0x8014 + i as u16 * 8, output1),
                (0x8016 + i as u16 * 8, output1),
            ];
            self.with_memory(|bus, host| {
                for (address, value) in patches {
                    bus.patch8(host, address, value as i8, 0);
                }
            });
        }
        let model = self.model;
        self.with_memory(|bus, host| {
            for (i, value) in REGISTERED_TRADEMARK.iter().enumerate() {
                bus.patch8(host, 0x8190 + i as u16 * 2, *value as i8, 0);
            }
            if model < gb_memory::GbModel::CGB {
                for i in 0..12u16 {
                    bus.patch8(host, 0x9904 + i, (i + 1) as i8, 0);
                    bus.patch8(host, 0x9924 + i, (i + 13) as i8, 0);
                }
                bus.patch8(host, 0x9910, 0x19, 0);
            }
        });

        if self.mbc.mbc_type == MbcMapper::UnlSachenMmc2
            && let MbcState::Sachen(state) = &mut self.mbc.state
        {
            state.locked = gb_mbc::GB_SACHEN_UNLOCKED;
        }

        self.cpu.regs.sp = 0xFFFE;
        self.cpu.regs.pc = 0x100;

        self.timer.next_div = GB_DMG_DIV_PERIOD * (16 - next_div);
        let next_div = self.timer.next_div;
        self.timer.deschedule_update();
        self.with_timer(|timer, host| timer.schedule_update(host, next_div));

        if self.bios_file.is_some() {
            self.unmap_bios();
        }

        for (register, value) in [
            (gb_io::GB_REG_NR52, 0xF1),
            (gb_io::GB_REG_NR14, 0x3F),
            (gb_io::GB_REG_NR10, 0x80),
            (gb_io::GB_REG_NR11, 0xBF),
            (gb_io::GB_REG_NR12, 0xF3),
            (gb_io::GB_REG_NR13, 0xF3),
            (gb_io::GB_REG_NR24, 0x3F),
            (gb_io::GB_REG_NR21, 0x3F),
            (gb_io::GB_REG_NR22, 0x00),
            (gb_io::GB_REG_NR34, 0x3F),
            (gb_io::GB_REG_NR30, 0x7F),
            (gb_io::GB_REG_NR31, 0xFF),
            (gb_io::GB_REG_NR32, 0x9F),
            (gb_io::GB_REG_NR44, 0x3F),
            (gb_io::GB_REG_NR41, 0xFF),
            (gb_io::GB_REG_NR42, 0x00),
            (gb_io::GB_REG_NR43, 0x00),
            (gb_io::GB_REG_NR50, 0x77),
            (gb_io::GB_REG_NR51, 0xF3),
            (gb_io::GB_REG_LCDC, 0x91),
        ] {
            Io::write(self, register, value);
        }
        self.io[usize::from(gb_io::GB_REG_BANK)] = 0x1;
        self.with_video(|video, host| video.skip_bios(host));
        self.sync_memory_io();
    }

    /* ---- gb.c: ROM and save handling ---- */

    /// `GBLoadGBX`.
    pub fn load_gbx(metadata: &mut GbxMetadata, file: &mut dyn File) -> bool {
        let Some(footer) = read_at(file, -16, 16) else {
            return false;
        };
        let gbx_size = i32::from_be_bytes([footer[0], footer[1], footer[2], footer[3]]);
        let version = u32::from_be_bytes([footer[4], footer[5], footer[6], footer[7]]);
        if &footer[12..16] != b"GBX!" || gbx_size != 0x40 || version != 1 {
            return false;
        }
        let Some(footer) = read_at(file, -i64::from(gbx_size), 16) else {
            return false;
        };
        *metadata = GbxMetadata::default();
        metadata.mbc = mbc_from_gbx([footer[0], footer[1], footer[2], footer[3]]) as i32;
        if footer[4] == 1 {
            metadata.battery = true;
        }
        if footer[5] == 1 {
            metadata.rumble = true;
            if metadata.mbc == MbcMapper::Mbc5 as i32 {
                metadata.mbc = MbcMapper::Mbc5Rumble as i32;
            }
        }
        if footer[6] == 1 {
            metadata.timer = true;
            if metadata.mbc == MbcMapper::Mbc3 as i32 {
                metadata.mbc = MbcMapper::Mbc3Rtc as i32;
            }
        }
        metadata.rom_size = u32::from_be_bytes([footer[8], footer[9], footer[10], footer[11]]);
        metadata.ram_size = u32::from_be_bytes([footer[12], footer[13], footer[14], footer[15]]);
        let mut vars = [0u8; 32];
        file.read(&mut vars);
        metadata.mapper_vars = vars;
        if &footer[0..4] == b"MBC1" {
            metadata.mapper_vars[0] = 5;
        } else if &footer[0..4] == b"MB1M" {
            metadata.mapper_vars[0] = 4;
        }
        true
    }

    /// `GBLoadROM`.
    pub fn load_rom(&mut self, mut file: Box<dyn File>) -> bool {
        self.unload_rom();
        let file_size = file.size().max(0) as usize;
        let mut metadata = GbxMetadata::default();
        if Self::load_gbx(&mut metadata, &mut *file) {
            self.gbx = metadata;
            let body = file_size.saturating_sub(0x40);
            if self.gbx.rom_size as usize <= body {
                self.pristine_rom_size = self.gbx.rom_size as usize;
            } else {
                self.pristine_rom_size = body;
            }
        } else {
            self.pristine_rom_size = file_size;
        }
        file.seek(0, SeekWhence::Start);
        self.rom_file = Some(file);
        if self.pristine_rom_size > GB_SIZE_CART_MAX {
            self.pristine_rom_size = GB_SIZE_CART_MAX;
        }
        let mut data = vec![0u8; self.pristine_rom_size];
        let read = self
            .rom_file
            .as_mut()
            .map_or(0, |file| file.read(&mut data));
        if read < self.pristine_rom_size {
            return false;
        }
        if self.pristine_rom_size < GB_SIZE_CART_BANK0 {
            self.is_pristine = false;
            data.resize(GB_SIZE_CART_BANK0, 0);
            self.rom_size = GB_SIZE_CART_BANK0;
        } else {
            self.is_pristine = true;
            self.rom_size = self.pristine_rom_size;
        }
        self.rom = data;
        self.yanked_rom_size = 0;
        self.rom_crc32 = crc32(&self.rom);
        self.mbc_reset();
        if self.bios.is_none() {
            self.switch_bank0(0);
        }
        self.with_memory(|bus, host| bus.set_active_region(host, host.cpu.regs.pc));
        true
    }

    /// `GBYankROM`.
    pub fn yank_rom(&mut self) {
        self.yanked_rom_size = self.rom_size;
        self.yanked_mbc = self.mbc.mbc_type;
        self.rom_size = 0;
        self.mbc.mbc_type = MbcMapper::None;
        self.mbc_reset();
        self.with_memory(|bus, host| bus.set_active_region(host, host.cpu.regs.pc));
    }

    fn sram_deinit(&mut self) {
        // `GBSramDeinit` writes the RTC footer back when `sramVf == sramRealVf`.
        if self.sram_real_file.is_some() && !self.sram_masked {
            self.write_rtc_save();
        }
        self.sram_file = None;
        self.sram.clear();
    }

    /// `GBLoadSave`.
    pub fn load_save(&mut self, mut file: Box<dyn File>) -> bool {
        self.sram_deinit();
        let size = file.size().max(0) as usize;
        self.sram_real_file = Some(file);
        self.sram_masked = false;
        if self.sram_size != 0 {
            self.resize_sram(self.sram_size);
            self.read_save_file(size, false);
            self.read_rtc_save();
        }
        self.sram_file = None;
        true
    }

    fn read_save_file(&mut self, size: usize, masked: bool) {
        let mut data = vec![0u8; size];
        let read = if masked {
            self.sram_file.as_mut().map_or(0, |file| {
                file.seek(0, SeekWhence::Start);
                file.read(&mut data)
            })
        } else {
            self.sram_real_file.as_mut().map_or(0, |file| {
                file.seek(0, SeekWhence::Start);
                file.read(&mut data)
            })
        };
        data.truncate(read);
        let target = self.sram.len();
        if data.len() < target {
            data.resize(target, 0xFF);
        }
        let copy = target.min(data.len());
        self.sram[..copy].copy_from_slice(&data[..copy]);
    }

    /// `GBResizeSram`.
    pub fn resize_sram(&mut self, size: usize) {
        if !self.sram.is_empty() && size <= self.sram_size {
            return;
        }
        if size > self.sram.len() {
            self.sram.resize(size, 0xFF);
        } else {
            self.sram.truncate(size);
        }
        self.sram_size = self.sram_size.max(size);
        if self.sram_size != self.sram.len() {
            self.sram.resize(self.sram_size, 0xFF);
        }
    }

    /// `GBSramClean`.
    pub fn sram_clean(&mut self, frame_count: u32) {
        if self.sram_real_file.is_none() && !self.sram_masked {
            return;
        }
        if m_savedata_clean(&mut self.sram_dirty, &mut self.sram_dirt_age, frame_count) {
            if self.sram_mask_writeback {
                self.savedata_unmask();
            }
            self.write_rtc_save();
            if !self.sram_masked
                && let Some(file) = &mut self.sram_real_file
            {
                file.seek(0, SeekWhence::Start);
                file.write(&self.sram);
            }
            self.invoke_savedata_updated();
        }
    }

    /// `GBSavedataMask`.
    pub fn savedata_mask(&mut self, mut file: Box<dyn File>, writeback: bool) {
        self.sram_deinit();
        let size = file.size().max(0) as usize;
        self.sram_masked = true;
        self.sram_mask_writeback = writeback;
        self.resize_sram(self.sram_size.max(size));
        self.sram_file = Some(file);
        self.read_save_file(size, true);
    }

    /// `GBSavedataUnmask`.
    pub fn savedata_unmask(&mut self) {
        if self.sram_real_file.is_none() || !self.sram_masked {
            return;
        }
        if self.sram_mask_writeback {
            if let Some(file) = &mut self.sram_real_file {
                file.seek(0, SeekWhence::Start);
                file.write(&self.sram);
            }
            self.sram_mask_writeback = false;
        }
        self.sram_masked = false;
        self.sram_file = None;
    }

    /// `GBUnloadROM`.
    pub fn unload_rom(&mut self) {
        self.bios = None;
        self.rom.clear();
        self.mbc.mbc_type = MbcMapper::AutoDetect;
        self.is_pristine = false;
        self.pristine_rom_size = 0;
        self.rom_size = 0;
        if self.sram_dirty == 0 {
            self.sram_mask_writeback = false;
        }
        self.savedata_unmask();
        self.sram_deinit();
        self.sram_size = 0;
        self.sram_real_file = None;
        self.sram_file = None;
        self.rom_file = None;
    }

    /// `GBSynthesizeROM`.
    pub fn synthesize_rom(file: &mut dyn File) {
        let cart = GbCartridge {
            logo: {
                let mut logo = [0; 48];
                logo[..4].copy_from_slice(&KNOWN_HEADER);
                logo
            },
            ..GbCartridge::default()
        };
        file.seek(0x100, SeekWhence::Start);
        let bytes = cart_bytes(&cart);
        file.write(&bytes);
    }

    /// `GBLoadBIOS`.
    pub fn load_bios(&mut self, file: Box<dyn File>) {
        self.bios_file = Some(file);
    }

    /// `GBApplyPatch`.
    pub fn apply_patch(&mut self, patch: &mut dyn Patch) -> bool {
        let patched_size = patch.output_size(self.rom_size);
        if patched_size == 0 {
            return false;
        }
        let patched_size = patched_size.min(GB_SIZE_CART_MAX);
        let cart_type = self.rom.get(0x147).copied().unwrap_or(0);
        let mut new_rom = vec![0u8; GB_SIZE_CART_MAX];
        let input_len = self.pristine_rom_size.min(self.rom.len());
        if !patch.apply(&self.rom[..input_len], &mut new_rom[..patched_size]) {
            return false;
        }
        new_rom.truncate(patched_size);
        self.is_pristine = false;
        self.rom = new_rom;
        self.rom_size = patched_size;
        let new_type = self.rom.get(0x147).copied().unwrap_or(0);
        if new_type != cart_type {
            self.mbc.mbc_type = MbcMapper::AutoDetect;
            let mut mbc = self.mbc;
            mbc.init(self);
            self.mbc = mbc;
        }
        self.rom_crc32 = crc32(&self.rom);
        self.with_memory(|bus, host| bus.set_active_region(host, host.cpu.regs.pc));
        true
    }

    /// `GBDestroy`.
    pub fn destroy(&mut self) {
        self.unmap_bios();
        self.unload_rom();
        self.bios_file = None;
        self.with_sio(|sio, _| sio.deinit());
        self.video.deinit();
    }

    /* ---- gb.c: boot ROM checks ---- */

    /// `GBIsBIOS`.
    #[must_use]
    pub fn is_bios(file: &mut dyn File) -> bool {
        matches!(
            Self::bios_crc32(file),
            DMG_BIOS_CHECKSUM
                | DMG0_BIOS_CHECKSUM
                | MGB_BIOS_CHECKSUM
                | SGB_BIOS_CHECKSUM
                | SGB2_BIOS_CHECKSUM
                | CGB_BIOS_CHECKSUM
                | CGB0_BIOS_CHECKSUM
                | CGBE_BIOS_CHECKSUM
                | AGB_BIOS_CHECKSUM
                | AGB0_BIOS_CHECKSUM
                | FORTUNE_BIOS_CHECKSUM
                | GAMEFIGHTER_BIOS_CHECKSUM
                | KONGFENG_GBBC_BIOS_CHECKSUM
                | MAXSTATION_BIOS_CHECKSUM
        )
    }

    /// `GBIsCompatibleBIOS`.
    #[must_use]
    pub fn is_compatible_bios(file: &mut dyn File, model: gb_memory::GbModel) -> bool {
        match Self::bios_crc32(file) {
            DMG_BIOS_CHECKSUM
            | DMG0_BIOS_CHECKSUM
            | MGB_BIOS_CHECKSUM
            | SGB_BIOS_CHECKSUM
            | SGB2_BIOS_CHECKSUM
            | FORTUNE_BIOS_CHECKSUM
            | GAMEFIGHTER_BIOS_CHECKSUM
            | MAXSTATION_BIOS_CHECKSUM => model < gb_memory::GbModel::CGB,
            CGB_BIOS_CHECKSUM
            | CGB0_BIOS_CHECKSUM
            | CGBE_BIOS_CHECKSUM
            | AGB_BIOS_CHECKSUM
            | AGB0_BIOS_CHECKSUM
            | KONGFENG_GBBC_BIOS_CHECKSUM => model >= gb_memory::GbModel::CGB,
            _ => false,
        }
    }

    fn bios_crc32(file: &mut dyn File) -> u32 {
        let size = file.size();
        if size <= 0 || size > GB_SIZE_CART_BANK0 as i64 {
            return 0;
        }
        let mut data = vec![0u8; size as usize];
        file.seek(0, SeekWhence::Start);
        let read = file.read(&mut data);
        crc32(&data[..read])
    }

    /// `GBIsROM`.
    #[must_use]
    pub fn is_rom(file: &mut dyn File) -> bool {
        if file.seek(0x100, SeekWhence::Start) < 0 {
            return false;
        }
        let mut header = [0u8; 0x100];
        if file.read(&mut header) < header.len() {
            return false;
        }
        if header[4..8] == KNOWN_HEADER || header[4..8] == KNOWN_HEADER_SACHEN {
            return true;
        }
        if header[0x04] == KNOWN_HEADER[0]
            && header[0x44] == KNOWN_HEADER[1]
            && header[0x14] == KNOWN_HEADER[2]
            && header[0x54] == KNOWN_HEADER[3]
        {
            return true;
        }
        if header[0x04] == KNOWN_HEADER_SACHEN[0]
            && header[0x44] == KNOWN_HEADER_SACHEN[1]
            && header[0x14] == KNOWN_HEADER_SACHEN[2]
            && header[0x54] == KNOWN_HEADER_SACHEN[3]
        {
            return true;
        }
        let Some(footer) = read_at(file, -16, 16) else {
            return false;
        };
        let size = u32::from_be_bytes([footer[0], footer[1], footer[2], footer[3]]);
        let version = u32::from_be_bytes([footer[4], footer[5], footer[6], footer[7]]);
        &footer[12..16] == b"GBX!" && size == 0x40 && version == 1
    }

    /// `GBGetGameInfo`.
    #[must_use]
    pub fn get_game_info(&self) -> GameInfo {
        let mut info = GameInfo::default();
        if self.rom.is_empty() {
            return info;
        }
        let cart = GbCartridge::from_rom(&self.rom);
        info.system = if cart.cgb() == 0xC0 {
            *b"CGB\0"
        } else {
            *b"DMG\0"
        };
        if cart.old_licensee != 0x33 {
            info.title[..16].copy_from_slice(&cart.title_long);
            let text = format!("{:02X}", cart.old_licensee);
            info.maker[..2].copy_from_slice(&text.as_bytes()[..2]);
        } else {
            info.title[..11].copy_from_slice(cart.title_short());
            info.code[..4].copy_from_slice(cart.maker_code());
            info.maker[..2].copy_from_slice(&cart.licensee);
        }
        info.version = cart.version;
        info
    }

    /// `GBFrameStarted`.
    pub fn frame_started(&mut self) {
        Io::test_keypad_irq(self);
        self.invoke_video_frame_started();
    }

    /// `GBFrameEnded`.
    pub fn frame_ended(&mut self) {
        if self.sgb_transfer_pending {
            self.request_sgb_drain();
        }
        self.sram_clean(self.video.frame_counter);
        let now = self.current_time();
        if let Some(rumble) = &mut self.rumble {
            self.last_rumble = now;
            rumble.integrate((GB_VIDEO_TOTAL_LENGTH << 1) as u32);
        }
        if self.stream.is_some() {
            let handle = self.renderer.clone();
            let guard = handle.borrow();
            let (stride, pixels) = guard
                .as_ref()
                .map_or((0, &[][..]), |renderer| renderer.get_pixels());
            if let Some(stream) = &mut self.stream {
                stream.post_video_frame(pixels, stride);
            }
        }
        self.invoke_video_frame_ended();
    }

    /// `GBInterrupt`.
    pub fn interrupt(&mut self) {
        self.early_exit = true;
        self.interrupt_count = self.interrupt_count.wrapping_add(1);
    }

    /// `GBUpdateIRQs`.
    pub fn update_irqs(&mut self) {
        self.irq_update_count = self.irq_update_count.wrapping_add(1);
        let irqs = self.ie & self.io[usize::from(GB_REG_IF)] & 0x1F;
        if irqs == 0 {
            self.cpu.irq_pending = false;
            return;
        }
        self.cpu.halted = false;
        if !self.ime {
            self.cpu.irq_pending = false;
            return;
        }
        if self.cpu.irq_pending {
            return;
        }
        self.cpu.irq_pending = true;
        self.irq_raise_count = self.irq_raise_count.wrapping_add(1);
    }

    /// `GBSetInterrupts`.
    pub fn set_interrupts(&mut self, enable: bool) {
        self.ei_pending_when = None;
        if !enable {
            self.ime = false;
            self.update_irqs();
        } else {
            let when = 4 * self.cpu.t_multiplier;
            self.ei_pending_when = Some(self.current_time().wrapping_add(when));
        }
    }

    /// `GBIRQVector`.
    pub fn irq_vector(&mut self) -> u16 {
        let irqs = self.ie & self.io[usize::from(GB_REG_IF)];
        let if_reg = usize::from(GB_REG_IF);
        for (bit, vector) in [
            (GB_IRQ_VBLANK, GB_VECTOR_VBLANK),
            (GB_IRQ_LCDSTAT, GB_VECTOR_LCDSTAT),
            (GB_IRQ_TIMER, GB_VECTOR_TIMER),
            (GB_IRQ_SIO, GB_VECTOR_SIO),
            (GB_IRQ_KEYPAD, GB_VECTOR_KEYPAD),
        ] {
            if irqs & (1 << bit) != 0 {
                self.io[if_reg] &= !(1 << bit);
                return vector;
            }
        }
        0
    }

    /// `GBHalt`.
    pub fn halt(&mut self) {
        if self.ie & self.io[usize::from(GB_REG_IF)] & 0x1F == 0 {
            self.advance_cycles_state();
            self.cpu.execution_state.0 = self.cpu.execution_state.0.wrapping_sub(1) & 3;
            self.cpu.halted = true;
        } else if !self.ime {
            self.cpu.execution_state = ExecutionState::HALT_BUG;
        }
    }

    /// `GBStop`.
    pub fn stop(&mut self) {
        if self.model >= gb_memory::GbModel::CGB
            && self.io[usize::from(gb_io::GB_REG_KEY1)] & 1 != 0
        {
            self.double_speed ^= 1;
            self.cpu.t_multiplier = 2 - self.double_speed as i32;
            self.io[usize::from(gb_io::GB_REG_KEY1)] = 0;
            self.io[usize::from(gb_io::GB_REG_KEY1)] |= (self.double_speed << 7) as u8;
        } else {
            let joyp = self.io[usize::from(gb_io::GB_REG_JOYP)];
            let sleep = !(joyp & 0x30) != 0;
            if sleep {
                self.invoke_sleep();
            } else {
                self.invoke_shutdown();
            }
        }
    }

    /// `GBIllegal`.
    pub fn illegal(&mut self) {
        self.ime = false;
        self.cpu.regs.pc = self.cpu.regs.pc.wrapping_sub(1);
    }

    fn advance_cycles_state(&mut self) {
        let state_mask = 4 * (2 - self.double_speed) - 1;
        let state_offset = ((self.cpu.next_event.wrapping_sub(self.cpu.cycles)
            & state_mask as i32)
            >> u32::from(self.double_speed == 0))
            & 3;
        self.cpu.cycles = self.cpu.next_event;
        self.cpu.execution_state.0 =
            ((i32::from(self.cpu.execution_state.0) + state_offset) & 3) as u8;
    }

    /// `GBProcessEvents`.
    pub fn process_events(&mut self) {
        let was_halted = self.cpu.halted;
        loop {
            loop {
                let cycles = self.cpu.cycles;
                self.cpu.cycles = 0;
                self.cpu.next_event = i32::MAX;

                let mut next_event = cycles;
                loop {
                    next_event = self.advance_units(next_event);
                    if !self.cpu_blocked {
                        break;
                    }
                }
                self.cpu.next_event = next_event;

                if self.cpu.halted {
                    self.advance_cycles_state();
                    if self.ie == 0 || !self.ime {
                        break;
                    }
                }
                if self.early_exit {
                    break;
                }
                if self.cpu.cycles < self.cpu.next_event {
                    break;
                }
            }
            if self.cpu_blocked {
                self.advance_cycles_state();
            }
            if !was_halted || self.cpu.execution_state.0 & 3 == ExecutionState::FETCH.0 {
                break;
            }
            let next_fetch = (i32::from(ExecutionState::FETCH.0)
                - i32::from(self.cpu.execution_state.0))
                * self.cpu.t_multiplier;
            if next_fetch < self.cpu.next_event {
                self.cpu.cycles = self.cpu.cycles.wrapping_add(next_fetch);
                self.cpu.execution_state = ExecutionState::FETCH;
                break;
            }
            self.advance_cycles_state();
        }
        self.early_exit = false;
    }

    /// `mTimingClear`.
    pub fn timing_clear(&mut self) {
        self.master_cycles = 0;
        self.global_cycles = 0;
        self.ei_pending_when = None;
        self.audio_sample_when = None;
        self.video.set_master_cycles(0);
        self.video.deschedule_mode();
        self.video.deschedule_frame();
        self.timer.master_cycles = 0;
        self.timer.deschedule_update();
        self.timer.deschedule_irq();
        self.sio.master_cycles = 0;
        self.sio.deschedule_event();
        self.link_event_at = None;
        self.with_memory(|bus, _| {
            bus.master_cycles = 0;
            bus.deschedule_dma();
            bus.deschedule_hdma();
        });
    }

    /// `mTimingTick`: advances every unit clock by `cycles` and drains the due events.
    pub fn advance_units(&mut self, cycles: i32) -> i32 {
        // `mTimingTick` moves `masterCycles` to its final value first, then runs every event
        // that is due against that fixed clock. Scheduling inside a callback therefore uses
        // the final time, not the deadline of the event being run.
        self.advance_clocks(cycles.max(0));
        self.dispatch_due_events();
        let io = self.io;
        self.with_memory(|bus, _| bus.io = io);
        self.next_event_delta()
    }

    fn advance_clocks(&mut self, cycles: i32) {
        if cycles == 0 {
            return;
        }
        self.master_cycles = self.master_cycles.wrapping_add(cycles);
        self.global_cycles = self.global_cycles.wrapping_add(cycles as u32 as u64);
        let video_cycles = self.video.master_cycles().wrapping_add(cycles);
        self.video.set_master_cycles(video_cycles);
        self.timer.master_cycles = self.timer.master_cycles.wrapping_add(cycles);
        self.sio.master_cycles = self.sio.master_cycles.wrapping_add(cycles);
        self.with_memory(|bus, _| {
            bus.master_cycles = bus.master_cycles.wrapping_add(cycles);
        });
    }

    /// Distance to the earliest pending event (`mTimingNextEvent`).
    #[must_use]
    pub fn next_event_delta(&self) -> i32 {
        let now = self.current_time();
        let mut next = i32::MAX;
        next = next.min(self.video.next_event_time(self));
        next = next.min(self.timer.next_event_time(self));
        next = next.min(self.sio.next_event_time(self));
        if let Some(when) = self.link_event_at {
            next = next.min(when.wrapping_sub(now));
        }
        next = next.min(self.memory().next_event_time(self));
        if let Some(when) = self.audio_sample_when {
            next = next.min(when.wrapping_sub(now));
        }
        if let Some(when) = self.ei_pending_when {
            next = next.min(when.wrapping_sub(now));
        }
        next
    }

    /// Distance from `mTiming::masterCycles` to the earliest event, without the CPU's
    /// relative cycle offset. This is the value `mTimingSchedule` stores in `*nextEvent`.
    #[must_use]
    pub fn next_event_master_delta(&self) -> i32 {
        let master = self.master_cycles;
        let mut next = i32::MAX;
        if self.video.mode_scheduled() {
            next = next.min(self.video.mode_when().wrapping_sub(master));
        }
        if self.video.frame_scheduled() {
            next = next.min(self.video.frame_when().wrapping_sub(master));
        }
        if self.timer.update_scheduled() {
            next = next.min(self.timer.update_when().wrapping_sub(master));
        }
        if self.timer.irq_scheduled() {
            next = next.min(self.timer.irq_when().wrapping_sub(master));
        }
        if self.sio.event_scheduled() {
            next = next.min(self.sio.event_when().wrapping_sub(master));
        }
        if let Some(when) = self.link_event_at {
            next = next.min(when.wrapping_sub(master));
        }
        let memory = self.memory();
        let dma = memory.dma_event();
        if dma.scheduled {
            next = next.min(dma.when.wrapping_sub(master));
        }
        let hdma = memory.hdma_event();
        if hdma.scheduled {
            next = next.min(hdma.when.wrapping_sub(master));
        }
        if let Some(when) = self.audio_sample_when {
            next = next.min(when.wrapping_sub(master));
        }
        if let Some(when) = self.ei_pending_when {
            next = next.min(when.wrapping_sub(master));
        }
        next
    }

    fn dispatch_due_events(&mut self) {
        loop {
            let now = self.current_time();
            let mut best: Option<(i32, u32, EventKind)> = None;
            {
                let mut consider = |delta: i32, priority: u32, kind: EventKind| {
                    if delta <= 0 {
                        match best {
                            None => best = Some((delta, priority, kind)),
                            Some((best_delta, best_priority, _)) => {
                                if delta < best_delta
                                    || (delta == best_delta && priority < best_priority)
                                {
                                    best = Some((delta, priority, kind));
                                }
                            }
                        }
                    }
                };

                if let Some(when) = self.ei_pending_when {
                    consider(when.wrapping_sub(now), 0, EventKind::Ei);
                }
                if self.video.mode_scheduled() {
                    consider(
                        self.video.mode_when().wrapping_sub(now),
                        8,
                        EventKind::Video,
                    );
                }
                if self.video.frame_scheduled() {
                    consider(
                        self.video.frame_when().wrapping_sub(now),
                        9,
                        EventKind::Video,
                    );
                }
                if let Some(when) = self.audio_sample_when {
                    consider(
                        when.wrapping_sub(now),
                        AudioEvent::Sample.priority(),
                        EventKind::Audio,
                    );
                }
                if self.timer.irq_scheduled() {
                    consider(self.timer.until_irq(self), 0x20, EventKind::Timer);
                }
                if self.timer.update_scheduled() {
                    consider(self.timer.until_update(self), 0x21, EventKind::Timer);
                }
                if self.sio.event_scheduled() {
                    consider(self.sio.next_event_time(self), 0x30, EventKind::Sio);
                }
                if let Some(when) = self.link_event_at {
                    consider(when.wrapping_sub(now), 0x80, EventKind::Link);
                }
                let memory = self.memory();
                let dma = memory.dma_event();
                if dma.scheduled {
                    consider(dma.when.wrapping_sub(now), 0x40, EventKind::Memory);
                }
                let hdma = memory.hdma_event();
                if hdma.scheduled {
                    consider(hdma.when.wrapping_sub(now), 0x41, EventKind::Memory);
                }
            }

            let Some((_, _, kind)) = best else {
                break;
            };
            match kind {
                EventKind::Ei => {
                    self.ei_pending_when = None;
                    self.ime = true;
                    self.update_irqs();
                }
                EventKind::Audio => {
                    let when = self.audio_sample_when.unwrap_or(now);
                    self.audio_sample_when = None;
                    self.with_audio(|audio, host| {
                        audio.on_sample_event(host, now.wrapping_sub(when) as u32);
                    });
                }
                EventKind::Timer => {
                    self.with_timer(|timer, host| {
                        timer.tick(host, 0);
                    });
                }
                EventKind::Video => {
                    self.with_video(|video, host| {
                        video.tick(host, 0);
                    });
                }
                EventKind::Sio => {
                    self.with_sio(|sio, host| {
                        sio.tick(host, 0);
                    });
                }
                EventKind::Link => {
                    let when = self.link_event_at.unwrap_or(now);
                    self.link_event_at = None;
                    let late = now.wrapping_sub(when) as u32;
                    self.with_sio(|sio, _| sio.run_driver_event(late));
                }
                EventKind::Memory => {
                    self.with_memory(|bus, host| {
                        bus.tick(host, 0);
                    });
                }
            }
            if self.early_exit {
                break;
            }
        }
    }

    /* ---- unit access helpers (safe aliasing of `gb->unit` pointers) ---- */

    fn with_timer<R>(&mut self, f: impl FnOnce(&mut Timer, &mut Self) -> R) -> R {
        let mut timer = core::mem::replace(&mut self.timer, Timer::new());
        let result = f(&mut timer, self);
        self.timer = timer;
        result
    }

    fn with_video<R>(&mut self, f: impl FnOnce(&mut Video<RendererProxy>, &mut Self) -> R) -> R {
        let replacement = self.fresh_video();
        let mut video = core::mem::replace(&mut self.video, replacement);
        let result = f(&mut video, self);
        self.video = video;
        self.flush_sgb_drain();
        result
    }

    fn with_audio<R>(&mut self, f: impl FnOnce(&mut Audio, &mut Self) -> R) -> R {
        let mut audio = core::mem::replace(&mut self.audio, Audio::new(2048, AudioStyle::Dmg));
        let result = f(&mut audio, self);
        self.audio = audio;
        result
    }

    fn with_sio<R>(&mut self, f: impl FnOnce(&mut Sio, &mut Self) -> R) -> R {
        let mut sio = core::mem::replace(&mut self.sio, Sio::new());
        let link = self.link.as_ref().map(|link| link.host().clone());
        if let Some(host) = &link {
            host.push(GbLinkSnapshot {
                time: self.current_time(),
                double_speed: self.double_speed as i32,
                period: sio.period,
                remaining_bits: sio.remaining_bits,
                pending_sb: sio.pending_sb,
                sc: self.io[usize::from(GB_REG_SC)],
                driver_event_at: self.link_event_at,
                sio_event_at: sio.event_scheduled().then(|| sio.event_when()),
            });
        }
        let result = f(&mut sio, self);
        if let Some(host) = &link {
            let effects = host.pull();
            if let Some(bits) = effects.remaining_bits {
                sio.remaining_bits = bits;
            }
            if let Some(pending) = effects.pending_sb {
                sio.pending_sb = pending;
            }
            if let Some(when) = effects.sio_event_at {
                match when {
                    Some(when) => {
                        let delta = when.wrapping_sub(sio.current_time(self));
                        sio.deschedule_event();
                        sio.schedule_event(self, delta);
                    }
                    None => sio.deschedule_event(),
                }
            }
            self.link_event_at = effects.driver_event_at;
            if effects.interrupt {
                self.interrupt();
            }
        }
        self.sio = sio;
        result
    }

    fn switch_bank0(&mut self, bank: i32) {
        let mut mbc = self.mbc;
        mbc.switch_bank0(self, bank);
        self.mbc = mbc;
        self.active_region_dirty = true;
    }

    fn mbc_reset(&mut self) {
        let mut mbc = self.mbc;
        mbc.reset(self);
        self.mbc = mbc;
    }

    fn write_rtc_save(&mut self) {
        if self.sram_real_file.is_none() {
            return;
        }
        let mut data = self.sram.clone();
        let mut mbc = self.mbc;
        match mbc.mbc_type {
            MbcMapper::Mbc3Rtc => mbc.rtc_save_write(self, &mut data),
            MbcMapper::HuC3 => mbc.huc3_save_write(&mut data),
            MbcMapper::Tama5 => mbc.tama5_save_write(&mut data),
            _ => {}
        }
        self.mbc = mbc;
        if let Some(mut file) = self.sram_real_file.take() {
            file.seek(0, SeekWhence::Start);
            file.write(&data);
            self.sram_real_file = Some(file);
        }
        self.sram = data;
    }

    fn read_rtc_save(&mut self) {
        let mut mbc = self.mbc;
        match mbc.mbc_type {
            MbcMapper::Mbc3Rtc => mbc.rtc_save_read(&self.sram),
            MbcMapper::HuC3 => mbc.huc3_save_read(&self.sram),
            MbcMapper::Tama5 => mbc.tama5_save_read(&self.sram),
            _ => {}
        }
        self.mbc = mbc;
    }

    fn invoke_video_frame_started(&mut self) {
        if self
            .core_callbacks
            .iter()
            .any(|callbacks| callbacks.video_frame_started)
        {
            self.video_frame_started_count = self.video_frame_started_count.wrapping_add(1);
        }
    }

    fn invoke_video_frame_ended(&mut self) {
        if self
            .core_callbacks
            .iter()
            .any(|callbacks| callbacks.video_frame_ended)
        {
            self.video_frame_ended_count = self.video_frame_ended_count.wrapping_add(1);
        }
    }

    fn invoke_savedata_updated(&mut self) {
        if self
            .core_callbacks
            .iter()
            .any(|callbacks| callbacks.savedata_updated)
        {
            self.savedata_updated_count = self.savedata_updated_count.wrapping_add(1);
        }
    }

    fn invoke_sleep(&mut self) {
        if self.core_callbacks.iter().any(|callbacks| callbacks.sleep) {
            self.sleep_count = self.sleep_count.wrapping_add(1);
        }
    }

    fn invoke_shutdown(&mut self) {
        if self
            .core_callbacks
            .iter()
            .any(|callbacks| callbacks.shutdown)
        {
            self.shutdown_count = self.shutdown_count.wrapping_add(1);
        }
    }
}

#[derive(Clone, Copy)]
enum EventKind {
    Ei,
    Audio,
    Timer,
    Video,
    Sio,
    Link,
    Memory,
}

/// A ROM patch, replacing `struct Patch`.
pub trait Patch {
    /// `patch->outputSize`.
    fn output_size(&mut self, input_size: usize) -> usize;
    /// `patch->applyPatch`.
    fn apply(&mut self, input: &[u8], output: &mut [u8]) -> bool;
}

fn m_savedata_clean(dirty: &mut i32, dirt_age: &mut u32, frame_count: u32) -> bool {
    if *dirty & 1 != 0 {
        *dirt_age = frame_count;
        *dirty &= !1;
        *dirty |= 2;
    } else if *dirty & 2 != 0 && frame_count.wrapping_sub(*dirt_age) > 15 {
        *dirty = 0;
        return true;
    }
    false
}

/// `crc32(0, data, len)`.
#[must_use]
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn cart_bytes(cart: &GbCartridge) -> Vec<u8> {
    let mut bytes = vec![0u8; 0x50];
    bytes[0..4].copy_from_slice(&cart.entry);
    bytes[4..0x34].copy_from_slice(&cart.logo);
    bytes[0x34..0x44].copy_from_slice(&cart.title_long);
    bytes[0x44..0x46].copy_from_slice(&cart.licensee);
    bytes[0x46] = cart.sgb;
    bytes[0x47] = cart.mbc_type;
    bytes[0x48] = cart.rom_size;
    bytes[0x49] = cart.ram_size;
    bytes[0x4A] = cart.region;
    bytes[0x4B] = cart.old_licensee;
    bytes[0x4C] = cart.version;
    bytes[0x4D] = cart.header_checksum;
    bytes[0x4E..0x50].copy_from_slice(&cart.global_checksum.to_be_bytes());
    bytes
}

pub(crate) fn model_video(model: gb_memory::GbModel) -> VideoModel {
    VideoModel(model.0)
}

/// `GBNameToModel`.
#[must_use]
pub fn name_to_model(name: &str) -> gb_memory::GbModel {
    match name.to_ascii_uppercase().as_str() {
        "DMG" | "GB" => gb_memory::GbModel::DMG,
        "CGB" | "GBC" => gb_memory::GbModel::CGB,
        "AGB" | "GBA" => gb_memory::GbModel::AGB,
        "SGB" => gb_memory::GbModel::SGB,
        "MGB" => gb_memory::GbModel::MGB,
        "SGB2" => gb_memory::GbModel::SGB2,
        "SCGB" | "SGBC" => gb_memory::GbModel::SCGB,
        _ => gb_memory::GbModel::AUTODETECT,
    }
}

/// `GBModelToName`.
#[must_use]
pub fn model_to_name(model: gb_memory::GbModel) -> Option<&'static str> {
    match model {
        gb_memory::GbModel::DMG => Some("DMG"),
        gb_memory::GbModel::SGB => Some("SGB"),
        gb_memory::GbModel::MGB => Some("MGB"),
        gb_memory::GbModel::SGB2 => Some("SGB2"),
        gb_memory::GbModel::CGB => Some("CGB"),
        gb_memory::GbModel::AGB => Some("AGB"),
        gb_memory::GbModel::SCGB => Some("SCGB"),
        _ => None,
    }
}

/// The `struct SM83Core*`/`struct GB*` pair.
pub type SharedSystem = Rc<RefCell<GbSystem>>;

/// Creates the shared machine handle.
#[must_use]
pub fn shared_system() -> SharedSystem {
    Rc::new(RefCell::new(GbSystem::new()))
}

/// `GBValidModels`.
#[must_use]
pub fn valid_models(bank0: &[u8]) -> u8 {
    let cart = GbCartridge::from_rom(bank0);
    let mut models = match cart.cgb() {
        0x80 => gb_memory::GbModel::CGB.0 | gb_memory::GbModel::MGB.0,
        0xC0 => gb_memory::GbModel::CGB.0,
        _ => gb_memory::GbModel::MGB.0,
    };
    if cart.sgb == 0x03 && cart.old_licensee == 0x33 {
        models |= gb_memory::GbModel::SGB.0;
    }
    models
}
