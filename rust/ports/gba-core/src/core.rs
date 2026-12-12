//! The `mCore` facade for the GBA: `src/gba/core.c`.
//!
//! Every public method names the C entry point it replaces. The type keeps the same state the C
//! `struct GBACore` keeps: the options/configuration copy, the renderer-facing fields, the
//! callback list, the cached memory-block table, the override and the cheat device.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use core_config::CoreConfig;
use gba_audio::StereoSample;
use gba_cheats::GbaCheatDevice;
use gba_overrides::Override;
use gba_savedata::SavedataType;
use gba_serialize::Savestate;

use crate::board::{
    FrameEvent, GBA_ARM7TDMI_FREQUENCY, GBA_SIZE_BIOS, GBA_SIZE_EEPROM, GBA_SIZE_EEPROM512,
    GBA_SIZE_EWRAM, GBA_SIZE_FLASH1M, GBA_SIZE_FLASH512, GBA_SIZE_IWRAM, GBA_SIZE_OAM,
    GBA_SIZE_PALETTE_RAM, GBA_SIZE_ROM0, GBA_SIZE_SRAM, GBA_SIZE_SRAM512, GBA_SIZE_VRAM, GameInfo,
    GbaSystem, PeripheralHandle,
};
use crate::config::CoreOptions;
use crate::renderer::{RendererKind, RendererState, SoftwareRenderer};
use crate::util::crc32;
use crate::vfs::File;

/// `mColor` (a 32-bit XBGR pixel).
pub type Color = u32;

/// `enum mPlatform` value for the GBA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformKind {
    /// `mPLATFORM_GBA`.
    Gba = 0,
}

/// `enum mCoreChecksumType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChecksumType {
    /// `mCHECKSUM_CRC32`.
    Crc32,
    /// `mCHECKSUM_MD5`.
    Md5,
    /// `mCHECKSUM_SHA1`.
    Sha1,
}

/// `enum mCoreMemoryBlockFlags`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryBlockFlags(pub u32);

impl MemoryBlockFlags {
    /// `mCORE_MEMORY_READ`.
    pub const READ: Self = Self(0x01);
    /// `mCORE_MEMORY_WRITE`.
    pub const WRITE: Self = Self(0x02);
    /// `mCORE_MEMORY_RW`.
    pub const RW: Self = Self(0x03);
    /// `mCORE_MEMORY_WORM`.
    pub const WORM: Self = Self(0x04);
    /// `mCORE_MEMORY_MAPPED`.
    pub const MAPPED: Self = Self(0x10);
    /// `mCORE_MEMORY_VIRTUAL`.
    pub const VIRTUAL: Self = Self(0x20);

    const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// `struct mCoreMemoryBlock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryBlock {
    /// `id`: a `GBA_REGION_*` value, or `-1` for the virtual "all" block.
    pub id: i32,
    /// `internalName`.
    pub internal_name: &'static str,
    /// `shortName`.
    pub short_name: &'static str,
    /// `longName`.
    pub long_name: &'static str,
    /// `start`.
    pub start: u32,
    /// `end`.
    pub end: u32,
    /// `size`.
    pub size: usize,
    /// `flags`.
    pub flags: MemoryBlockFlags,
    /// `maxSegment`.
    pub max_segment: u16,
    /// `segmentStart`.
    pub segment_start: u32,
}

const MB_VIRTUAL: MemoryBlock = MemoryBlock {
    id: -1,
    internal_name: "mem",
    short_name: "All",
    long_name: "All",
    start: 0,
    end: 0x1000_0000,
    size: 0x1000_0000,
    flags: MemoryBlockFlags::VIRTUAL,
    max_segment: 0,
    segment_start: 0,
};

#[allow(clippy::too_many_arguments)]
const fn mb(
    id: i32,
    internal: &'static str,
    short: &'static str,
    long: &'static str,
    start: u32,
    end: u32,
    size: usize,
    flags: MemoryBlockFlags,
) -> MemoryBlock {
    MemoryBlock {
        id,
        internal_name: internal,
        short_name: short,
        long_name: long,
        start,
        end,
        size,
        flags,
        max_segment: 0,
        segment_start: 0,
    }
}

macro_rules! base_blocks {
    () => {
        [
            MB_VIRTUAL,
            mb(
                0x0,
                "bios",
                "BIOS",
                "BIOS (16kiB)",
                0,
                0x4000,
                GBA_SIZE_BIOS,
                MemoryBlockFlags::MAPPED.union(MemoryBlockFlags::READ),
            ),
            mb(
                0x2,
                "wram",
                "EWRAM",
                "Working RAM (256kiB)",
                0x0200_0000,
                0x0204_0000,
                GBA_SIZE_EWRAM,
                MemoryBlockFlags::MAPPED.union(MemoryBlockFlags::RW),
            ),
            mb(
                0x3,
                "iwram",
                "IWRAM",
                "Internal Working RAM (32kiB)",
                0x0300_0000,
                0x0300_8000,
                GBA_SIZE_IWRAM,
                MemoryBlockFlags::MAPPED.union(MemoryBlockFlags::RW),
            ),
            mb(
                0x4,
                "io",
                "MMIO",
                "Memory-Mapped I/O",
                0x0400_0000,
                0x0400_0400,
                0x400,
                MemoryBlockFlags::MAPPED.union(MemoryBlockFlags::RW),
            ),
            mb(
                0x5,
                "palette",
                "Palette",
                "Palette RAM (1kiB)",
                0x0500_0000,
                0x0500_0400,
                GBA_SIZE_PALETTE_RAM,
                MemoryBlockFlags::MAPPED.union(MemoryBlockFlags::RW),
            ),
            mb(
                0x6,
                "vram",
                "VRAM",
                "Video RAM (96kiB)",
                0x0600_0000,
                0x0601_8000,
                GBA_SIZE_VRAM,
                MemoryBlockFlags::MAPPED.union(MemoryBlockFlags::RW),
            ),
            mb(
                0x7,
                "oam",
                "OAM",
                "OBJ Attribute Memory (1kiB)",
                0x0700_0000,
                0x0700_0400,
                GBA_SIZE_OAM,
                MemoryBlockFlags::MAPPED.union(MemoryBlockFlags::RW),
            ),
            mb(
                0x8,
                "cart0",
                "ROM",
                "Game Pak (32MiB)",
                0x0800_0000,
                0x0A00_0000,
                GBA_SIZE_ROM0,
                MemoryBlockFlags::MAPPED
                    .union(MemoryBlockFlags::READ)
                    .union(MemoryBlockFlags::WORM),
            ),
            mb(
                0xA,
                "cart1",
                "ROM WS1",
                "Game Pak (Waitstate 1)",
                0x0A00_0000,
                0x0C00_0000,
                GBA_SIZE_ROM0,
                MemoryBlockFlags::MAPPED
                    .union(MemoryBlockFlags::READ)
                    .union(MemoryBlockFlags::WORM),
            ),
            mb(
                0xC,
                "cart2",
                "ROM WS2",
                "Game Pak (Waitstate 2)",
                0x0C00_0000,
                0x0E00_0000,
                GBA_SIZE_ROM0,
                MemoryBlockFlags::MAPPED
                    .union(MemoryBlockFlags::READ)
                    .union(MemoryBlockFlags::WORM),
            ),
        ]
    };
}

static BLOCKS: [MemoryBlock; 11] = base_blocks!();

fn blocks_with_sram() -> [MemoryBlock; 12] {
    let mut blocks = [MB_VIRTUAL; 12];
    blocks[..11].copy_from_slice(&BLOCKS);
    blocks[11] = mb(
        0xE,
        "sram",
        "SRAM",
        "Static RAM (32kiB)",
        0x0E00_0000,
        0x0E00_8000,
        GBA_SIZE_SRAM,
        MemoryBlockFlags::READ,
    );
    blocks
}

fn blocks_with_sram512() -> [MemoryBlock; 12] {
    let mut blocks = blocks_with_sram();
    blocks[11].long_name = "Static RAM (64kiB)";
    blocks[11].end = 0x0E01_0000;
    blocks[11].size = GBA_SIZE_SRAM512;
    blocks
}

fn blocks_with_flash512() -> [MemoryBlock; 12] {
    let mut blocks = blocks_with_sram512();
    blocks[11].short_name = "Flash";
    blocks[11].long_name = "Flash Memory (64kiB)";
    blocks[11].size = GBA_SIZE_FLASH512;
    blocks[11].flags = MemoryBlockFlags::MAPPED.union(MemoryBlockFlags::RW);
    blocks
}

fn blocks_with_flash1m() -> [MemoryBlock; 12] {
    let mut blocks = blocks_with_flash512();
    blocks[11].long_name = "Flash Memory (128kiB)";
    blocks[11].end = 0x0E01_0000;
    blocks[11].size = GBA_SIZE_FLASH1M;
    blocks[11].max_segment = 1;
    blocks[11].segment_start = 0x0E00_0000;
    blocks
}

fn blocks_with_eeprom(eeprom_size: u32, short: &'static str) -> [MemoryBlock; 12] {
    let mut blocks = [MB_VIRTUAL; 12];
    blocks[..11].copy_from_slice(&BLOCKS);
    blocks[11] = mb(
        0xF,
        "eeprom",
        short,
        if eeprom_size == 0x200 {
            "EEPROM (512B)"
        } else {
            "EEPROM (8kiB)"
        },
        0,
        GBA_SIZE_EEPROM as u32,
        eeprom_size as usize,
        MemoryBlockFlags::RW,
    );
    blocks
}

/// `struct mCoreScreenRegion`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenRegion {
    /// `id`.
    pub id: usize,
    /// `description`.
    pub description: &'static str,
    /// `x`.
    pub x: i16,
    /// `y`.
    pub y: i16,
    /// `width`.
    pub width: i16,
    /// `height`.
    pub height: i16,
}

static SCREEN_REGIONS: [ScreenRegion; 1] = [ScreenRegion {
    id: 0,
    description: "Screen",
    x: 0,
    y: 0,
    width: 240,
    height: 160,
}];

/// `enum mCoreRegisterKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterKind {
    /// `mCORE_REGISTER_GPR`.
    Gpr,
    /// `mCORE_REGISTER_FLAGS`.
    Flags,
}

/// `struct mCoreRegisterInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegisterInfo {
    /// `name`.
    pub name: &'static str,
    /// `aliases`.
    pub aliases: &'static [&'static str],
    /// `width`.
    pub width: u8,
    /// `mask`.
    pub mask: u32,
    /// `type`.
    pub kind: RegisterKind,
}

static REGISTERS: [RegisterInfo; 23] = [
    reg("r0", &[], RegisterKind::Gpr),
    reg("r1", &[], RegisterKind::Gpr),
    reg("r2", &[], RegisterKind::Gpr),
    reg("r3", &[], RegisterKind::Gpr),
    reg("r4", &[], RegisterKind::Gpr),
    reg("r5", &[], RegisterKind::Gpr),
    reg("r6", &[], RegisterKind::Gpr),
    reg("r7", &[], RegisterKind::Gpr),
    reg("r8", &[], RegisterKind::Gpr),
    reg("r9", &[], RegisterKind::Gpr),
    reg("r10", &[], RegisterKind::Gpr),
    reg("r11", &[], RegisterKind::Gpr),
    reg("r12", &["ip"], RegisterKind::Gpr),
    reg("sp", &["r13"], RegisterKind::Gpr),
    reg("lr", &["r14"], RegisterKind::Gpr),
    reg("pc", &["r15"], RegisterKind::Gpr),
    flags("cpsr"),
    flags("spsr"),
    flags("spsr_irq"),
    flags("spsr_fiq"),
    flags("spsr_svc"),
    flags("spsr_abt"),
    flags("spsr_und"),
];

const fn reg(
    name: &'static str,
    aliases: &'static [&'static str],
    kind: RegisterKind,
) -> RegisterInfo {
    RegisterInfo {
        name,
        aliases,
        width: 4,
        mask: 0xFFFF_FFFF,
        kind,
    }
}

const fn flags(name: &'static str) -> RegisterInfo {
    RegisterInfo {
        name,
        aliases: &[],
        width: 4,
        mask: 0xF000_00FF,
        kind: RegisterKind::Flags,
    }
}

/// `struct mCoreChannelInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelInfo {
    /// `id`.
    pub id: usize,
    /// `internalName`.
    pub internal_name: &'static str,
    /// `visibleName`.
    pub visible_name: &'static str,
    /// `visibleType`.
    pub visible_type: Option<&'static str>,
}

static VIDEO_LAYERS: [ChannelInfo; 8] = [
    channel(0, "bg0", "Background 0", None),
    channel(1, "bg1", "Background 1", None),
    channel(2, "bg2", "Background 2", None),
    channel(3, "bg3", "Background 3", None),
    channel(4, "obj", "Objects", None),
    channel(5, "win0", "Window 0", None),
    channel(6, "win1", "Window 1", None),
    channel(7, "objwin", "Object Window", None),
];

static AUDIO_CHANNELS: [ChannelInfo; 6] = [
    channel(0, "ch1", "PSG Channel 1", Some("Square/Sweep")),
    channel(1, "ch2", "PSG Channel 2", Some("Square")),
    channel(2, "ch3", "PSG Channel 3", Some("PCM")),
    channel(3, "ch4", "PSG Channel 4", Some("Noise")),
    channel(4, "chA", "FIFO Channel A", None),
    channel(5, "chB", "FIFO Channel B", None),
];

const fn channel(
    id: usize,
    internal: &'static str,
    visible: &'static str,
    kind: Option<&'static str>,
) -> ChannelInfo {
    ChannelInfo {
        id,
        internal_name: internal,
        visible_name: visible,
        visible_type: kind,
    }
}

/// `struct mCoreCallbacks`.
///
/// The C structure stores function pointers; function pointers compare by address, which is what
/// `_GBACoreRemoveCoreCallbacks`'s `memcmp` does. The Rust struct keeps the same representation.
#[derive(Clone, Copy, Debug, Default)]
pub struct CoreCallbacks {
    /// `context`.
    pub context: usize,
    /// `videoFrameStarted`.
    pub video_frame_started: Option<fn(usize)>,
    /// `videoFrameEnded`.
    pub video_frame_ended: Option<fn(usize)>,
    /// `coreCrashed`.
    pub core_crashed: Option<fn(usize)>,
    /// `sleep`.
    pub sleep: Option<fn(usize)>,
    /// `shutdown`.
    pub shutdown: Option<fn(usize)>,
    /// `keysRead`.
    pub keys_read: Option<fn(usize)>,
    /// `savedataUpdated`.
    pub savedata_updated: Option<fn(usize)>,
    /// `alarm`.
    pub alarm: Option<fn(usize)>,
    /// `memoryBlocksChanged`.
    pub memory_blocks_changed: Option<fn(usize)>,
}

impl PartialEq for CoreCallbacks {
    fn eq(&self, other: &Self) -> bool {
        self.context == other.context
            && fn_addr(self.video_frame_started) == fn_addr(other.video_frame_started)
            && fn_addr(self.video_frame_ended) == fn_addr(other.video_frame_ended)
            && fn_addr(self.core_crashed) == fn_addr(other.core_crashed)
            && fn_addr(self.sleep) == fn_addr(other.sleep)
            && fn_addr(self.shutdown) == fn_addr(other.shutdown)
            && fn_addr(self.keys_read) == fn_addr(other.keys_read)
            && fn_addr(self.savedata_updated) == fn_addr(other.savedata_updated)
            && fn_addr(self.alarm) == fn_addr(other.alarm)
            && fn_addr(self.memory_blocks_changed) == fn_addr(other.memory_blocks_changed)
    }
}

impl Eq for CoreCallbacks {}

fn fn_addr(callback: Option<fn(usize)>) -> usize {
    callback.map_or(0, |callback| callback as usize)
}

/// `struct mAVStream`.
pub trait AvStream {
    /// `videoDimensionsChanged`.
    fn video_dimensions_changed(&mut self, _width: u32, _height: u32) {}
    /// `audioRateChanged`.
    fn audio_rate_changed(&mut self, _rate: u32) {}
    /// `postVideoFrame`.
    fn post_video_frame(&mut self, _buffer: &[Color], _stride: usize) {}
    /// `postAudioFrame`.
    fn post_audio_frame(&mut self, _left: i16, _right: i16) {}
    /// `postAudioBuffer`.
    fn post_audio_buffer(&mut self, _available: usize) {}
}

/// `struct mCoreSync`, the frontend's frame/audio hand-off.
pub trait Sync {
    /// `mCoreSyncPostFrame`.
    fn post_frame(&mut self) {}
    /// `mCoreSyncProduceAudio`.
    fn produce_audio(&mut self) -> bool {
        true
    }
}

/// `struct mKeyCallback`.
pub trait KeyCallback {
    /// `readKeys`.
    fn read_keys(&mut self) -> u16;
    /// `requireOpposingDirections`.
    fn require_opposing_directions(&self) -> bool {
        false
    }
}

/// The renderer's optional savestate (`rendererId`/`saveState`/`loadState`).
pub trait ExtraState {
    /// `rendererId` / `driverId`.
    fn id(&self) -> u32;
    /// `saveState`.
    fn save_state(&self) -> Vec<u8> {
        Vec::new()
    }
    /// `loadState`.
    fn load_state(&mut self, _state: &[u8]) -> bool {
        false
    }
}

/// `struct mStateExtdata`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateExtdata {
    items: BTreeMap<u32, Vec<u8>>,
}

impl StateExtdata {
    /// `mStateExtdataGet`.
    #[must_use]
    pub fn get(&self, key: u32) -> Option<&[u8]> {
        self.items.get(&key).map(Vec::as_slice)
    }

    /// `mStateExtdataPut`.
    pub fn put(&mut self, key: u32, data: Vec<u8>) {
        self.items.insert(key, data);
    }

    /// Whether the item exists.
    #[must_use]
    pub fn contains(&self, key: u32) -> bool {
        self.items.contains_key(&key)
    }
}

/// `EXTDATA_SUBSYSTEM_START`.
pub const EXTDATA_SUBSYSTEM_START: u32 = 0x40;
/// `GBA_SUBSYSTEM_VIDEO_RENDERER`.
pub const GBA_SUBSYSTEM_VIDEO_RENDERER: u32 = 0;
/// `GBA_SUBSYSTEM_SIO_DRIVER`.
pub const GBA_SUBSYSTEM_SIO_DRIVER: u32 = 1;

/// The `SOFTWARE_MAGIC` renderer id.
pub const SOFTWARE_RENDERER_ID: u32 = 0x6E72_7773;

/// The file-system/platform seam.
pub trait Platform {
    /// `VFileOpen` for the automatic BIOS lookup.
    fn open_file(&self, path: &str) -> Option<Box<dyn File>>;
    /// `mCoreConfigDirectory`.
    fn config_directory(&self) -> Option<String> {
        None
    }
}

/// The platform implementation backed by the host file system.
#[derive(Clone, Copy, Debug, Default)]
pub struct FsPlatform;

impl Platform for FsPlatform {
    fn open_file(&self, path: &str) -> Option<Box<dyn File>> {
        let data = std::fs::read(path).ok()?;
        Some(Box::new(crate::vfs::MemoryFile::new(data)))
    }
}

/// `mPERIPH_ROTATION`.
pub const PERIPH_ROTATION: i32 = 1;
/// `mPERIPH_RUMBLE`.
pub const PERIPH_RUMBLE: i32 = 2;
/// `mPERIPH_GBA_LUMINANCE` (the C header gives `mPERIPH_IMAGE_SOURCE` a distinct value).
pub const PERIPH_GBA_LUMINANCE: i32 = 4;
/// `mPERIPH_GBA_LINK_PORT`.
pub const PERIPH_GBA_LINK_PORT: i32 = 5;

/// The debugger seam: `core.c` forwards attach/detach and breakpoint requests.
pub trait Debugger {
    /// `mDebuggerEnter`.
    fn enter(&mut self, reason: i32, address: u32);
    /// `mDebuggerShim`/detach.
    fn detach(&mut self) {}
}

/// `struct mDebuggerPlatform`.
pub trait DebuggerPlatform {
    /// The platform name.
    fn name(&self) -> &'static str {
        "ARM"
    }
}

/// The cheat host seam (`core.c` only creates and destroys the device).
pub trait CheatHost {}

/// The `override.*` sections of the configuration, copied because `core.c` keeps a borrowed
/// pointer to the config's override table.
#[derive(Clone, Debug, Default)]
struct OverrideConfig {
    sections: Vec<(String, String, String)>,
}

impl OverrideConfig {
    fn from_config(config: &CoreConfig) -> Self {
        let table = config.overrides_table();
        let mut sections = Vec::new();
        for section in table.enumerate_sections() {
            for (key, value) in table.enumerate(Some(section)) {
                sections.push((section.to_owned(), key.to_owned(), value.to_owned()));
            }
        }
        Self { sections }
    }
}

impl gba_overrides::Config for OverrideConfig {
    fn get(&self, section: &[u8], key: &str) -> Option<&str> {
        let section = std::str::from_utf8(section).ok()?;
        self.sections
            .iter()
            .find(|(entry_section, entry_key, _)| entry_section == section && entry_key == key)
            .map(|(_, _, value)| value.as_str())
    }

    fn set(&mut self, section: &[u8], key: &str, value: Option<&str>) {
        let Ok(section) = std::str::from_utf8(section) else {
            return;
        };
        let section = section.to_owned();
        let key = key.to_owned();
        self.sections
            .retain(|(entry_section, entry_key, _)| entry_section != &section || entry_key != &key);
        if let Some(value) = value {
            self.sections.push((section, key, value.to_owned()));
        }
    }
}

/// The `struct GBACore` equivalent.
pub struct GbaCore {
    opts: CoreOptions,
    config: CoreConfig,
    platform: Box<dyn Platform>,
    system: Option<GbaSystem>,
    renderer: RendererState,
    software_renderer: SoftwareRenderer,
    video_logger: Option<Box<dyn ExtraState>>,
    sio_driver_state: Option<Box<dyn ExtraState>>,
    av_stream: Option<Box<dyn AvStream>>,
    sync: Option<Box<dyn Sync>>,
    key_callback: Option<Box<dyn KeyCallback>>,
    callbacks: Vec<CoreCallbacks>,
    override_: Override,
    overrides: Option<OverrideConfig>,
    has_override: bool,
    memory_blocks: Vec<MemoryBlock>,
    memory_block_type: i32,
    memory_blocks_changed: bool,
    cheat_device: Option<GbaCheatDevice>,
    debugger: Option<Box<dyn Debugger>>,
    debugger_platform: Option<Box<dyn DebuggerPlatform>>,
    video_buffer: Vec<Color>,
    video_stride: usize,
    audio_buffer_size: usize,
    pub video_log_events: Vec<FrameEvent>,
    pub last_savedata_restore: Option<bool>,
}

impl GbaCore {
    /// `GBACoreCreate`: allocates the core and installs the operation table. The machine itself
    /// is built by [`Self::init`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_platform(Box::new(FsPlatform))
    }

    /// `GBACoreCreate` with a caller-supplied platform/VFS.
    #[must_use]
    pub fn with_platform(platform: Box<dyn Platform>) -> Self {
        Self {
            opts: CoreOptions::default(),
            config: CoreConfig::new(Some("gba")),
            platform,
            system: None,
            renderer: RendererState::new(),
            software_renderer: SoftwareRenderer::default(),
            video_logger: None,
            sio_driver_state: None,
            av_stream: None,
            sync: None,
            key_callback: None,
            callbacks: Vec::new(),
            override_: Override::new([0; 4]),
            overrides: None,
            has_override: false,
            memory_blocks: Vec::new(),
            memory_block_type: -2,
            memory_blocks_changed: false,
            cheat_device: None,
            debugger: None,
            debugger_platform: None,
            video_buffer: Vec::new(),
            video_stride: 0,
            audio_buffer_size: gba_audio::GBA_AUDIO_SAMPLES,
            video_log_events: Vec::new(),
            last_savedata_restore: None,
        }
    }

    /// `GBACoreCreate` for a video-log player is not supported without a ported video log
    /// reader; constructing the core still yields the normal GBA machine.
    #[must_use]
    pub fn video_log_player() -> Self {
        Self::new()
    }

    /// `_GBACoreInit`.
    pub fn init(&mut self) -> bool {
        let system = GbaSystem::new();
        self.renderer = RendererState::new();
        self.renderer.kind = RendererKind::Software;
        self.software_renderer = SoftwareRenderer::default();
        self.system = Some(system);
        self.memory_block_type = -2;
        self.memory_blocks.clear();
        // `mDirectorySetInit` and `mRTCGenericSourceInit` are platform services; the GBA board
        // owns its own clock and has no directory set until the frontend provides one.
        true
    }

    /// `_GBACoreDeinit`.
    pub fn deinit(&mut self) {
        if let Some(system) = self.system.as_mut() {
            system.unload_rom();
        }
        self.system = None;
        self.memory_blocks.clear();
        self.memory_block_type = -2;
        self.cheat_device = None;
        self.debugger = None;
        self.callbacks.clear();
    }

    /// The initialized machine.
    #[must_use]
    pub fn system(&self) -> Option<&GbaSystem> {
        self.system.as_ref()
    }

    /// The initialized machine, mutably.
    pub fn system_mut(&mut self) -> Option<&mut GbaSystem> {
        self.system.as_mut()
    }

    fn board(&self) -> &GbaSystem {
        self.system
            .as_ref()
            .expect("GbaCore::init must be called before using the core")
    }

    fn board_mut(&mut self) -> &mut GbaSystem {
        self.system
            .as_mut()
            .expect("GbaCore::init must be called before using the core")
    }

    /// The current options.
    #[must_use]
    pub const fn options(&self) -> &CoreOptions {
        &self.opts
    }

    /// Replaces the options (`struct mCoreOptions`).
    pub fn set_options(&mut self, opts: CoreOptions) {
        self.opts = opts;
        self.apply_options();
    }

    /// The configuration copy (`core->config`).
    #[must_use]
    pub const fn config(&self) -> &CoreConfig {
        &self.config
    }

    /// The configuration copy, mutably.
    pub fn config_mut(&mut self) -> &mut CoreConfig {
        &mut self.config
    }

    fn apply_options(&mut self) {
        let volume = self.opts.master_volume();
        let frameskip = self.opts.frameskip;
        if let Some(system) = self.system.as_mut() {
            system.host_mut().set_master_volume(volume);
            system.host_mut().set_frameskip(frameskip);
        }
    }

    /// `_GBACorePlatform`.
    #[must_use]
    pub const fn platform(&self) -> PlatformKind {
        PlatformKind::Gba
    }

    /// `_GBACoreSupportsFeature`.
    #[must_use]
    pub fn supports_feature(&self, feature: i32) -> bool {
        // `mCORE_FEATURE_OPENGL` is only available in the GLES3 build.
        let _ = feature;
        false
    }

    /// `_GBACoreSetSync`.
    pub fn set_sync(&mut self, sync: Option<Box<dyn Sync>>) {
        self.sync = sync;
    }

    /// The attached sync object.
    #[must_use]
    pub fn sync_mut(&mut self) -> Option<&mut (dyn Sync + 'static)> {
        match &mut self.sync {
            Some(sync) => Some(&mut **sync),
            None => None,
        }
    }

    /// `_GBACoreLoadConfig`.
    pub fn load_config(&mut self, config: &CoreConfig) {
        let volume = self.opts.master_volume();
        if let Some(system) = self.system.as_mut() {
            system.host_mut().set_master_volume(volume);
            system.host_mut().set_frameskip(self.opts.frameskip);
        }

        self.overrides = Some(OverrideConfig::from_config(config));

        if let Some(value) = config.get_value("idleOptimization") {
            let idle_loop = self.board().host().idle_loop;
            let host = self.board_mut().host_mut();
            if value.eq_ignore_ascii_case("ignore") {
                host.idle_optimization = gba_overrides::IDLE_LOOP_IGNORE;
            } else if value.eq_ignore_ascii_case("remove") {
                host.idle_optimization = gba_overrides::IDLE_LOOP_REMOVE;
            } else if value.eq_ignore_ascii_case("detect") {
                host.idle_optimization = if idle_loop == 0xFFFF_FFFF {
                    gba_overrides::IDLE_LOOP_DETECT
                } else {
                    gba_overrides::IDLE_LOOP_REMOVE
                };
            }
        }

        if let Some(value) = config.get_bool_value("allowOpposingDirections") {
            self.board_mut().host_mut().allow_opposing_directions = value;
        }

        self.config.copy_value(config, "allowOpposingDirections");
        self.config.copy_value(config, "gba.bios");
        self.config.copy_value(config, "gba.forceGbp");
        self.config.copy_value(config, "vbaBugCompat");
        self.config.copy_value(config, "threadedVideo");
        self.config.copy_value(config, "hwaccelVideo");
        self.config.copy_value(config, "videoScale");
    }

    /// `_GBACoreReloadConfigOption`.
    pub fn reload_config_option(&mut self, option: Option<&str>, config: Option<&CoreConfig>) {
        let config = config.unwrap_or(&self.config);
        let Some(option) = option else {
            self.apply_options();
            return;
        };

        match option {
            "mute" => {
                if let Some(value) = config.get_bool_value("mute") {
                    self.opts.mute = value;
                    if let Some(system) = self.system.as_mut() {
                        system
                            .host_mut()
                            .set_master_volume(self.opts.master_volume());
                    }
                }
            }
            "volume" => {
                if let Some(value) = config.get_int_value("volume") {
                    self.opts.volume = value;
                    if !self.opts.mute
                        && let Some(system) = self.system.as_mut()
                    {
                        system.host_mut().set_master_volume(value);
                    }
                }
            }
            "frameskip" => {
                if let Some(value) = config.get_int_value("frameskip") {
                    self.opts.frameskip = value;
                    if let Some(system) = self.system.as_mut() {
                        system.host_mut().set_frameskip(value);
                    }
                }
            }
            "allowOpposingDirections" => {
                if let Some(value) = config.get_bool_value("allowOpposingDirections") {
                    self.board_mut().host_mut().allow_opposing_directions = value;
                }
            }
            "hwaccelVideo" => {
                self.renderer.kind = RendererKind::Software;
                self.software_renderer.state = self.renderer.clone();
            }
            "threadedVideo.flushScanline" => {
                let _ = config.get_int_value("threadedVideo.flushScanline");
            }
            "videoScale" => {
                let _ = config.get_int_value("videoScale");
            }
            _ => {}
        }
    }

    /// `_GBACoreSetOverride`.
    pub fn set_override(&mut self, override_: Override) {
        self.override_ = override_;
        self.has_override = true;
    }

    /// Clears the explicit override (`hasOverride = false`).
    pub fn clear_override(&mut self) {
        self.has_override = false;
    }

    /// `_GBACoreBaseVideoSize`.
    #[must_use]
    pub const fn base_video_size(&self) -> (u32, u32) {
        (
            crate::GBA_VIDEO_HORIZONTAL_PIXELS,
            crate::GBA_VIDEO_VERTICAL_PIXELS,
        )
    }

    /// `_GBACoreCurrentVideoSize`.
    #[must_use]
    pub fn current_video_size(&self) -> (u32, u32) {
        (
            crate::GBA_VIDEO_HORIZONTAL_PIXELS,
            crate::GBA_VIDEO_VERTICAL_PIXELS,
        )
    }

    /// `_GBACoreVideoScale`.
    #[must_use]
    pub const fn video_scale(&self) -> u32 {
        1
    }

    /// `_GBACoreScreenRegions`.
    #[must_use]
    pub fn screen_regions(&self) -> &'static [ScreenRegion] {
        &SCREEN_REGIONS
    }

    /// `_GBACoreSetVideoBuffer`.
    pub fn set_video_buffer(&mut self, buffer: Vec<Color>, stride: usize) {
        self.video_buffer = buffer;
        self.video_stride = stride;
        self.renderer.set_video_buffer(stride);
        self.software_renderer.state = self.renderer.clone();
        self.software_renderer.state.has_output_buffer = true;
    }

    /// `_GBACoreSetVideoGLTex`; unsupported without the GLES3 build.
    pub fn set_video_gl_tex(&mut self, _texid: u32) {}

    /// `_GBACoreGetPixels`.
    #[must_use]
    pub fn get_pixels(&self) -> (&[Color], usize) {
        (&self.video_buffer, self.video_stride)
    }

    /// `_GBACorePutPixels`.
    pub fn put_pixels(&mut self, buffer: &[Color], stride: usize) {
        let count = buffer.len().min(self.video_buffer.len());
        self.video_buffer[..count].copy_from_slice(&buffer[..count]);
        self.video_stride = stride;
    }

    /// `_GBACoreAudioSampleRate`: `GBA_ARM7TDMI_FREQUENCY / audio.sampleInterval`.
    #[must_use]
    pub fn audio_sample_rate(&self) -> u32 {
        let interval = self.board().host().audio_sample_interval().max(1);
        (GBA_ARM7TDMI_FREQUENCY / interval) as u32
    }

    /// `_GBACoreGetAudioBuffer`.
    #[must_use]
    pub fn audio_buffer(&self) -> &[StereoSample] {
        &self.board().host().audio_buffer
    }

    /// `_GBACoreSetAudioBufferSize`.
    pub fn set_audio_buffer_size(&mut self, samples: usize) {
        self.audio_buffer_size = samples;
        let buffer = &mut self.board_mut().host_mut().audio_buffer;
        buffer.resize(samples, StereoSample::new(0, 0));
    }

    /// `_GBACoreGetAudioBufferSize`.
    #[must_use]
    pub const fn audio_buffer_size(&self) -> usize {
        self.audio_buffer_size
    }

    /// `_GBACoreAddCoreCallbacks`.
    pub fn add_core_callbacks(&mut self, callbacks: CoreCallbacks) {
        self.callbacks.push(callbacks);
    }

    /// `_GBACoreRemoveCoreCallbacks`.
    pub fn remove_core_callbacks(&mut self, callbacks: &CoreCallbacks) {
        if let Some(index) = self.callbacks.iter().position(|entry| entry == callbacks) {
            self.callbacks.remove(index);
        }
    }

    /// `_GBACoreClearCoreCallbacks`.
    pub fn clear_core_callbacks(&mut self) {
        self.callbacks.clear();
    }

    /// The installed callbacks.
    #[must_use]
    pub fn core_callbacks(&self) -> &[CoreCallbacks] {
        &self.callbacks
    }

    /// `_GBACoreSetAVStream`.
    pub fn set_av_stream(&mut self, stream: Option<Box<dyn AvStream>>) {
        self.av_stream = stream;
        let (width, height) = self.current_video_size();
        let rate = self.audio_sample_rate();
        if let Some(stream) = self.av_stream.as_mut() {
            stream.video_dimensions_changed(width, height);
            stream.audio_rate_changed(rate);
        }
    }

    /// `mKeyCallback` installation.
    pub fn set_key_callback(&mut self, callback: Option<Box<dyn KeyCallback>>) {
        self.key_callback = callback;
    }

    /// Reads the key callback's state (used by the keypad I/O path).
    pub fn poll_keys(&mut self) -> Option<u16> {
        let keys = self.key_callback.as_mut()?.read_keys();
        if let Some(system) = self.system.as_mut() {
            system.host_mut().keys_active = keys;
            system.host_mut().test_keypad_irq();
        }
        Some(keys)
    }

    /// `_GBACoreLoadROM`.
    pub fn load_rom(&mut self, file: &mut dyn File) -> bool {
        if crate::board::is_mb(file) {
            let loaded = self.board_mut().load_mb(file);
            if loaded {
                self.memory_block_type = -2;
            }
            return loaded;
        }
        let loaded = self.board_mut().load_rom(file);
        if loaded {
            self.memory_block_type = -2;
        }
        loaded
    }

    /// `GBAIsROM`.
    #[must_use]
    pub fn is_rom(file: &mut dyn File) -> bool {
        crate::board::is_rom(file)
    }

    /// `_GBACoreLoadBIOS`.
    pub fn load_bios(&mut self, file: &mut dyn File, _type_: i32) -> bool {
        if !crate::board::is_bios(file) {
            return false;
        }
        let loaded = self.board_mut().load_bios(file);
        if loaded {
            self.memory_block_type = -2;
        }
        loaded
    }

    /// `_GBACoreLoadSave`.
    pub fn load_save(&mut self, file: &mut dyn File) -> bool {
        file.seek(0, crate::vfs::Seek::Start);
        let mut data = vec![0u8; file.size()];
        let read = file.read(&mut data);
        data.truncate(read);
        if data.is_empty() {
            return false;
        }
        self.board_mut().mask_savedata(&data, false);
        true
    }

    /// `_GBACoreLoadTemporarySave`.
    pub fn load_temporary_save(&mut self, file: &mut dyn File) -> bool {
        file.seek(0, crate::vfs::Seek::Start);
        let mut data = vec![0u8; file.size()];
        let read = file.read(&mut data);
        data.truncate(read);
        self.board_mut().mask_savedata(&data, false);
        true
    }

    /// `_GBACoreLoadPatch`: applies an IPS/UPS patch (`util/patch`).
    pub fn load_patch(&mut self, file: &mut dyn File) -> bool {
        file.seek(0, crate::vfs::Seek::Start);
        let mut data = vec![0u8; file.size()];
        let read = file.read(&mut data);
        data.truncate(read);
        if data.len() < 5 {
            return false;
        }
        let patch = crate::patch::Patch::parse(&data);
        let Some(patch) = patch else {
            return false;
        };
        let Some(system) = self.system.as_mut() else {
            return false;
        };
        // `GBAApplyPatch` measures the patch against `pristineRomSize`; the loaded ROM buffer may
        // be padded to the full 32 MiB window, which an IPS output size (16 MiB) cannot hold.
        let input_size = system.host().pristine_size.min(system.host().rom.len());
        let patched_size = patch.output_size(input_size);
        if patched_size == 0 || patched_size > crate::board::GBA_SIZE_ROM0 {
            return false;
        }
        let rom = &system.host().rom[..input_size];
        let Some(patched) = patch.apply(rom) else {
            return false;
        };
        let size = patched.len();
        let host = system.host_mut();
        host.rom = patched;
        host.rom_size = size;
        host.rom_mask = crate::util::to_pow2(size as u32) - 1;
        host.is_pristine = false;
        host.rom_crc32 = crc32(&host.rom);
        system.sync_rom_geometry();
        self.memory_block_type = -2;
        true
    }

    /// `_GBACoreUnloadROM`.
    pub fn unload_rom(&mut self) {
        self.cheat_device = None;
        if let Some(system) = self.system.as_mut() {
            system.unload_rom();
        }
    }

    /// `_GBACoreROMSize`.
    #[must_use]
    pub fn rom_size(&self) -> usize {
        self.board().host().rom_size
    }

    /// `_GBACoreChecksum`.
    #[must_use]
    pub fn checksum(&self, type_: ChecksumType) -> Vec<u8> {
        let rom = self.board().host().rom.as_slice();
        match type_ {
            ChecksumType::Crc32 => self.board().host().rom_crc32.to_le_bytes().to_vec(),
            ChecksumType::Md5 => mgba_util::md5::digest(rom).to_vec(),
            ChecksumType::Sha1 => mgba_util::sha1::digest(rom).to_vec(),
        }
    }

    /// `_GBACoreReset`.
    pub fn reset(&mut self) {
        // Renderer selection: the software renderer is used whenever a framebuffer was handed
        // over; a video logger wraps it (`GBAVideoProxyRendererCreate`).
        if self.renderer.has_output_buffer {
            self.renderer.kind = if self.video_logger.is_some() {
                RendererKind::Proxy
            } else {
                RendererKind::Software
            };
        }
        self.software_renderer.state = self.renderer.clone();

        let force_gbp = self.config.get_bool_value("gba.forceGbp").unwrap_or(false);
        let vba_bug_compat = self.config.get_bool_value("vbaBugCompat").unwrap_or(true);

        if !force_gbp {
            let host = self.board_mut().host_mut();
            host.cart_hw.devices &= !(gba_overrides::HW_GB_PLAYER_DETECTION as u32);
        }

        if self.has_override {
            let override_ = self.override_;
            gba_overrides::apply(self.board_mut().host_mut(), &override_);
        } else {
            let overrides = self.overrides.clone();
            gba_overrides::apply_defaults(
                self.board_mut().host_mut(),
                overrides
                    .as_ref()
                    .map(|config| config as &dyn gba_overrides::Config),
            );
        }

        if force_gbp {
            let host = self.board_mut().host_mut();
            host.cart_hw.devices |= gba_overrides::HW_GB_PLAYER_DETECTION as u32;
        }
        if !vba_bug_compat {
            self.board_mut().host_mut().vba_bug_compat = false;
        }
        self.memory_block_type = -2;

        // BIOS auto-lookup.
        if !self.board().host().has_bios() && self.opts.use_bios {
            let mut candidates = Vec::new();
            if let Some(bios) = self.opts.bios.clone() {
                candidates.push(bios);
            }
            if let Some(bios) = self.config.get_value("gba.bios").map(str::to_owned) {
                candidates.push(bios);
            }
            if let Some(directory) = self.platform.config_directory() {
                let separator = if directory.ends_with(['/', '\\']) {
                    ""
                } else {
                    "/"
                };
                candidates.push(format!("{directory}{separator}gba_bios.bin"));
            }
            for candidate in candidates {
                if let Some(mut file) = self.platform.open_file(&candidate)
                    && crate::board::is_bios(&mut *file)
                {
                    self.board_mut().load_bios(&mut *file);
                    break;
                }
            }
        }

        self.board_mut().reset();

        let has_rom = !self.board().host().rom.is_empty();
        // `gba->mbVf` is represented by a ROM-less machine with a staged EWRAM image; the
        // multiboot path keeps the BIOS enabled. A skipped BIOS still needs a cartridge.
        let mut force_skip = self.opts.skip_bios && has_rom;
        if !force_skip
            && has_rom
            && self.board().host().pristine_size >= 0xA0
            && self.board().host().has_bios()
        {
            let rom = self.board().host().rom.clone();
            let crc = crc32(&rom[1..0x9D]);
            if crc != crate::board::LOGO_CRC32 {
                force_skip = true;
            }
        }

        if force_skip {
            self.board_mut().skip_bios();
        }
        self.board_mut().interrupt_timing();
        self.drain_system_events();
    }

    /// `_GBACoreRunFrame`.
    pub fn run_frame(&mut self) {
        self.board_mut().run_frame();
        self.drain_system_events();
    }

    /// `_GBACoreRunLoop`.
    pub fn run_loop(&mut self) {
        self.board_mut().run_loop();
        self.drain_system_events();
    }

    /// `_GBACoreStep`.
    pub fn step(&mut self) {
        self.board_mut().step();
        self.drain_system_events();
    }

    fn drain_system_events(&mut self) {
        let events = {
            let host = self.board_mut().host_mut();
            std::mem::take(&mut host.video_events)
        };
        for event in events {
            match event {
                FrameEvent::FrameStarted => {
                    self.invoke_callbacks(|callbacks| callbacks.video_frame_started);
                }
                FrameEvent::FrameEnded => {
                    self.invoke_callbacks(|callbacks| callbacks.video_frame_ended);
                }
                FrameEvent::PostFrame => {
                    if let Some(sync) = self.sync.as_mut() {
                        sync.post_frame();
                    }
                }
                FrameEvent::Interrupt => {}
                FrameEvent::Irq { .. } => {}
            }
            self.video_log_events.push(event);
        }
    }

    fn invoke_callbacks(&mut self, select: impl Fn(&CoreCallbacks) -> Option<fn(usize)>) {
        for callbacks in &self.callbacks {
            if let Some(callback) = select(callbacks) {
                callback(callbacks.context);
            }
        }
    }

    /// `_GBACoreStateSize`.
    #[must_use]
    pub const fn state_size(&self) -> usize {
        gba_serialize::STATE_SIZE
    }

    /// `_GBACoreLoadState`.
    pub fn load_state(&mut self, state: &[u8]) -> bool {
        let Ok(state) = Savestate::from_slice(state) else {
            return false;
        };
        let result = crate::state::deserialize_system(self.board_mut(), &state);
        self.memory_block_type = -2;
        result.is_ok()
    }

    /// `_GBACoreSaveState`.
    pub fn save_state(&mut self) -> Vec<u8> {
        let mut state = Savestate::new();
        crate::state::serialize_system(self.board(), &mut state);
        state.as_bytes().to_vec()
    }

    /// `_GBACoreLoadExtraState`.
    pub fn load_extra_state(&mut self, extdata: &StateExtdata) -> bool {
        let mut ok = true;
        let renderer_key = EXTDATA_SUBSYSTEM_START + GBA_SUBSYSTEM_VIDEO_RENDERER;
        if let Some(item) = extdata.get(renderer_key) {
            if item.len() > 4 {
                let type_ = u32::from_le_bytes(item[..4].try_into().expect("length checked"));
                if type_ == SOFTWARE_RENDERER_ID {
                    let loaded = self
                        .video_logger
                        .as_mut()
                        .is_some_and(|renderer| renderer.load_state(&item[4..]));
                    ok &= loaded;
                }
            } else if !item.is_empty() {
                ok = false;
            }
        }
        let sio_key = EXTDATA_SUBSYSTEM_START + GBA_SUBSYSTEM_SIO_DRIVER;
        if let Some(item) = extdata.get(sio_key) {
            if item.len() > 4 {
                let type_ = u32::from_le_bytes(item[..4].try_into().expect("length checked"));
                if let Some(driver) = self.sio_driver_state.as_mut()
                    && type_ == driver.id()
                {
                    ok &= driver.load_state(&item[4..]);
                }
            } else if !item.is_empty() {
                ok = false;
            }
        }
        ok
    }

    /// `_GBACoreSaveExtraState`.
    pub fn save_extra_state(&mut self, extdata: &mut StateExtdata) {
        if let Some(renderer) = self.video_logger.as_ref() {
            let state = renderer.save_state();
            if !state.is_empty() {
                let mut item = Vec::with_capacity(state.len() + 4);
                item.extend_from_slice(&renderer.id().to_le_bytes());
                item.extend_from_slice(&state);
                extdata.put(EXTDATA_SUBSYSTEM_START + GBA_SUBSYSTEM_VIDEO_RENDERER, item);
            }
        }
        if let Some(driver) = self.sio_driver_state.as_ref() {
            let state = driver.save_state();
            if !state.is_empty() {
                let mut item = Vec::with_capacity(state.len() + 4);
                item.extend_from_slice(&driver.id().to_le_bytes());
                item.extend_from_slice(&state);
                extdata.put(EXTDATA_SUBSYSTEM_START + GBA_SUBSYSTEM_SIO_DRIVER, item);
            }
        }
    }

    /// Attaches the renderer state object used by [`Self::save_extra_state`].
    pub fn set_video_logger(&mut self, logger: Option<Box<dyn ExtraState>>) {
        self.video_logger = logger;
    }

    /// Attaches the SIO driver state object used by the extra-state path.
    pub fn set_sio_driver_state(&mut self, driver: Option<Box<dyn ExtraState>>) {
        self.sio_driver_state = driver;
    }

    /// Installs a GBA lockstep peer on the machine's serial unit.
    pub fn attach_lockstep(
        &mut self,
        coordinator: &Arc<Mutex<sio_drivers::GbaLockstepCoordinator>>,
        requested_id: Option<i32>,
    ) -> bool {
        self.system
            .as_mut()
            .is_some_and(|system| system.attach_lockstep(coordinator, requested_id))
    }

    /// Removes the lockstep driver installed by [`Self::attach_lockstep`].
    pub fn detach_lockstep(&mut self) {
        if let Some(system) = self.system.as_mut() {
            system.detach_lockstep();
        }
    }

    /// Whether the lockstep coordinator is sleeping this machine.
    #[must_use]
    pub fn link_asleep(&self) -> bool {
        self.system.as_ref().is_some_and(GbaSystem::link_asleep)
    }

    /// The next serial driver event deadline.
    #[must_use]
    pub fn link_next_event(&self) -> Option<i32> {
        self.system.as_ref().and_then(GbaSystem::link_next_event)
    }

    /// Runs the serial driver's timing event.
    pub fn run_link_event(&mut self, cycles_late: u32) {
        if let Some(system) = self.system.as_mut() {
            system.run_link_event(cycles_late);
        }
    }

    /// `GBACartEReaderQueueCard`: hand a raw e-Reader card image to the next scan.
    pub fn queue_ereader_card(&mut self, data: &[u8]) -> bool {
        self.board_mut().queue_ereader_card(data)
    }

    /// Snapshots the e-Reader device; the C savestate does not include it.
    pub fn save_ereader_state(&self, out: &mut [u8]) -> bool {
        self.board().save_ereader_state(out)
    }

    /// Restores an e-Reader snapshot; the C savestate does not include it.
    pub fn load_ereader_state(&mut self, data: &[u8]) -> bool {
        self.board_mut().load_ereader_state(data)
    }

    /// `_GBACoreSetKeys`.
    pub fn set_keys(&mut self, keys: u32) {
        let host = self.board_mut().host_mut();
        host.keys_active = keys as u16;
        host.test_keypad_irq();
    }

    /// `_GBACoreAddKeys`.
    pub fn add_keys(&mut self, keys: u32) {
        let host = self.board_mut().host_mut();
        host.keys_active |= keys as u16;
        host.test_keypad_irq();
    }

    /// `_GBACoreClearKeys`.
    pub fn clear_keys(&mut self, keys: u32) {
        let host = self.board_mut().host_mut();
        host.keys_active &= !(keys as u16);
        host.test_keypad_irq();
    }

    /// `_GBACoreGetKeys`.
    #[must_use]
    pub fn keys(&self) -> u32 {
        u32::from(self.board().host().keys_active)
    }

    /// `_GBACoreFrameCounter`.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.board().frame_counter()
    }

    /// `_GBACoreFrameCycles`.
    #[must_use]
    pub const fn frame_cycles(&self) -> i32 {
        crate::VIDEO_TOTAL_LENGTH
    }

    /// `_GBACoreFrequency`.
    #[must_use]
    pub const fn frequency(&self) -> i32 {
        GBA_ARM7TDMI_FREQUENCY
    }

    /// `_GBACoreGetGameInfo`.
    #[must_use]
    pub fn game_info(&self) -> GameInfo {
        self.board().game_info()
    }

    /// `_GBACoreSetPeripheral`.
    pub fn set_peripheral(&mut self, type_: i32, peripheral: Option<PeripheralHandle>) {
        let host = self.board_mut().host_mut();
        match type_ {
            PERIPH_ROTATION => host.rotation_source = peripheral,
            PERIPH_RUMBLE => host.rumble = peripheral,
            PERIPH_GBA_LUMINANCE => host.luminance_source = peripheral,
            PERIPH_GBA_LINK_PORT => {
                // The link-port driver is owned by `sio.driver`; replacing it is the frontend's
                // `GBASIOSetDriver` call. The unit's driver API takes ownership of a driver
                // object, which is outside this handle type.
                let _ = peripheral;
            }
            _ => {}
        }
    }

    /// `_GBACoreGetPeripheral`.
    #[must_use]
    pub fn get_peripheral(&self, type_: i32) -> Option<&PeripheralHandle> {
        let host = self.board().host();
        match type_ {
            PERIPH_ROTATION => host.rotation_source.as_ref(),
            PERIPH_RUMBLE => host.rumble.as_ref(),
            PERIPH_GBA_LUMINANCE => host.luminance_source.as_ref(),
            _ => None,
        }
    }

    /// `_GBACoreBusRead8`.
    pub fn bus_read8(&mut self, address: u32) -> u32 {
        self.board_mut().bus_read8(address)
    }

    /// `_GBACoreBusRead16`.
    pub fn bus_read16(&mut self, address: u32) -> u32 {
        self.board_mut().bus_read16(address)
    }

    /// `_GBACoreBusRead32`.
    pub fn bus_read32(&mut self, address: u32) -> u32 {
        self.board_mut().bus_read32(address)
    }

    /// `_GBACoreBusWrite8`.
    pub fn bus_write8(&mut self, address: u32, value: u8) {
        self.board_mut().bus_write8(address, value);
    }

    /// `_GBACoreBusWrite16`.
    pub fn bus_write16(&mut self, address: u32, value: u16) {
        self.board_mut().bus_write16(address, value);
    }

    /// `_GBACoreBusWrite32`.
    pub fn bus_write32(&mut self, address: u32, value: u32) {
        self.board_mut().bus_write32(address, value);
    }

    /// `_GBACoreRawRead8`.
    pub fn raw_read8(&mut self, address: u32, _segment: i32) -> u8 {
        self.board_mut().view8(address)
    }

    /// `_GBACoreRawRead16`.
    pub fn raw_read16(&mut self, address: u32, _segment: i32) -> u16 {
        self.board_mut().view16(address)
    }

    /// `_GBACoreRawRead32`.
    pub fn raw_read32(&mut self, address: u32, _segment: i32) -> u32 {
        self.board_mut().view32(address)
    }

    /// `_GBACoreRawWrite8`.
    pub fn raw_write8(&mut self, address: u32, _segment: i32, value: u8) {
        self.board_mut().patch8(address, value);
    }

    /// `_GBACoreRawWrite16`.
    pub fn raw_write16(&mut self, address: u32, _segment: i32, value: u16) {
        self.board_mut().patch16(address, value);
    }

    /// `_GBACoreRawWrite32`.
    pub fn raw_write32(&mut self, address: u32, _segment: i32, value: u32) {
        self.board_mut().patch32(address, value);
    }

    /// `_GBACoreListMemoryBlocks`.
    pub fn list_memory_blocks(&mut self) -> &[MemoryBlock] {
        let savedata_type = self.board().host().savedata_type();
        if self.memory_block_type != savedata_type.raw() {
            self.memory_blocks.clear();
            match savedata_type {
                SavedataType::Sram => self.memory_blocks.extend_from_slice(&blocks_with_sram()),
                SavedataType::Sram512 => {
                    self.memory_blocks.extend_from_slice(&blocks_with_sram512());
                }
                SavedataType::Flash512 => {
                    self.memory_blocks
                        .extend_from_slice(&blocks_with_flash512());
                }
                SavedataType::Flash1m => {
                    self.memory_blocks.extend_from_slice(&blocks_with_flash1m());
                }
                SavedataType::Eeprom => {
                    self.memory_blocks
                        .extend_from_slice(&blocks_with_eeprom(GBA_SIZE_EEPROM as u32, "EEPROM"));
                }
                SavedataType::Eeprom512 => {
                    self.memory_blocks.extend_from_slice(&blocks_with_eeprom(
                        GBA_SIZE_EEPROM512 as u32,
                        "EEPROM",
                    ));
                }
                _ => self.memory_blocks.extend_from_slice(&BLOCKS),
            }
            let rom_size = self.board().host().rom_size;
            for block in &mut self.memory_blocks {
                if matches!(block.id, 0x8 | 0xA | 0xC) {
                    block.size = rom_size;
                }
            }
            self.memory_block_type = savedata_type.raw();
            self.memory_blocks_changed = true;
        }
        if self.memory_blocks_changed {
            self.memory_blocks_changed = false;
            self.invoke_callbacks(|callbacks| callbacks.memory_blocks_changed);
        }
        &self.memory_blocks
    }

    /// `_GBACoreGetMemoryBlock`.
    #[must_use]
    pub fn get_memory_block(&self, id: usize) -> Option<(&[u8], usize)> {
        let host = self.board().host();
        Some(match id {
            0x0 => (&host.bios, GBA_SIZE_BIOS),
            0x2 => (&host.wram, GBA_SIZE_EWRAM),
            0x3 => (&host.iwram, GBA_SIZE_IWRAM),
            0x5 => (&host.pram, GBA_SIZE_PALETTE_RAM),
            0x6 => (&host.vram, GBA_SIZE_VRAM),
            0x7 => (&host.oam, GBA_SIZE_OAM),
            0x8 | 0xA | 0xC => (&host.rom, host.rom_size),
            0xE => {
                if host.savedata_type() == SavedataType::Flash1m {
                    let bank = host
                        .units
                        .borrow()
                        .savedata
                        .as_ref()
                        .map_or(0, gba_savedata::SaveData::bank_offset);
                    let end = (bank + GBA_SIZE_FLASH1M).min(host.save.len());
                    (&host.save[bank.min(host.save.len())..end], GBA_SIZE_FLASH1M)
                } else {
                    (&host.save, host.savedata_size())
                }
            }
            0xF => (&host.save, host.savedata_size()),
            _ => return None,
        })
    }

    /// `_GBACoreListRegisters`.
    #[must_use]
    pub fn list_registers(&self) -> &'static [RegisterInfo] {
        &REGISTERS
    }

    /// `_GBACoreReadRegister`.
    pub fn read_register(&mut self, name: &str) -> Option<i32> {
        let mut name = name;
        if name.len() > 1 && starts_with_ignore_case(name, "r") {
            name = &name[1..];
        } else if name.eq_ignore_ascii_case("cpsr") {
            let value = self.board().host().cpu.state.regs.cpsr.packed() as i32;
            self.board_mut().host_mut().cpu.read_cpsr();
            return Some(value);
        } else if name.eq_ignore_ascii_case("ip") {
            return Some(self.board().host().cpu.state.regs.gprs[12]);
        } else if name.eq_ignore_ascii_case("sp") {
            return Some(self.board().host().cpu.state.regs.gprs[13]);
        } else if name.eq_ignore_ascii_case("lr") {
            return Some(self.board().host().cpu.state.regs.gprs[14]);
        } else if name.eq_ignore_ascii_case("pc") {
            return Some(self.board().host().cpu.state.regs.gprs[15]);
        } else {
            return None;
        }
        let register = name.parse::<usize>().ok()?;
        if register > 15 {
            return None;
        }
        Some(self.board().host().cpu.state.regs.gprs[register])
    }

    /// `_GBACoreWriteRegister`.
    pub fn write_register(&mut self, name: &str, value: i32) -> bool {
        let mut name = name;
        if name.len() > 1 && starts_with_ignore_case(name, "r") {
            name = &name[1..];
        } else if name == "cpsr" {
            let (changed, pc, thumb) = {
                let host = self.board_mut().host_mut();
                let mode = host.cpu.state.execution_mode;
                let pc = (host.cpu.state.regs.gprs[15] as u32) & !1;
                host.cpu.state.regs.cpsr = arm_core::Psr::from_packed((value as u32) & 0xF000_00FF);
                host.cpu.read_cpsr();
                let thumb = host.cpu.state.execution_mode == arm_core::ExecutionMode::Thumb;
                (mode != host.cpu.state.execution_mode, pc, thumb)
            };
            if changed {
                // `_ARMReadCPSR` flips the active mask bit with the mode; the fetch is a
                // `LOAD_32`/`LOAD_16` from the CPU's active region, so it goes through the bus.
                let board = self.board_mut();
                board.set_thumb_mode(thumb);
                let (low, high) = if thumb {
                    (
                        board.fetch_active16(pc.wrapping_sub(2)),
                        board.fetch_active16(pc),
                    )
                } else {
                    (
                        board.fetch_active32(pc.wrapping_sub(4)),
                        board.fetch_active32(pc),
                    )
                };
                let host = self.board_mut().host_mut();
                if thumb {
                    host.cpu.state.prefetch = [low & 0xFFFF, high & 0xFFFF];
                } else {
                    host.cpu.state.prefetch = [low, high];
                }
            }
            return true;
        } else if name.eq_ignore_ascii_case("ip") {
            self.board_mut().host_mut().cpu.state.regs.gprs[12] = value;
            return true;
        } else if name.eq_ignore_ascii_case("sp") {
            self.board_mut().host_mut().cpu.state.regs.gprs[13] = value;
            return true;
        } else if name.eq_ignore_ascii_case("lr") {
            self.board_mut().host_mut().cpu.state.regs.gprs[14] = value;
            return true;
        } else if name.eq_ignore_ascii_case("pc") {
            name = "15";
        } else {
            return false;
        }
        let Ok(register) = name.parse::<usize>() else {
            return false;
        };
        if register > 15 {
            return false;
        }
        self.board_mut().host_mut().cpu.state.regs.gprs[register] = value;
        if register == 15 {
            // `ARMWritePC`/`ThumbWritePC`, i.e. the region selection and pipeline fill.
            self.board_mut().write_pc();
        }
        true
    }

    /// `_GBACoreCheatDevice`.
    pub fn cheat_device(&mut self) -> &mut GbaCheatDevice {
        self.cheat_device.get_or_insert_with(GbaCheatDevice::new)
    }

    /// The installed cheat device, if any.
    #[must_use]
    pub fn existing_cheat_device(&self) -> Option<&GbaCheatDevice> {
        self.cheat_device.as_ref()
    }

    /// `_GBACoreSavedataClone`.
    pub fn savedata_clone(&mut self) -> Option<Vec<u8>> {
        let size = self.board().host().savedata_size();
        if size == 0 {
            return None;
        }
        let mut out = crate::vfs::MemoryFile::empty();
        if !self.board_mut().clone_savedata(&mut out) {
            return None;
        }
        Some(out.data().to_vec())
    }

    /// `_GBACoreSavedataRestore`.
    pub fn savedata_restore(&mut self, sram: &[u8], writeback: bool) -> bool {
        if writeback {
            self.board_mut().load_savedata(sram)
        } else {
            self.board_mut().mask_savedata(sram, true);
            true
        }
    }

    /// `_GBACoreListVideoLayers`.
    #[must_use]
    pub fn list_video_layers(&self) -> &'static [ChannelInfo] {
        &VIDEO_LAYERS
    }

    /// `_GBACoreListAudioChannels`.
    #[must_use]
    pub fn list_audio_channels(&self) -> &'static [ChannelInfo] {
        &AUDIO_CHANNELS
    }

    /// `_GBACoreEnableVideoLayer`.
    pub fn enable_video_layer(&mut self, id: usize, enable: bool) {
        self.renderer.enable_layer(id, enable);
        self.software_renderer.state = self.renderer.clone();
    }

    /// The renderer-facing state (`gbacore->renderer`).
    #[must_use]
    pub const fn renderer_state(&self) -> &RendererState {
        &self.renderer
    }

    /// Whether audio channel `id` is force-disabled (`forceDisableCh*`).
    #[must_use]
    pub fn audio_channel_disabled(&self, id: usize) -> bool {
        let units = self.board().host().units.borrow();
        let Some(audio) = units.audio.as_ref() else {
            return false;
        };
        match id {
            0..=3 => audio.psg.force_disable_ch[id],
            4 => audio.force_disable_ch_a,
            5 => audio.force_disable_ch_b,
            _ => false,
        }
    }

    /// `_GBACoreEnableAudioChannel`.
    pub fn enable_audio_channel(&mut self, id: usize, enable: bool) {
        let host = self.board_mut().host_mut();
        if let Some(audio) = host.units.borrow_mut().audio.as_mut() {
            match id {
                0..=3 => audio.psg.force_disable_ch[id] = !enable,
                4 => audio.force_disable_ch_a = !enable,
                5 => audio.force_disable_ch_b = !enable,
                _ => {}
            }
        }
    }

    /// `_GBACoreAdjustVideoLayer`.
    pub fn adjust_video_layer(&mut self, id: usize, x: i32, y: i32) {
        self.renderer.adjust_layer(id, x, y);
        self.software_renderer.state = self.renderer.clone();
        if let Some(host) = self.system.as_mut()
            && let Some(video) = host.host_mut().units.borrow_mut().video.as_mut()
        {
            let renderer = video.renderer_mut();
            renderer.state = self.renderer.clone();
            renderer.set_layer_offset(id, x, y);
        }
    }

    /// `_GBACoreStartVideoLog`.
    pub fn start_video_log(&mut self) {
        self.renderer.kind = RendererKind::Proxy;
    }

    /// `_GBACoreEndVideoLog`.
    pub fn end_video_log(&mut self) {
        self.renderer.kind = RendererKind::Software;
    }

    /// The `mVideoLogger` seam for the extra-state path.
    #[must_use]
    pub fn video_logger(&self) -> Option<&dyn ExtraState> {
        self.video_logger.as_deref()
    }

    /// `_GBACoreAttachDebugger`.
    pub fn attach_debugger(&mut self, debugger: Box<dyn Debugger>) {
        if let Some(mut old) = self.debugger.take() {
            old.detach();
        }
        self.debugger = Some(debugger);
    }

    /// `_GBACoreDetachDebugger`.
    pub fn detach_debugger(&mut self) {
        if let Some(mut debugger) = self.debugger.take() {
            debugger.detach();
        }
    }

    /// `_GBACoreDebuggerPlatform`.
    pub fn debugger_platform(&mut self) -> &mut dyn DebuggerPlatform {
        if self.debugger_platform.is_none() {
            self.debugger_platform = Some(Box::new(ArmDebuggerPlatform));
        }
        self.debugger_platform.as_mut().expect("installed").as_mut()
    }

    /// `_GBACoreSupportsDebuggerType`.
    #[must_use]
    pub const fn supports_debugger_type(&self, type_: i32) -> bool {
        matches!(type_, 0..=2)
    }

    /// `_GBACoreLookupIdentifier`: GBA I/O register names.
    #[must_use]
    pub fn lookup_identifier(&self, name: &str) -> Option<(i32, i32)> {
        for (register, offset) in REGISTER_NAMES {
            if register.eq_ignore_ascii_case(name) {
                return Some((0x0400_0000 | *offset as i32, -1));
            }
        }
        None
    }
}

/// `GBAIORegisterNames`: the named I/O registers.
static REGISTER_NAMES: &[(&str, u32)] = &[
    ("DISPCNT", 0x000),
    ("DISPSTAT", 0x004),
    ("VCOUNT", 0x006),
    ("BG0CNT", 0x008),
    ("BG1CNT", 0x00A),
    ("BG2CNT", 0x00C),
    ("BG3CNT", 0x00E),
    ("BG0HOFS", 0x010),
    ("BG0VOFS", 0x012),
    ("BG1HOFS", 0x014),
    ("BG1VOFS", 0x016),
    ("BG2HOFS", 0x018),
    ("BG2VOFS", 0x01A),
    ("BG3HOFS", 0x01C),
    ("BG3VOFS", 0x01E),
    ("BG2PA", 0x020),
    ("BG2PB", 0x022),
    ("BG2PC", 0x024),
    ("BG2PD", 0x026),
    ("BG2X_LO", 0x028),
    ("BG2X_HI", 0x02A),
    ("BG2Y_LO", 0x02C),
    ("BG2Y_HI", 0x02E),
    ("BG3PA", 0x030),
    ("BG3PB", 0x032),
    ("BG3PC", 0x034),
    ("BG3PD", 0x036),
    ("BG3X_LO", 0x038),
    ("BG3X_HI", 0x03A),
    ("BG3Y_LO", 0x03C),
    ("BG3Y_HI", 0x03E),
    ("WIN0H", 0x040),
    ("WIN1H", 0x042),
    ("WIN0V", 0x044),
    ("WIN1V", 0x046),
    ("WININ", 0x048),
    ("WINOUT", 0x04A),
    ("MOSAIC", 0x04C),
    ("BLDCNT", 0x050),
    ("BLDALPHA", 0x052),
    ("BLDY", 0x054),
    ("SOUND1CNT_LO", 0x060),
    ("SOUND1CNT_HI", 0x062),
    ("SOUND1CNT_X", 0x064),
    ("SOUND2CNT_LO", 0x068),
    ("SOUND2CNT_HI", 0x06C),
    ("SOUND3CNT_LO", 0x070),
    ("SOUND3CNT_HI", 0x072),
    ("SOUND3CNT_X", 0x074),
    ("SOUND4CNT_LO", 0x078),
    ("SOUND4CNT_HI", 0x07C),
    ("SOUNDCNT_LO", 0x080),
    ("SOUNDCNT_HI", 0x082),
    ("SOUNDCNT_X", 0x084),
    ("SOUNDBIAS", 0x088),
    ("WAVE_RAM0_LO", 0x090),
    ("WAVE_RAM0_HI", 0x092),
    ("WAVE_RAM1_LO", 0x094),
    ("WAVE_RAM1_HI", 0x096),
    ("WAVE_RAM2_LO", 0x098),
    ("WAVE_RAM2_HI", 0x09A),
    ("WAVE_RAM3_LO", 0x09C),
    ("WAVE_RAM3_HI", 0x09E),
    ("FIFO_A_LO", 0x0A0),
    ("FIFO_A_HI", 0x0A2),
    ("FIFO_B_LO", 0x0A4),
    ("FIFO_B_HI", 0x0A6),
    ("DMA0SAD_LO", 0x0B0),
    ("DMA0SAD_HI", 0x0B2),
    ("DMA0DAD_LO", 0x0B4),
    ("DMA0DAD_HI", 0x0B6),
    ("DMA0CNT_LO", 0x0B8),
    ("DMA0CNT_HI", 0x0BA),
    ("DMA1SAD_LO", 0x0BC),
    ("DMA1SAD_HI", 0x0BE),
    ("DMA1DAD_LO", 0x0C0),
    ("DMA1DAD_HI", 0x0C2),
    ("DMA1CNT_LO", 0x0C4),
    ("DMA1CNT_HI", 0x0C6),
    ("DMA2SAD_LO", 0x0C8),
    ("DMA2SAD_HI", 0x0CA),
    ("DMA2DAD_LO", 0x0CC),
    ("DMA2DAD_HI", 0x0CE),
    ("DMA2CNT_LO", 0x0D0),
    ("DMA2CNT_HI", 0x0D2),
    ("DMA3SAD_LO", 0x0D4),
    ("DMA3SAD_HI", 0x0D6),
    ("DMA3DAD_LO", 0x0D8),
    ("DMA3DAD_HI", 0x0DA),
    ("DMA3CNT_LO", 0x0DC),
    ("DMA3CNT_HI", 0x0DE),
    ("TM0CNT_LO", 0x100),
    ("TM0CNT_HI", 0x102),
    ("TM1CNT_LO", 0x104),
    ("TM1CNT_HI", 0x106),
    ("TM2CNT_LO", 0x108),
    ("TM2CNT_HI", 0x10A),
    ("TM3CNT_LO", 0x10C),
    ("TM3CNT_HI", 0x10E),
    ("KEYINPUT", 0x130),
    ("KEYCNT", 0x132),
    ("RCNT", 0x134),
    ("SIOMULTI0", 0x120),
    ("SIOMULTI1", 0x122),
    ("SIOMULTI2", 0x124),
    ("SIOMULTI3", 0x126),
    ("SIOCNT", 0x128),
    ("SIOMLT_SEND", 0x12A),
    ("IE", 0x200),
    ("IF", 0x202),
    ("IME", 0x208),
    ("POSTFLG", 0x300),
];

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

impl Default for GbaCore {
    fn default() -> Self {
        Self::new()
    }
}

struct ArmDebuggerPlatform;
impl DebuggerPlatform for ArmDebuggerPlatform {}
