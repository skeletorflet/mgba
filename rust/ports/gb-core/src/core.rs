//! The `mCore` facade for the Game Boy: `src/gb/core.c`.
//!
//! Every public method names the C entry point it replaces. [`GbCore`] owns the machine
//! ([`gb_machine::GbMachine`]), the configuration copy, the renderer-facing state, the callback
//! list, the cached memory-block table and the override.
//!
//! The ported units are wired in, not reimplemented:
//!
//! | Machine part | Crate / type |
//! | --- | --- |
//! | machine, cart, save and frame orchestration | [`gb_machine::GbMachine`] |
//! | savestate layout constants | [`gb_serialize`] |
//! | cartridge overrides | [`gb_overrides`] |
//! | configuration | [`core_config::CoreConfig`] |
//! | checksums | [`mgba_util::md5`], [`mgba_util::sha1`], [`gb_machine::crc32`] |
//! | patch loading | [`crate::patch`] over the ported `patch` crate |
//!
//! ### Seams
//!
//! `core.c` reaches the frontend through `struct VFile`, the platform directory services, the
//! scheduler hand-off and the AV stream. Those are traits here: [`File`], [`Platform`],
//! [`Sync`] and [`AvStream`]. The renderer image formats, the SGB border flag and the layer
//! toggles are represented by [`crate::renderer`].
//!
//! ### Deliberate omissions
//!
//! - The video-log proxy renderer (`GBVideoProxyRenderer`) and `GBVideoLogPlayerCreate` are a
//!   `MINIMAL_CORE` configuration of the C frontend. [`GbCore::start_video_log`] and
//!   [`GbCore::end_video_log`] record the calls; the proxy itself is not instantiated.
//! - `ENABLE_DEBUGGERS` is out of scope; [`Debugger`] records attach/detach.
//! - `mCheatDevice` is created by [`GbCore::cheat_device`], but the SM83 hotplug component path
//!   is not modelled by the machine crate.
//! - The savestate byte layout is the machine snapshot (see [`crate::state`]); the C
//!   `GBSerializedState` layout is not produced.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use core_config::{CoreConfig, CoreOptions};
use gb_machine::vfs::MemoryFile;
use gb_machine::{
    AvStream, CoreCallbacks, File, GameInfo, GbMachine, GbModel, GbSystem, RendererProxy,
    Rumble, SeekWhence, Sync, crc32, name_to_model, valid_models,
};
use gb_overrides::Override;
use gb_video::{GB_VIDEO_TOTAL_LENGTH, Video, VideoRenderer};

use crate::config::OverrideConfig;
use crate::patch::LoadedPatch;
use crate::renderer::{
    GB_LAYER_BACKGROUND, GB_LAYER_OBJ, GB_LAYER_WINDOW, GB_VIDEO_HORIZONTAL_PIXELS,
    GB_VIDEO_VERTICAL_PIXELS, RendererControl, SoftwareRenderer,
};

/// `mColor`.
pub type Color = u32;

/// `enum mPlatform`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformKind {
    /// `mPLATFORM_GB`.
    Gb = 1,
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
    /// `id`.
    pub id: u32,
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

/// `struct mCoreChannelInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelInfo {
    /// `id`.
    pub id: u32,
    /// `internalName`.
    pub internal_name: &'static str,
    /// `visibleName`.
    pub visible_name: &'static str,
    /// `visibleType`.
    pub visible_type: &'static str,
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
    /// `w`.
    pub w: i16,
    /// `h`.
    pub h: i16,
}

/// `enum mCoreRegisterType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterKind {
    /// `mCORE_REGISTER_GPR`.
    Gpr = 0,
}

/// `struct mCoreRegisterInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegisterInfo {
    /// `name`.
    pub name: &'static str,
    /// `width`.
    pub width: u32,
    /// `mask`.
    pub mask: u32,
    /// `type`.
    pub kind: RegisterKind,
}

/// `mStateExtdataItem` collection (`struct mStateExtdata`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateExtdata {
    items: BTreeMap<u32, Vec<u8>>,
}

impl StateExtdata {
    /// A new, empty collection.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The data for `key`.
    #[must_use]
    pub fn get(&self, key: u32) -> Option<&[u8]> {
        self.items.get(&key).map(Vec::as_slice)
    }

    /// Stores `data` under `key`.
    pub fn put(&mut self, key: u32, data: Vec<u8>) {
        self.items.insert(key, data);
    }

    /// Whether `key` is present.
    #[must_use]
    pub fn contains(&self, key: u32) -> bool {
        self.items.contains_key(&key)
    }

    /// The keys in order.
    pub fn keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.items.keys().copied()
    }
}

/// A save-state subsystem payload (`struct mStateExtdataItem` writer).
pub trait ExtraState {
    /// The subsystem id.
    fn id(&self) -> u32;
    /// `saveState`.
    fn save_state(&self) -> Vec<u8>;
    /// `loadState`.
    fn load_state(&mut self, data: &[u8]) -> bool;
}

/// `EXTDATA_SUBSYSTEM_START`.
pub const EXTDATA_SUBSYSTEM_START: u32 = 0x40;

/// The `VFileOpen`/directory seam.
pub trait Platform {
    /// `VFileOpen(path, O_RDONLY)`.
    fn open_file(&self, path: &str) -> Option<Box<dyn File>>;
    /// `mCoreConfigDirectory`.
    fn config_directory(&self) -> Option<String> {
        None
    }
}

/// The host file system implementation of [`Platform`].
#[derive(Clone, Copy, Debug, Default)]
pub struct FsPlatform;

impl Platform for FsPlatform {
    fn open_file(&self, path: &str) -> Option<Box<dyn File>> {
        let data = std::fs::read(path).ok()?;
        Some(Box::new(MemoryFile::new(&data)))
    }
}

/// `mPERIPH_ROTATION`.
pub const PERIPH_ROTATION: i32 = 1;
/// `mPERIPH_RUMBLE`.
pub const PERIPH_RUMBLE: i32 = 2;
/// `mPERIPH_IMAGE_SOURCE`.
pub const PERIPH_IMAGE_SOURCE: i32 = 3;

/// A peripheral handle (`void*` in the C table).
pub trait Peripheral {}

/// The debugger seam (`struct mDebugger`).
pub trait Debugger {}

/// The debugger platform seam (`struct mDebuggerPlatform`).
pub trait DebuggerPlatform {}

/// `GB_REGION_CART_BANK0`.
pub const GB_REGION_CART_BANK0: u32 = 0x0;
/// `GB_REGION_VRAM`.
pub const GB_REGION_VRAM: u32 = 0x8;
/// `GB_REGION_EXTERNAL_RAM`.
pub const GB_REGION_EXTERNAL_RAM: u32 = 0xA;
/// `GB_REGION_WORKING_RAM_BANK0`.
pub const GB_REGION_WORKING_RAM_BANK0: u32 = 0xC;
/// `GB_BASE_OAM`.
pub const GB_BASE_OAM: u32 = 0xFE00;
/// `GB_BASE_HRAM`.
pub const GB_BASE_HRAM: u32 = 0xFF80;
/// The virtual "all" block id (`-1`).
pub const GB_MEMORY_ALL: u32 = u32::MAX;

/// `GB_SIZE_CART_BANK0`.
pub const GB_SIZE_CART_BANK0: usize = 0x4000;
/// `GB_SIZE_VRAM_BANK0`.
pub const GB_SIZE_VRAM_BANK0: usize = 0x2000;
/// `GB_SIZE_EXTERNAL_RAM`.
pub const GB_SIZE_EXTERNAL_RAM: usize = 0x2000;
/// `GB_SIZE_WORKING_RAM_BANK0`.
pub const GB_SIZE_WORKING_RAM_BANK0: usize = 0x1000;
/// `GB_SIZE_OAM`.
pub const GB_SIZE_OAM: usize = 0xA0;
/// `GB_SIZE_IO`.
pub const GB_SIZE_IO: usize = 0x80;
/// `GB_SIZE_HRAM`.
pub const GB_SIZE_HRAM: usize = 0x7F;

/// `GB_VIDEO_TOTAL_LENGTH`.
pub const GB_FRAME_CYCLES: i32 = GB_VIDEO_TOTAL_LENGTH;
/// `DMG_SM83_FREQUENCY`.
pub const DMG_SM83_FREQUENCY: i32 = 0x40_0000;
/// `CGB_SM83_FREQUENCY`.
pub const CGB_SM83_FREQUENCY: i32 = 0x80_0000;
/// `SGB_SM83_FREQUENCY`.
pub const SGB_SM83_FREQUENCY: i32 = 0x41_8B1E;
/// `_GBCoreAudioSampleRate`.
pub const GB_AUDIO_SAMPLE_RATE: u32 = 131_072;

const MB_VIRTUAL: MemoryBlock = MemoryBlock {
    id: GB_MEMORY_ALL,
    internal_name: "mem",
    short_name: "All",
    long_name: "All",
    start: 0,
    end: 0x1_0000,
    size: 0x1_0000,
    flags: MemoryBlockFlags::VIRTUAL,
    max_segment: 0,
    segment_start: 0,
};

#[allow(clippy::too_many_arguments)]
const fn mb(
    id: u32,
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

const GB_BLOCKS: [MemoryBlock; 8] = [
    MB_VIRTUAL,
    MemoryBlock {
        max_segment: 511,
        segment_start: 0x4000,
        ..mb(
            GB_REGION_CART_BANK0,
            "cart0",
            "ROM Bank",
            "Game Pak (32kiB)",
            0,
            0x8000,
            0x8000,
            MemoryBlockFlags::READ
                .union(MemoryBlockFlags::WORM)
                .union(MemoryBlockFlags::MAPPED),
        )
    },
    mb(
        GB_REGION_VRAM,
        "vram",
        "VRAM",
        "Video RAM (8kiB)",
        0x8000,
        0xC000,
        0x4000,
        MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
    ),
    MemoryBlock {
        max_segment: 3,
        ..mb(
            GB_REGION_EXTERNAL_RAM,
            "sram",
            "SRAM",
            "External RAM (8kiB)",
            0xA000,
            0xC000,
            0x8000,
            MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
        )
    },
    mb(
        GB_REGION_WORKING_RAM_BANK0,
        "wram",
        "WRAM",
        "Working RAM (8kiB)",
        0xC000,
        0xE000,
        0x2000,
        MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
    ),
    mb(
        GB_BASE_OAM,
        "oam",
        "OAM",
        "OBJ Attribute Memory",
        0xFE00,
        0xFEA0,
        0xA0,
        MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
    ),
    mb(
        0xFF00,
        "io",
        "MMIO",
        "Memory-Mapped I/O",
        0xFF00,
        0xFF80,
        0x80,
        MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
    ),
    mb(
        GB_BASE_HRAM,
        "hram",
        "HRAM",
        "High RAM",
        0xFF80,
        0xFFFF,
        0x7F,
        MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
    ),
];

const GBC_BLOCKS: [MemoryBlock; 8] = [
    MB_VIRTUAL,
    MemoryBlock {
        max_segment: 511,
        segment_start: 0x4000,
        ..mb(
            GB_REGION_CART_BANK0,
            "cart0",
            "ROM Bank",
            "Game Pak (32kiB)",
            0,
            0x8000,
            0x8000,
            MemoryBlockFlags::READ
                .union(MemoryBlockFlags::WORM)
                .union(MemoryBlockFlags::MAPPED),
        )
    },
    MemoryBlock {
        max_segment: 1,
        ..mb(
            GB_REGION_VRAM,
            "vram",
            "VRAM",
            "Video RAM (8kiB)",
            0x8000,
            0xC000,
            0x8000,
            MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
        )
    },
    MemoryBlock {
        max_segment: 3,
        ..mb(
            GB_REGION_EXTERNAL_RAM,
            "sram",
            "SRAM",
            "External RAM (8kiB)",
            0xA000,
            0xC000,
            0x8000,
            MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
        )
    },
    MemoryBlock {
        max_segment: 7,
        segment_start: 0xD000,
        ..mb(
            GB_REGION_WORKING_RAM_BANK0,
            "wram",
            "WRAM",
            "Working RAM (8kiB)",
            0xC000,
            0xE000,
            0x8000,
            MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
        )
    },
    mb(
        GB_BASE_OAM,
        "oam",
        "OAM",
        "OBJ Attribute Memory",
        0xFE00,
        0xFEA0,
        0xA0,
        MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
    ),
    mb(
        0xFF00,
        "io",
        "MMIO",
        "Memory-Mapped I/O",
        0xFF00,
        0xFF80,
        0x80,
        MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
    ),
    mb(
        GB_BASE_HRAM,
        "hram",
        "HRAM",
        "High RAM",
        0xFF80,
        0xFFFF,
        0x7F,
        MemoryBlockFlags::RW.union(MemoryBlockFlags::MAPPED),
    ),
];

const GB_SCREEN_REGIONS: [ScreenRegion; 1] = [ScreenRegion {
    id: 0,
    description: "Screen",
    x: 0,
    y: 0,
    w: GB_VIDEO_HORIZONTAL_PIXELS as i16,
    h: GB_VIDEO_VERTICAL_PIXELS as i16,
}];

const SGB_SCREEN_REGIONS: [ScreenRegion; 2] = [
    ScreenRegion {
        id: 0,
        description: "Screen",
        x: (256 - GB_VIDEO_HORIZONTAL_PIXELS as i16) / 2,
        y: (224 - GB_VIDEO_VERTICAL_PIXELS as i16) / 2,
        w: GB_VIDEO_HORIZONTAL_PIXELS as i16,
        h: GB_VIDEO_VERTICAL_PIXELS as i16,
    },
    ScreenRegion {
        id: 1,
        description: "Border",
        x: 0,
        y: 0,
        w: 256,
        h: 224,
    },
];

const GB_VIDEO_LAYERS: [ChannelInfo; 3] = [
    ChannelInfo {
        id: GB_LAYER_BACKGROUND,
        internal_name: "bg",
        visible_name: "Background",
        visible_type: "",
    },
    ChannelInfo {
        id: GB_LAYER_WINDOW,
        internal_name: "bgwin",
        visible_name: "Window",
        visible_type: "",
    },
    ChannelInfo {
        id: GB_LAYER_OBJ,
        internal_name: "obj",
        visible_name: "Objects",
        visible_type: "",
    },
];

const GB_AUDIO_CHANNELS: [ChannelInfo; 4] = [
    ChannelInfo {
        id: 0,
        internal_name: "ch1",
        visible_name: "Channel 1",
        visible_type: "Square/Sweep",
    },
    ChannelInfo {
        id: 1,
        internal_name: "ch2",
        visible_name: "Channel 2",
        visible_type: "Square",
    },
    ChannelInfo {
        id: 2,
        internal_name: "ch3",
        visible_name: "Channel 3",
        visible_type: "PCM",
    },
    ChannelInfo {
        id: 3,
        internal_name: "ch4",
        visible_name: "Channel 4",
        visible_type: "Noise",
    },
];

const GB_REGISTERS: [RegisterInfo; 14] = [
    reg("b", 1, 0xFF),
    reg("c", 1, 0xFF),
    reg("d", 1, 0xFF),
    reg("e", 1, 0xFF),
    reg("h", 1, 0xFF),
    reg("l", 1, 0xFF),
    reg("a", 1, 0xFF),
    reg("f", 1, 0xF0),
    reg("bc", 2, 0xFFFF),
    reg("de", 2, 0xFFFF),
    reg("hl", 2, 0xFFFF),
    reg("af", 2, 0xFFF0),
    reg("pc", 2, 0xFFFF),
    reg("sp", 2, 0xFFFF),
];

const fn reg(name: &'static str, width: u32, mask: u32) -> RegisterInfo {
    RegisterInfo {
        name,
        width,
        mask,
        kind: RegisterKind::Gpr,
    }
}

/// The `struct GBCore` equivalent.
pub struct GbCore {
    opts: CoreOptions,
    config: CoreConfig,
    platform: Box<dyn Platform>,
    machine: Option<GbMachine>,
    renderer_control: Rc<RefCell<RendererControl>>,
    video_buffer: Vec<Color>,
    video_stride: usize,
    has_video_buffer: bool,
    keys: u8,
    override_: Override,
    has_override: bool,
    memory_blocks: [MemoryBlock; 8],
    callbacks: Vec<CoreCallbacks>,
    memory_blocks_changed: u32,
    sync: Option<Box<dyn Sync>>,
    av_stream: Option<Box<dyn AvStream>>,
    cheat_device: Option<gb_peripherals::cheats::CheatDevice>,
    debugger: Option<Box<dyn Debugger>>,
    debugger_platform: Option<Box<dyn DebuggerPlatform>>,
    peripherals: [Option<Box<dyn Peripheral>>; 3],
    rumble: Option<Box<dyn Rumble>>,
    video_log_events: Vec<()>,
    video_log_active: bool,
}

impl Default for GbCore {
    fn default() -> Self {
        Self::new()
    }
}

impl GbCore {
    /// `GBCoreCreate`.
    #[must_use]
    pub fn new() -> Self {
        Self::with_platform(Box::new(FsPlatform))
    }

    /// `GBCoreCreate` with a caller-supplied platform/VFS.
    #[must_use]
    pub fn with_platform(platform: Box<dyn Platform>) -> Self {
        Self {
            opts: CoreOptions::default(),
            config: CoreConfig::new(Some("gb")),
            platform,
            machine: None,
            renderer_control: Rc::new(RefCell::new(RendererControl::default())),
            video_buffer: Vec::new(),
            video_stride: 0,
            has_video_buffer: false,
            keys: 0,
            override_: Override::new(0),
            has_override: false,
            memory_blocks: GB_BLOCKS,
            callbacks: Vec::new(),
            memory_blocks_changed: 0,
            sync: None,
            av_stream: None,
            cheat_device: None,
            debugger: None,
            debugger_platform: None,
            peripherals: [None, None, None],
            rumble: None,
            video_log_events: Vec::new(),
            video_log_active: false,
        }
    }

    /// `GBVideoLogPlayerCreate`; the proxy renderer is a `MINIMAL_CORE` feature of the C
    /// frontend, so the player is the normal core with the video-log hooks enabled.
    #[must_use]
    pub fn video_log_player() -> Self {
        Self::new()
    }

    /// `_GBCoreInit`.
    pub fn init(&mut self) -> bool {
        if self.machine.is_some() {
            return true;
        }
        let mut machine = GbMachine::new();
        {
            let renderer = SoftwareRenderer::new(self.renderer_control.clone());
            machine.system_mut().set_renderer(Box::new(renderer));
            machine.system_mut().key_source = self.keys;
            machine.system_mut().core_callbacks = self.callbacks.clone();
            machine.system_mut().stream = self.av_stream.take();
        }
        self.machine = Some(machine);
        self.memory_blocks = GB_BLOCKS;
        true
    }

    /// `_GBCoreDeinit`.
    pub fn deinit(&mut self) {
        if let Some(mut machine) = self.machine.take() {
            machine.system_mut().destroy();
        }
        self.cheat_device = None;
        self.debugger = None;
        self.debugger_platform = None;
        self.callbacks.clear();
        self.sync = None;
        self.av_stream = None;
    }

    /// The initialized machine. The machine is shared with its CPU through a `RefCell`, so the
    /// borrow guard is returned instead of a plain reference.
    #[must_use]
    pub fn system(&self) -> Option<std::cell::Ref<'_, GbSystem>> {
        self.machine
            .as_ref()
            .map(|machine| machine.system.borrow())
    }

    /// The initialized machine, mutably.
    pub fn system_mut(&mut self) -> Option<std::cell::RefMut<'_, GbSystem>> {
        self.machine
            .as_mut()
            .map(|machine| machine.system.borrow_mut())
    }

    /// The machine itself.
    #[must_use]
    pub fn machine(&self) -> Option<&GbMachine> {
        self.machine.as_ref()
    }

    /// The machine itself, mutably.
    pub fn machine_mut(&mut self) -> Option<&mut GbMachine> {
        self.machine.as_mut()
    }

    fn board_mut(&mut self) -> std::cell::RefMut<'_, GbSystem> {
        self.machine
            .as_mut()
            .expect("GbCore::init must be called before using the core")
            .system
            .borrow_mut()
    }

    /// `_GBCorePlatform`.
    #[must_use]
    pub const fn platform(&self) -> PlatformKind {
        PlatformKind::Gb
    }

    /// `_GBCoreSupportsFeature`.
    #[must_use]
    pub const fn supports_feature(&self, _feature: i32) -> bool {
        false
    }

    /// `_GBCoreSetSync`.
    pub fn set_sync(&mut self, sync: Option<Box<dyn Sync>>) {
        self.sync = sync;
        if let Some(mut system) = self.system_mut() {
            system.sync = None;
        }
        if let Some(sync) = self.sync.take()
            && let Some(mut system) = self.system_mut()
        {
            system.sync = Some(sync);
        }
    }

    /// The options (`struct mCoreOptions`).
    #[must_use]
    pub const fn options(&self) -> &CoreOptions {
        &self.opts
    }

    /// Replaces the options.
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
        let volume = if self.opts.mute { 0 } else { self.opts.volume };
        let frameskip = self.opts.frameskip;
        if let Some(mut system) = self.system_mut() {
            system.audio.master_volume = volume;
            system.video.frameskip = frameskip;
        }
    }

    /// `_GBCoreLoadConfig`.
    pub fn load_config(&mut self, config: &CoreConfig) {
        let volume = if self.opts.mute { 0 } else { self.opts.volume };
        let frameskip = self.opts.frameskip;
        {
            let mut system = self.board_mut();
            system.audio.master_volume = volume;
            system.video.frameskip = frameskip;
        }
        for index in 0..12 {
            let key = format!("gb.pal[{index}]");
            if let Some(color) = config.get_int_value(&key) {
                let mut system = self.board_mut();
                system.video.set_palette(index, color as u32);
            }
        }
        for key in [
            "gb.bios",
            "sgb.bios",
            "gbc.bios",
            "gb.model",
            "sgb.model",
            "cgb.model",
            "cgb.hybridModel",
            "cgb.sgbModel",
            "gb.colors",
            "useCgbColors",
            "allowOpposingDirections",
        ] {
            let value = config.get_value(key).map(str::to_owned);
            if let Some(value) = value {
                self.config.set_value(key, Some(&value));
            }
        }
        {
            let mut value = self
                .system()
                .is_some_and(|system| system.allow_opposing_directions);
            if let Some(parsed) = config.get_bool_value("allowOpposingDirections") {
                value = parsed;
            }
            let mut system = self.board_mut();
            system.allow_opposing_directions = value;
        }
        if let Some(borders) = config.get_bool_value("sgb.borders") {
            let mut system = self.board_mut();
            system.video.sgb_borders = borders;
            system.video.renderer_mut().enable_sgb_border(borders);
        }
    }

    /// `_GBCoreReloadConfigOption`.
    pub fn reload_config_option(&mut self, option: Option<&str>, config: Option<&CoreConfig>) {
        let from_core_config = config.is_none();
        let source = config.unwrap_or(&self.config);

        let Some(option) = option else {
            if self.opts.mute {
                if let Some(mut system) = self.system_mut() {
                    system.audio.master_volume = 0;
                }
            } else {
                let volume = self.opts.volume;
                if let Some(mut system) = self.system_mut() {
                    system.audio.master_volume = volume;
                }
            }
            let frameskip = self.opts.frameskip;
            if let Some(mut system) = self.system_mut() {
                system.video.frameskip = frameskip;
            }
            return;
        };

        let mute = source.get_bool_value("mute");
        let volume = source.get_int_value("volume");
        let frameskip = source.get_int_value("frameskip");
        let allow_opposing = source.get_bool_value("allowOpposingDirections");
        let allow_opposing_value = source
            .get_value("allowOpposingDirections")
            .map(str::to_owned);
        let borders = source.get_bool_value("sgb.borders");
        let mut palette = [None; 12];
        for (index, entry) in palette.iter_mut().enumerate() {
            *entry = source.get_int_value(&format!("gb.pal[{index}]"));
        }

        match option {
            "mute" => {
                if let Some(mute) = mute {
                    self.opts.mute = mute;
                    let volume = if mute { 0 } else { self.opts.volume };
                    if let Some(mut system) = self.system_mut() {
                        system.audio.master_volume = volume;
                    }
                }
            }
            "volume" => {
                if let Some(volume) = volume {
                    self.opts.volume = volume;
                    if !self.opts.mute {
                        let volume = self.opts.volume;
                        if let Some(mut system) = self.system_mut() {
                            system.audio.master_volume = volume;
                        }
                    }
                }
            }
            "frameskip" => {
                if let Some(frameskip) = frameskip {
                    self.opts.frameskip = frameskip;
                    if let Some(mut system) = self.system_mut() {
                        system.video.frameskip = frameskip;
                    }
                }
            }
            "allowOpposingDirections" => {
                if !from_core_config && let Some(value) = allow_opposing_value {
                    self.config
                        .set_value("allowOpposingDirections", Some(&value));
                }
                if let Some(value) = allow_opposing {
                    let mut system = self.board_mut();
                    system.allow_opposing_directions = value;
                }
            }
            "sgb.borders" => {
                if let Some(value) = borders {
                    let mut system = self.board_mut();
                    system.video.sgb_borders = value;
                    system.video.renderer_mut().enable_sgb_border(value);
                }
            }
            "gb.pal" => {
                for (index, color) in palette.into_iter().enumerate() {
                    if let Some(color) = color {
                        let mut system = self.board_mut();
                        system.video.set_palette(index, color as u32);
                    }
                }
                let is_dmg = self.system().is_some_and(|system| system.model < GbModel::SGB);
                if is_dmg {
                    let mut system = self.board_mut();
                    let (bgp, obp0, obp1) = {
                        let io = &system.io;
                        (
                            io[usize::from(gb_io::GB_REG_BGP)],
                            io[usize::from(gb_io::GB_REG_OBP0)],
                            io[usize::from(gb_io::GB_REG_OBP1)],
                        )
                    };
                    with_video(&mut system, |video, host| {
                        video.write_palette(host, gb_io::GB_REG_BGP, bgp);
                        video.write_palette(host, gb_io::GB_REG_OBP0, obp0);
                        video.write_palette(host, gb_io::GB_REG_OBP1, obp1);
                    });
                }
            }
            _ => {}
        }
    }

    /// `_GBCoreSetOverride`.
    pub fn set_override(&mut self, override_: Override) {
        self.override_ = override_;
        self.has_override = true;
    }

    /// Clears the forced override.
    pub fn clear_override(&mut self) {
        self.override_ = Override::new(0);
        self.has_override = false;
    }

    /// The override, if any.
    #[must_use]
    pub const fn override_(&self) -> Option<&Override> {
        if self.has_override {
            Some(&self.override_)
        } else {
            None
        }
    }

    /// `_GBCoreBaseVideoSize`.
    #[must_use]
    pub const fn base_video_size(&self) -> (u32, u32) {
        (256, 224)
    }

    /// `_GBCoreCurrentVideoSize`.
    #[must_use]
    pub fn current_video_size(&self) -> (u32, u32) {
        let Some(system) = self.system() else {
            return (GB_VIDEO_HORIZONTAL_PIXELS, GB_VIDEO_VERTICAL_PIXELS);
        };
        if system.model.0 & GbModel::SGB.0 == 0 || !system.video.sgb_borders {
            (GB_VIDEO_HORIZONTAL_PIXELS, GB_VIDEO_VERTICAL_PIXELS)
        } else {
            (256, 224)
        }
    }

    /// `_GBCoreVideoScale`.
    #[must_use]
    pub const fn video_scale(&self) -> u32 {
        1
    }

    /// `_GBCoreScreenRegions`.
    #[must_use]
    pub fn screen_regions(&self) -> &'static [ScreenRegion] {
        let sgb = self.system().is_some_and(|system| {
            system.model.0 & GbModel::SGB.0 != 0 && system.video.sgb_borders
        });
        if sgb {
            &SGB_SCREEN_REGIONS
        } else {
            &GB_SCREEN_REGIONS
        }
    }

    /// `_GBCoreSetVideoBuffer`.
    pub fn set_video_buffer(&mut self, buffer: Vec<Color>, stride: usize) {
        self.video_buffer = buffer;
        self.video_stride = stride;
        self.has_video_buffer = true;
        self.renderer_control.borrow_mut().has_output_buffer = true;
        self.renderer_control.borrow_mut().output_stride = stride;
    }

    /// `_GBCoreSetVideoGLTex`.
    pub fn set_video_gl_tex(&mut self, _texid: u32) {}

    /// `_GBCoreGetPixels`.
    #[must_use]
    pub fn get_pixels(&self) -> (usize, Vec<Color>) {
        if self.has_video_buffer {
            return (self.video_stride, self.video_buffer.clone());
        }
        let Some(machine) = self.machine.as_ref() else {
            return (0, Vec::new());
        };
        let handle = machine.system.borrow().renderer_handle();
        let renderer = handle.borrow();
        match renderer.as_ref() {
            Some(renderer) => {
                let (stride, pixels) = renderer.get_pixels();
                (stride, pixels.to_vec())
            }
            None => (0, Vec::new()),
        }
    }

    /// `_GBCorePutPixels`.
    pub fn put_pixels(&mut self, buffer: &[Color], stride: usize) {
        self.video_buffer.clear();
        self.video_buffer.extend_from_slice(buffer);
        self.video_stride = stride;
        self.has_video_buffer = true;
        self.renderer_control.borrow_mut().has_output_buffer = true;
        self.renderer_control.borrow_mut().output_stride = stride;
    }

    /// `_GBCoreGetAudioBuffer`: the pending samples, copied out of the shared machine.
    #[must_use]
    pub fn audio_buffer(&self) -> Vec<gb_audio::StereoSample> {
        self.system()
            .map_or_else(Vec::new, |system| system.audio_buffer.clone())
    }

    /// `_GBCoreSetAudioBufferSize`.
    pub fn set_audio_buffer_size(&mut self, samples: usize) {
        let Some(machine) = self.machine.as_mut() else {
            return;
        };
        let mut system = machine.system.borrow_mut();
        let mut audio = std::mem::replace(
            &mut system.audio,
            gb_audio::Audio::new(2048, gb_audio::AudioStyle::Dmg),
        );
        audio.resize_buffer(&mut *system, samples);
        system.audio = audio;
    }

    /// `_GBCoreAudioSampleRate`.
    #[must_use]
    pub const fn audio_sample_rate(&self) -> u32 {
        GB_AUDIO_SAMPLE_RATE
    }

    /// `_GBCoreGetAudioBufferSize`.
    #[must_use]
    pub fn audio_buffer_size(&self) -> usize {
        self.system().map_or(0, |system| system.audio.samples)
    }

    /// `_GBCoreAddCoreCallbacks`.
    pub fn add_core_callbacks(&mut self, callbacks: CoreCallbacks) {
        self.callbacks.push(callbacks);
        if let Some(mut system) = self.system_mut() {
            system.core_callbacks.push(callbacks);
        }
    }

    /// `_GBCoreRemoveCoreCallbacks`.
    pub fn remove_core_callbacks(&mut self, callbacks: &CoreCallbacks) {
        if let Some(index) = self.callbacks.iter().position(|entry| entry == callbacks) {
            self.callbacks.remove(index);
        }
        if let Some(mut system) = self.system_mut()
            && let Some(index) = system
                .core_callbacks
                .iter()
                .position(|entry| entry == callbacks)
        {
            system.core_callbacks.remove(index);
        }
    }

    /// `_GBCoreClearCoreCallbacks`.
    pub fn clear_core_callbacks(&mut self) {
        self.callbacks.clear();
        if let Some(mut system) = self.system_mut() {
            system.core_callbacks.clear();
        }
    }

    /// The registered callbacks.
    #[must_use]
    pub fn core_callbacks(&self) -> &[CoreCallbacks] {
        &self.callbacks
    }

    /// `_GBCoreSetAVStream`.
    pub fn set_av_stream(&mut self, mut stream: Option<Box<dyn AvStream>>) {
        if let Some(av_stream) = stream.as_mut() {
            let (width, height) = self.current_video_size();
            av_stream.video_dimensions_changed(width, height);
            av_stream.audio_rate_changed(GB_AUDIO_SAMPLE_RATE);
        }
        if let Some(mut system) = self.system_mut() {
            system.stream = stream;
        } else {
            self.av_stream = stream;
        }
    }

    /// `_GBCoreLoadROM`.
    pub fn load_rom(&mut self, file: Box<dyn File>) -> bool {
        self.machine
            .as_mut()
            .is_some_and(|machine| machine.system_mut().load_rom(file))
    }

    /// `GBIsROM`.
    #[must_use]
    pub fn is_rom(file: &mut dyn File) -> bool {
        GbSystem::is_rom(file)
    }

    /// `_GBCoreLoadBIOS`.
    pub fn load_bios(&mut self, file: Box<dyn File>, _type_: i32) -> bool {
        if let Some(machine) = self.machine.as_mut() {
            machine.system_mut().load_bios(file);
            true
        } else {
            false
        }
    }

    /// `_GBCoreLoadSave`.
    pub fn load_save(&mut self, file: Box<dyn File>) -> bool {
        self.machine
            .as_mut()
            .is_some_and(|machine| machine.system_mut().load_save(file))
    }

    /// `_GBCoreLoadTemporarySave`.
    pub fn load_temporary_save(&mut self, file: Box<dyn File>) -> bool {
        if let Some(machine) = self.machine.as_mut() {
            machine.system_mut().savedata_mask(file, false);
            true
        } else {
            false
        }
    }

    /// `_GBCoreLoadPatch`.
    pub fn load_patch(&mut self, file: &mut dyn File) -> bool {
        let Some(mut patch) = LoadedPatch::load(file) else {
            return false;
        };
        self.machine
            .as_mut()
            .is_some_and(|machine| machine.system_mut().apply_patch(&mut patch))
    }

    /// `_GBCoreUnloadROM`.
    pub fn unload_rom(&mut self) {
        self.cheat_device = None;
        if let Some(machine) = self.machine.as_mut() {
            machine.system_mut().unload_rom();
        }
    }

    /// `_GBCoreROMSize`.
    #[must_use]
    pub fn rom_size(&mut self) -> usize {
        if let Some(machine) = self.machine.as_mut() {
            let mut system = machine.system.borrow_mut();
            if let Some(file) = system.rom_file.as_mut() {
                let size = file.size();
                if size > 0 {
                    return size as usize;
                }
            }
            return system.pristine_rom_size;
        }
        0
    }

    /// `_GBCoreChecksum`.
    #[must_use]
    pub fn checksum(&mut self, type_: ChecksumType) -> Vec<u8> {
        let Some(machine) = self.machine.as_mut() else {
            return Vec::new();
        };
        let mut system = machine.system.borrow_mut();
        match type_ {
            ChecksumType::Crc32 => system.rom_crc32.to_le_bytes().to_vec(),
            ChecksumType::Md5 => {
                let data = rom_bytes(&mut system);
                mgba_util::md5::digest(&data).to_vec()
            }
            ChecksumType::Sha1 => {
                let data = rom_bytes(&mut system);
                mgba_util::sha1::digest(&data).to_vec()
            }
        }
    }

    /// `_GBCoreReset`.
    pub fn reset(&mut self) {
        if self.machine.is_none() {
            return;
        }
        if self.has_video_buffer {
            let control = self.renderer_control.clone();
            let renderer = SoftwareRenderer::new(control);
            self.machine
                .as_mut()
                .expect("checked")
                .system_mut()
                .set_renderer(Box::new(renderer));
        }

        let has_rom = self.system().is_some_and(|system| !system.rom.is_empty());
        if has_rom {
            let mut do_color_override = self
                .config
                .get_int_value("gb.colors")
                .unwrap_or(0);
            if do_color_override == 0 {
                do_color_override = self.config.get_int_value("useCgbColors").unwrap_or(0);
            }
            let header_crc32 = {
                let system = self.system().expect("checked");
                let header = system
                    .rom
                    .get(0x100..0x150)
                    .map_or([0; 0x50], |header| {
                        let mut bytes = [0; 0x50];
                        bytes.copy_from_slice(header);
                        bytes
                    });
                crc32(&header)
            };
            if !self.has_override {
                let mut override_ = Override::new(header_crc32);
                let config = OverrideConfig(&self.config);
                let found = gb_overrides::find(Some(&config), &mut override_);
                self.has_override = found
                    || (do_color_override != 0
                        && gb_overrides::color_find(
                            &mut override_,
                            gb_overrides::ColorLookup(do_color_override as u8),
                        ));
                self.override_ = override_;
            }
            if self.has_override {
                let override_ = self.override_;
                self.machine
                    .as_mut()
                    .expect("checked")
                    .system_mut()
                    .apply_override(&override_);
            }
            if !self.has_override || self.override_.model == gb_overrides::Model::AutoDetect {
                let model_gb = self.config.get_value("gb.model").map(str::to_owned);
                let model_sgb = self.config.get_value("sgb.model").map(str::to_owned);
                let model_cgb = self.config.get_value("cgb.model").map(str::to_owned);
                let model_hybrid = self.config.get_value("cgb.hybridModel").map(str::to_owned);
                let model_sgb_cgb = self.config.get_value("cgb.sgbModel").map(str::to_owned);
                if model_gb.is_some()
                    || model_cgb.is_some()
                    || model_sgb.is_some()
                    || model_hybrid.is_some()
                    || model_sgb_cgb.is_some()
                {
                    let models = {
                        let system = self.system().expect("checked");
                        valid_models(&system.rom)
                    };
                    let mut model = None;
                    match models {
                        0x60 => model = model_sgb.as_deref(),
                        0x40 => model = model_gb.as_deref(),
                        0xC0 => model = model_hybrid.as_deref(),
                        0xA0 | 0xE0 => model = model_sgb_cgb.as_deref(),
                        0x80 => model = model_cgb.as_deref(),
                        _ => {}
                    }
                    if let Some(name) = model {
                        let model = name_to_model(name);
                        self.machine
                            .as_mut()
                            .expect("checked")
                            .system_mut()
                            .model = model;
                    }
                }
            }
        }

        // BIOS auto-lookup (`ENABLE_VFS`).
        let has_bios = self.system().is_some_and(|system| system.bios_file.is_some());
        if !has_bios && self.opts.use_bios {
            let mut candidates = Vec::new();
            if let Some(bios) = self.opts.bios.clone() {
                candidates.push(bios);
            }
            if !has_bios {
                self.machine
                    .as_mut()
                    .expect("checked")
                    .system_mut()
                    .detect_model();
            }
            let model = self.system().expect("checked").model;
            let key = match model {
                GbModel::DMG | GbModel::MGB => Some("gb.bios"),
                GbModel::SGB | GbModel::SGB2 => Some("sgb.bios"),
                GbModel::CGB | GbModel::AGB | GbModel::SCGB => Some("gbc.bios"),
                _ => None,
            };
            if let Some(key) = key
                && let Some(path) = self.config.get_value(key)
            {
                candidates.push(path.to_owned());
            }
            if let Some(directory) = self.platform.config_directory() {
                let name = match model {
                    GbModel::DMG | GbModel::MGB => "gb_bios.bin",
                    GbModel::SGB | GbModel::SGB2 => "sgb_bios.bin",
                    GbModel::CGB | GbModel::AGB | GbModel::SCGB => "gbc_bios.bin",
                    _ => "",
                };
                if !name.is_empty() {
                    let separator = if directory.ends_with(['/', '\\']) {
                        ""
                    } else {
                        "/"
                    };
                    candidates.push(format!("{directory}{separator}{name}"));
                }
            }
            for candidate in candidates {
                if let Some(mut file) = self.platform.open_file(&candidate)
                    && GbSystem::is_bios(&mut *file)
                {
                    self.machine
                        .as_mut()
                        .expect("checked")
                        .system_mut()
                        .load_bios(file);
                    break;
                }
            }
        }

        self.update_memory_blocks();

        let do_skip = self.opts.skip_bios;
        let machine = self.machine.as_mut().expect("checked");
        machine.reset();
        if do_skip {
            machine.system_mut().skip_bios();
        }
        machine.system_mut().interrupt();
    }

    /// `_GBCoreRunFrame`.
    pub fn run_frame(&mut self) {
        if let Some(machine) = self.machine.as_mut() {
            machine.run_frame();
        }
    }

    /// Installs a GB lockstep node on the machine's serial unit.
    pub fn attach_lockstep(
        &mut self,
        lockstep: &gb_machine::GbLockstep,
        sync: gb_machine::GbLinkSync,
    ) -> bool {
        self.machine
            .as_mut()
            .is_some_and(|machine| machine.system_mut().attach_lockstep(lockstep, sync))
    }

    /// Removes the lockstep node installed by [`Self::attach_lockstep`].
    pub fn detach_lockstep(&mut self) {
        if let Some(machine) = self.machine.as_mut() {
            machine.system_mut().detach_lockstep();
        }
    }

    /// Whether the lockstep callbacks are sleeping this machine.
    #[must_use]
    pub fn link_asleep(&self) -> bool {
        self.machine
            .as_ref()
            .is_some_and(|machine| machine.system.borrow().link_asleep())
    }

    /// The serial driver's next event deadline.
    #[must_use]
    pub fn link_next_event(&self) -> Option<i32> {
        self.machine
            .as_ref()
            .and_then(|machine| machine.system.borrow().link_next_event())
    }

    /// Runs the serial driver's timing event.
    pub fn run_link_event(&mut self, cycles_late: u32) {
        if let Some(machine) = self.machine.as_mut() {
            machine.system_mut().run_link_event(cycles_late);
        }
    }

    /// `_GBCoreRunLoop`.
    pub fn run_loop(&mut self) {
        if let Some(machine) = self.machine.as_mut() {
            machine.run_loop();
        }
    }

    /// `_GBCoreStep`.
    pub fn step(&mut self) {
        if let Some(machine) = self.machine.as_mut() {
            machine.step();
        }
    }

    /// `_GBCoreStateSize`.
    #[must_use]
    pub const fn state_size(&self) -> usize {
        crate::state::STATE_SIZE
    }

    /// `_GBCoreLoadState`.
    pub fn load_state(&mut self, state: &[u8]) -> bool {
        self.machine
            .as_mut()
            .is_some_and(|machine| crate::state::load(machine, state))
    }

    /// `_GBCoreSaveState`.
    pub fn save_state(&mut self) -> Vec<u8> {
        self.machine
            .as_mut()
            .map_or_else(Vec::new, crate::state::save)
    }

    /// `_GBCoreLoadExtraState`.
    pub fn load_extra_state(&mut self, _extdata: &StateExtdata) -> bool {
        true
    }

    /// `_GBCoreSaveExtraState`.
    pub fn save_extra_state(&mut self, _extdata: &mut StateExtdata) {}

    /// `_GBCoreSetKeys`.
    pub fn set_keys(&mut self, keys: u32) {
        self.keys = keys as u8;
        let keys = self.keys;
        if let Some(mut system) = self.system_mut() {
            system.key_source = keys;
            gb_io::Io::test_keypad_irq(&mut *system);
        }
    }

    /// `_GBCoreAddKeys`.
    pub fn add_keys(&mut self, keys: u32) {
        self.keys |= keys as u8;
        let keys = self.keys;
        if let Some(mut system) = self.system_mut() {
            system.key_source = keys;
            gb_io::Io::test_keypad_irq(&mut *system);
        }
    }

    /// `_GBCoreClearKeys`.
    pub fn clear_keys(&mut self, keys: u32) {
        self.keys &= !(keys as u8);
        let keys = self.keys;
        if let Some(mut system) = self.system_mut() {
            system.key_source = keys;
        }
    }

    /// `_GBCoreGetKeys`.
    #[must_use]
    pub const fn keys(&self) -> u32 {
        self.keys as u32
    }

    /// `_GBCoreFrameCounter`.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.system().map_or(0, |system| system.frame_counter())
    }

    /// `_GBCoreFrameCycles`.
    #[must_use]
    pub fn frame_cycles(&self) -> i32 {
        self.system().map_or(GB_FRAME_CYCLES, |system| {
            if system.model >= GbModel::CGB {
                GB_FRAME_CYCLES << 1
            } else {
                GB_FRAME_CYCLES
            }
        })
    }

    /// `_GBCoreFrequency`.
    #[must_use]
    pub fn frequency(&self) -> i32 {
        self.system().map_or(DMG_SM83_FREQUENCY, |system| {
            if system.model == GbModel::SGB {
                SGB_SM83_FREQUENCY
            } else if system.model >= GbModel::CGB {
                CGB_SM83_FREQUENCY
            } else {
                DMG_SM83_FREQUENCY
            }
        })
    }

    /// `_GBCoreTimingFrequency`.
    #[must_use]
    pub fn timing_frequency(&self) -> i32 {
        self.system().map_or(CGB_SM83_FREQUENCY, |system| {
            if system.model == GbModel::SGB {
                SGB_SM83_FREQUENCY * 2
            } else {
                CGB_SM83_FREQUENCY
            }
        })
    }

    /// `_GBCoreGetGameInfo`.
    #[must_use]
    pub fn game_info(&self) -> GameInfo {
        self.system().map_or_else(GameInfo::default, |system| system.get_game_info())
    }

    /// `_GBCoreSetPeripheral`.
    pub fn set_peripheral(&mut self, type_: i32, peripheral: Option<Box<dyn Peripheral>>) {
        match type_ {
            PERIPH_ROTATION => self.peripherals[0] = peripheral,
            PERIPH_RUMBLE => {
                if let Some(mut system) = self.system_mut() {
                    system.rumble = None;
                }
                self.rumble = None;
                self.peripherals[1] = peripheral;
            }
            PERIPH_IMAGE_SOURCE => self.peripherals[2] = peripheral,
            _ => {}
        }
    }

    /// `_GBCoreGetPeripheral`.
    #[must_use]
    pub fn get_peripheral(&self, type_: i32) -> Option<&dyn Peripheral> {
        let index = match type_ {
            PERIPH_ROTATION => 0,
            PERIPH_RUMBLE => 1,
            PERIPH_IMAGE_SOURCE => 2,
            _ => return None,
        };
        self.peripherals[index].as_deref()
    }

    /// `_GBCoreBusRead8`.
    pub fn bus_read8(&mut self, address: u32) -> u32 {
        self.bus_load(address as u16).into()
    }

    /// `_GBCoreBusRead16`.
    pub fn bus_read16(&mut self, address: u32) -> u32 {
        u32::from(self.bus_load(address as u16))
            | (u32::from(self.bus_load((address as u16).wrapping_add(1))) << 8)
    }

    /// `_GBCoreBusRead32`.
    pub fn bus_read32(&mut self, address: u32) -> u32 {
        let address = address as u16;
        u32::from(self.bus_load(address))
            | (u32::from(self.bus_load(address.wrapping_add(1))) << 8)
            | (u32::from(self.bus_load(address.wrapping_add(2))) << 16)
            | (u32::from(self.bus_load(address.wrapping_add(3))) << 24)
    }

    /// `_GBCoreBusWrite8`.
    pub fn bus_write8(&mut self, address: u32, value: u8) {
        self.bus_store(address as u16, value);
    }

    /// `_GBCoreBusWrite16`.
    pub fn bus_write16(&mut self, address: u32, value: u16) {
        let address = address as u16;
        self.bus_store(address, value as u8);
        self.bus_store(address.wrapping_add(1), (value >> 8) as u8);
    }

    /// `_GBCoreBusWrite32`.
    pub fn bus_write32(&mut self, address: u32, value: u32) {
        let address = address as u16;
        self.bus_store(address, value as u8);
        self.bus_store(address.wrapping_add(1), (value >> 8) as u8);
        self.bus_store(address.wrapping_add(2), (value >> 16) as u8);
        self.bus_store(address.wrapping_add(3), (value >> 24) as u8);
    }

    /// `_GBCoreRawRead8`.
    pub fn raw_read8(&mut self, address: u32, segment: i32) -> u32 {
        self.raw_view(address as u16, segment).into()
    }

    /// `_GBCoreRawRead16`.
    pub fn raw_read16(&mut self, address: u32, segment: i32) -> u32 {
        u32::from(self.raw_view(address as u16, segment))
            | (u32::from(self.raw_view((address as u16).wrapping_add(1), segment)) << 8)
    }

    /// `_GBCoreRawRead32`.
    pub fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        let address = address as u16;
        u32::from(self.raw_view(address, segment))
            | (u32::from(self.raw_view(address.wrapping_add(1), segment)) << 8)
            | (u32::from(self.raw_view(address.wrapping_add(2), segment)) << 16)
            | (u32::from(self.raw_view(address.wrapping_add(3), segment)) << 24)
    }

    /// `_GBCoreRawWrite8`.
    pub fn raw_write8(&mut self, address: u32, segment: i32, value: u8) {
        self.raw_patch(address as u16, segment, value);
    }

    /// `_GBCoreRawWrite16`.
    pub fn raw_write16(&mut self, address: u32, segment: i32, value: u16) {
        let address = address as u16;
        self.raw_patch(address, segment, value as u8);
        self.raw_patch(address.wrapping_add(1), segment, (value >> 8) as u8);
    }

    /// `_GBCoreRawWrite32`.
    pub fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        let address = address as u16;
        self.raw_patch(address, segment, value as u8);
        self.raw_patch(address.wrapping_add(1), segment, (value >> 8) as u8);
        self.raw_patch(address.wrapping_add(2), segment, (value >> 16) as u8);
        self.raw_patch(address.wrapping_add(3), segment, (value >> 24) as u8);
    }

    /// `_GBListMemoryBlocks`.
    #[must_use]
    pub fn list_memory_blocks(&self) -> &[MemoryBlock] {
        &self.memory_blocks
    }

    /// `_GBGetMemoryBlock`: the data and the `sizeOut` value. The bytes are copied out of the
    /// shared machine; the C function returns a pointer into it.
    #[must_use]
    pub fn get_memory_block(&self, id: u32) -> Option<(Vec<u8>, usize)> {
        let system = self.system()?;
        let is_cgb = system.model >= GbModel::CGB;
        match id {
            GB_REGION_CART_BANK0 => Some((system.rom.clone(), system.rom_size)),
            GB_REGION_VRAM => {
                let size = GB_SIZE_VRAM_BANK0 * if is_cgb { 1 } else { 2 };
                Some((system.vram.to_vec(), size))
            }
            GB_REGION_EXTERNAL_RAM => Some((system.sram.clone(), system.sram_size)),
            GB_REGION_WORKING_RAM_BANK0 => {
                let size = GB_SIZE_WORKING_RAM_BANK0 * if is_cgb { 8 } else { 2 };
                Some((system.memory().wram.to_vec(), size))
            }
            GB_BASE_OAM => Some((system.oam.to_vec(), GB_SIZE_OAM)),
            GB_BASE_HRAM => Some((system.memory().hram.to_vec(), GB_SIZE_HRAM)),
            _ => None,
        }
    }

    /// `_GBCoreListRegisters`.
    #[must_use]
    pub const fn list_registers(&self) -> &'static [RegisterInfo] {
        &GB_REGISTERS
    }

    /// `_GBCoreReadRegister`.
    #[must_use]
    pub fn read_register(&mut self, name: &str) -> Option<i32> {
        let machine = self.machine.as_mut()?;
        machine.publish_cpu();
        let regs = &machine.cpu.state.regs;
        let value = if name.eq_ignore_ascii_case("b") {
            i32::from(regs.b)
        } else if name.eq_ignore_ascii_case("c") {
            i32::from(regs.c)
        } else if name.eq_ignore_ascii_case("d") {
            i32::from(regs.d)
        } else if name.eq_ignore_ascii_case("e") {
            i32::from(regs.e)
        } else if name.eq_ignore_ascii_case("h") {
            i32::from(regs.h)
        } else if name.eq_ignore_ascii_case("l") {
            i32::from(regs.l)
        } else if name.eq_ignore_ascii_case("a") {
            i32::from(regs.a)
        } else if name.eq_ignore_ascii_case("f") {
            i32::from(regs.f.0)
        } else if name.eq_ignore_ascii_case("bc") {
            i32::from(regs.bc())
        } else if name.eq_ignore_ascii_case("de") {
            i32::from(regs.de())
        } else if name.eq_ignore_ascii_case("hl") {
            i32::from(regs.hl())
        } else if name.eq_ignore_ascii_case("af") {
            i32::from(regs.af())
        } else if name.eq_ignore_ascii_case("pc") {
            i32::from(regs.pc)
        } else if name.eq_ignore_ascii_case("sp") {
            i32::from(regs.sp)
        } else {
            return None;
        };
        Some(value)
    }

    /// `_GBCoreWriteRegister`.
    pub fn write_register(&mut self, name: &str, value: i32) -> bool {
        let Some(machine) = self.machine.as_mut() else {
            return false;
        };
        let set_pc;
        {
            let regs = &mut machine.cpu.state.regs;
            set_pc = match name {
                "b" => {
                    regs.b = value as u8;
                    None
                }
                "c" => {
                    regs.c = value as u8;
                    None
                }
                "d" => {
                    regs.d = value as u8;
                    None
                }
                "e" => {
                    regs.e = value as u8;
                    None
                }
                "h" => {
                    regs.h = value as u8;
                    None
                }
                "l" => {
                    regs.l = value as u8;
                    None
                }
                "a" => {
                    regs.a = value as u8;
                    None
                }
                "f" => {
                    regs.f = sm83::Flags(value as u8 & 0xF0);
                    None
                }
                "bc" => {
                    regs.set_bc(value as u16);
                    None
                }
                "de" => {
                    regs.set_de(value as u16);
                    None
                }
                "hl" => {
                    regs.set_hl(value as u16);
                    None
                }
                "af" => {
                    regs.set_af(value as u16);
                    regs.f = sm83::Flags(regs.f.0 & 0xF0);
                    None
                }
                "pc" => {
                    regs.pc = value as u16;
                    Some(regs.pc)
                }
                "sp" => {
                    regs.sp = value as u16;
                    None
                }
                _ => return false,
            };
        }
        machine.publish_cpu();
        if let Some(pc) = set_pc {
            let Sm83Parts { memory, state } = split_cpu(&mut machine.cpu);
            memory.set_active_region(state, pc);
            machine.fetch_cpu();
        }
        true
    }

    /// `_GBCoreCheatDevice`.
    pub fn cheat_device(&mut self) -> &mut gb_peripherals::cheats::CheatDevice {
        self.cheat_device
            .get_or_insert_with(gb_peripherals::cheats::create_device)
    }

    /// The existing cheat device.
    #[must_use]
    pub fn existing_cheat_device(&self) -> Option<&gb_peripherals::cheats::CheatDevice> {
        self.cheat_device.as_ref()
    }

    /// `_GBCoreSavedataClone`.
    #[must_use]
    pub fn savedata_clone(&mut self) -> Option<Vec<u8>> {
        let machine = self.machine.as_mut()?;
        let mut system = machine.system.borrow_mut();
        let sram_size = system.sram_size.min(system.sram.len());
        let mut size = sram_size;
        let vf_size = system
            .sram_file
            .as_mut()
            .map_or(0, |file| file.size().max(0) as usize);
        if vf_size > size {
            size = vf_size;
        }
        if size == 0 {
            return None;
        }
        let mut view = vec![0u8; size];
        if sram_size > 0 {
            view[..sram_size].copy_from_slice(&system.sram[..sram_size]);
        }
        if vf_size > sram_size
            && let Some(file) = system.sram_file.as_mut()
        {
            file.seek(sram_size as i64, SeekWhence::Start);
            file.read(&mut view[sram_size..vf_size]);
        }
        Some(view)
    }

    /// `_GBCoreSavedataRestore`.
    pub fn savedata_restore(&mut self, sram: &[u8], writeback: bool) -> bool {
        let Some(machine) = self.machine.as_mut() else {
            return false;
        };
        let mut system = machine.system.borrow_mut();
        if !writeback {
            system.savedata_mask(Box::new(MemoryFile::new(sram)), true);
            return true;
        }
        if let Some(file) = system.sram_file.as_mut() {
            file.seek(0, SeekWhence::Start);
            return file.write(sram) > 0;
        }
        let size = sram.len().min(0x20000);
        system.resize_sram(size);
        let copy = size.min(system.sram.len());
        system.sram[..copy].copy_from_slice(&sram[..copy]);
        true
    }

    /// `_GBCoreListVideoLayers`.
    #[must_use]
    pub const fn list_video_layers(&self) -> &'static [ChannelInfo] {
        &GB_VIDEO_LAYERS
    }

    /// `_GBCoreListAudioChannels`.
    #[must_use]
    pub const fn list_audio_channels(&self) -> &'static [ChannelInfo] {
        &GB_AUDIO_CHANNELS
    }

    /// `_GBCoreEnableVideoLayer`.
    pub fn enable_video_layer(&mut self, id: u32, enable: bool) {
        let mut control = self.renderer_control.borrow_mut();
        match id {
            GB_LAYER_BACKGROUND => control.disable_bg = !enable,
            GB_LAYER_WINDOW => control.disable_win = !enable,
            GB_LAYER_OBJ => control.disable_obj = !enable,
            _ => {}
        }
    }

    /// Whether the channel is force-disabled (`forceDisableCh`).
    #[must_use]
    pub fn audio_channel_disabled(&self, id: usize) -> bool {
        self.system()
            .is_some_and(|system| system.audio.force_disable_ch.get(id).copied().unwrap_or(false))
    }

    /// `_GBCoreEnableAudioChannel`.
    pub fn enable_audio_channel(&mut self, id: usize, enable: bool) {
        if let Some(mut system) = self.system_mut()
            && let Some(channel) = system.audio.force_disable_ch.get_mut(id)
        {
            *channel = !enable;
        }
    }

    /// `_GBCoreAdjustVideoLayer`.
    pub fn adjust_video_layer(&mut self, id: u32, x: i32, y: i32) {
        let mut control = self.renderer_control.borrow_mut();
        match id {
            GB_LAYER_BACKGROUND => {
                control.offset_scx = x as i16;
                control.offset_scy = y as i16;
            }
            GB_LAYER_WINDOW => {
                control.offset_wx = x as i16;
                control.offset_wy = y as i16;
            }
            GB_LAYER_OBJ => {
                control.obj_offset_x = x as i16;
                control.obj_offset_y = y as i16;
            }
            _ => {}
        }
    }

    /// `_GBCoreStartVideoLog`.
    pub fn start_video_log(&mut self) {
        self.video_log_active = true;
        self.video_log_events.push(());
    }

    /// `_GBCoreEndVideoLog`.
    pub fn end_video_log(&mut self) {
        self.video_log_active = false;
    }

    /// Whether the video-log hooks are active.
    #[must_use]
    pub const fn video_log_active(&self) -> bool {
        self.video_log_active
    }

    /// `_GBCoreAttachDebugger` (the SM83 hotplug path is not part of the machine crate).
    pub fn attach_debugger(&mut self, debugger: Box<dyn Debugger>) {
        self.debugger = Some(debugger);
    }

    /// `_GBCoreDetachDebugger`.
    pub fn detach_debugger(&mut self) {
        self.debugger = None;
    }

    /// `_GBCoreDebuggerPlatform`.
    pub fn debugger_platform(&mut self, platform: Box<dyn DebuggerPlatform>) -> &mut dyn DebuggerPlatform {
        self.debugger_platform = Some(platform);
        &mut **self.debugger_platform.as_mut().expect("just set")
    }

    /// The renderer control shared with the installed renderer.
    #[must_use]
    pub fn renderer_control(&self) -> &Rc<RefCell<RendererControl>> {
        &self.renderer_control
    }

    /// The number of `memoryBlocksChanged` callbacks fired.
    #[must_use]
    pub const fn memory_blocks_changed(&self) -> u32 {
        self.memory_blocks_changed
    }

    /// Sets the rumble device (`memory.rumble`).
    pub fn set_rumble(&mut self, rumble: Option<Box<dyn Rumble>>) {
        self.rumble = rumble;
        if let Some(mut system) = self.system_mut() {
            system.rumble = None;
        }
        let mut rumble = self.rumble.take();
        if let Some(mut system) = self.system_mut()
            && rumble.is_some()
        {
            system.rumble = rumble.take();
        }
        self.rumble = rumble;
    }

    fn update_memory_blocks(&mut self) {
        let Some(system) = self.system() else {
            return;
        };
        let is_cgb = system.model >= GbModel::CGB;
        let rom_size = system.rom_size;
        let sram_size = system.sram_size;
        drop(system);
        self.memory_blocks = if is_cgb { GBC_BLOCKS } else { GB_BLOCKS };
        for block in &mut self.memory_blocks {
            if block.id == GB_REGION_CART_BANK0 {
                block.size = rom_size;
                block.max_segment = (rom_size / GB_SIZE_CART_BANK0) as u16;
            } else if block.id == GB_REGION_EXTERNAL_RAM {
                block.size = sram_size;
                block.max_segment = (sram_size / GB_SIZE_EXTERNAL_RAM) as u16;
            } else {
                continue;
            }
            if block.max_segment != 0 {
                block.max_segment -= 1;
            }
        }
        self.memory_blocks_changed = self
            .memory_blocks_changed
            .saturating_add(
                self.callbacks
                    .iter()
                    .filter(|callbacks| callbacks.memory_blocks_changed)
                    .count() as u32,
            );
    }

    fn bus_load(&mut self, address: u16) -> u8 {
        let Some(machine) = self.machine.as_mut() else {
            return 0xFF;
        };
        machine.publish_cpu();
        let Sm83Parts { memory, state } = split_cpu(&mut machine.cpu);
        let value = memory.load8(state, address);
        machine.fetch_cpu();
        value
    }

    fn bus_store(&mut self, address: u16, value: u8) {
        let Some(machine) = self.machine.as_mut() else {
            return;
        };
        machine.publish_cpu();
        let Sm83Parts { memory, state } = split_cpu(&mut machine.cpu);
        memory.store8(state, address, value);
        machine.fetch_cpu();
    }

    fn raw_view(&mut self, address: u16, segment: i32) -> u8 {
        let Some(machine) = self.machine.as_mut() else {
            return 0xFF;
        };
        machine.publish_cpu();
        let value = machine
            .system_mut()
            .with_memory(|bus, host| bus.view8(host, address, segment));
        machine.fetch_cpu();
        value
    }

    fn raw_patch(&mut self, address: u16, segment: i32, value: u8) {
        let Some(machine) = self.machine.as_mut() else {
            return;
        };
        machine.publish_cpu();
        machine.system_mut().with_memory(|bus, host| {
            bus.patch8(host, address, value as i8, segment);
        });
        machine.fetch_cpu();
    }
}

struct Sm83Parts<'a> {
    memory: &'a mut Box<dyn sm83::Memory>,
    state: &'a mut sm83::CpuState,
}

fn split_cpu(cpu: &mut sm83::Sm83) -> Sm83Parts<'_> {
    let sm83::Sm83 { memory, state, .. } = cpu;
    Sm83Parts { memory, state }
}


fn with_video(system: &mut GbSystem, f: impl FnOnce(&mut Video<RendererProxy>, &mut GbSystem)) {
    let renderer = RendererProxy::new(system.renderer_handle());
    let mut video = std::mem::replace(&mut system.video, Video::new(renderer));
    f(&mut video, system);
    system.video = video;
}

fn rom_bytes(system: &mut GbSystem) -> Vec<u8> {
    if let Some(file) = system.rom_file.as_mut() {
        let size = file.size().max(0) as usize;
        let mut data = vec![0u8; size];
        file.seek(0, SeekWhence::Start);
        let read = file.read(&mut data);
        data.truncate(read);
        return data;
    }
    if !system.rom.is_empty() && system.is_pristine {
        return system.rom[..system.pristine_rom_size.min(system.rom.len())].to_vec();
    }
    Vec::new()
}
