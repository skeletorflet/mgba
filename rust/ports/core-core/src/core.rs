//! `struct mCore`, its helper functions and the savestate wrappers.

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use core_config::{CoreConfig, CoreOptions};
use core_interface::{RTC_CUSTOM_START, RtcCustom, RtcOverride};
use mgba_util::vfs::{MemoryFile, VFile};
use serialize::{CoreState, StateExtdata};

use crate::M_CORE_MEMORY_MAPPED;

/// `enum mPlatform`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// `mPLATFORM_NONE`.
    None = -1,
    /// `mPLATFORM_GBA`.
    Gba = 0,
    /// `mPLATFORM_GB`.
    Gb = 1,
}

/// `enum mCoreRegisterType`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterType {
    /// `mCORE_REGISTER_GPR`.
    Gpr = 0,
    /// `mCORE_REGISTER_FPR`.
    Fpr = 1,
    /// `mCORE_REGISTER_FLAGS`.
    Flags = 2,
    /// `mCORE_REGISTER_SIMD`.
    Simd = 3,
}

/// `struct mCoreMemoryBlock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreMemoryBlock {
    pub id: usize,
    pub internal_name: String,
    pub short_name: String,
    pub long_name: String,
    pub start: u32,
    pub end: u32,
    pub size: u32,
    pub flags: u32,
    pub max_segment: u16,
    pub segment_start: u32,
}

/// `struct mCoreRegisterInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreRegisterInfo {
    pub name: String,
    pub aliases: Vec<String>,
    pub width: u32,
    pub mask: u32,
    pub r#type: RegisterType,
}

/// The mutable `struct mRTCSource*` fields of `struct mRTCGenericSource`.
///
/// `mCoreSetRTC` only writes the custom source and its override; the rest of the generic
/// source (sampling, unix time, serialization) lives in the `core-interface` crate.
pub struct RtcSourceState {
    /// `mRTCGenericSource.override`.
    pub r#override: RtcOverride,
    /// `mRTCGenericSource.value`.
    pub value: i64,
    /// `mRTCGenericSource.custom`.
    pub custom: Option<Box<dyn RtcCustom>>,
}

impl Default for RtcSourceState {
    fn default() -> Self {
        Self {
            r#override: RtcOverride::NoOverride,
            value: 0,
            custom: None,
        }
    }
}

/// The core operations `src/core/core.c` drives.
///
/// This is the subset of the C function-pointer table the helpers in this crate call: the
/// configuration and options a core owns, its generic RTC source fields, its memory blocks and
/// registers, its clock, its savestate buffers and its ROM/save loaders. Everything else in
/// `struct mCore` belongs to the concrete GBA/GB cores or to units that were not part of this
/// port.
pub trait Core {
    /// `core->platform`.
    fn platform(&self) -> Platform;

    /// `core->config`.
    fn config(&self) -> &CoreConfig;

    /// `core->config`, mutably.
    fn config_mut(&mut self) -> &mut CoreConfig;

    /// `core->opts`.
    fn options(&self) -> &CoreOptions;

    /// `core->opts`, mutably.
    fn options_mut(&mut self) -> &mut CoreOptions;

    /// `core->rtc`'s mutable source fields.
    fn rtc(&mut self) -> &mut RtcSourceState;

    /// `core->setAudioBufferSize`.
    fn set_audio_buffer_size(&mut self, samples: usize);

    /// `core->loadConfig`.
    fn load_config(&mut self, config: &CoreConfig);

    /// `core->isROM`.
    fn is_rom(&mut self, vf: &mut dyn VFile) -> bool;

    /// `core->loadROM`; the core takes ownership of the file.
    fn load_rom(&mut self, vf: Box<dyn VFile>) -> bool;

    /// `core->unloadROM`.
    fn unload_rom(&mut self);

    /// `core->loadSave`; the core takes ownership of the file.
    fn load_save(&mut self, vf: Box<dyn VFile>) -> bool;

    /// `core->loadTemporarySave`; the core takes ownership of the file.
    fn load_temporary_save(&mut self, vf: Box<dyn VFile>) -> bool;

    /// `core->listMemoryBlocks`.
    fn list_memory_blocks(&self) -> &[CoreMemoryBlock];

    /// `core->getMemoryBlock`: the whole block with the given id.
    fn memory_block(&mut self, id: usize) -> Option<&mut [u8]>;

    /// `core->listRegisters`.
    fn list_registers(&self) -> &[CoreRegisterInfo];

    /// `core->frequency`.
    fn frequency(&self) -> i32;

    /// `core->frameCycles`.
    fn frame_cycles(&self) -> i32;

    /// `core->stateSize`.
    fn state_size(&self) -> usize;

    /// `core->saveState`; the core writes the whole buffer.
    fn save_state(&mut self, state: &mut [u8]);

    /// `core->loadState`.
    fn load_state(&mut self, state: &[u8]) -> bool;

    /// `core->saveExtraState`.
    fn save_extra_state(&mut self, extdata: &mut StateExtdata);

    /// `core->loadExtraState`.
    fn load_extra_state(&mut self, extdata: &StateExtdata);
}

/// `mCoreInitConfig`: replaces the core's configuration with a fresh one for `port`.
pub fn init_config<C: Core + ?Sized>(core: &mut C, port: Option<&str>) {
    *core.config_mut() = CoreConfig::new(port);
}

/// The keys `mCoreLoadForeignConfig` copies into the core's own configuration.
const FOREIGN_CONFIG_KEYS: [&str; 3] = ["cheatAutosave", "cheatAutoload", "savePlayerId"];

/// The options half of `mCoreLoadForeignConfig`.
fn map_foreign_options<C: Core + ?Sized>(core: &mut C, config: &CoreConfig) {
    config.map(core.options_mut());
    if core.options().audio_buffers != 0 {
        let samples = core.options().audio_buffers;
        core.set_audio_buffer_size(samples);
    }
}

/// `mCoreLoadConfig`: loads `config.ini` and then applies the result as foreign configuration.
///
/// The C function passes `&core->config` as both source and target because the two are the
/// same object. The port moves the configuration out while the `&mut Core` borrow is active,
/// applies the self-copy on the detached value, and puts it back, so the resulting tables match
/// the C ones. The only difference is that a `loadConfig` implementation that reaches back into
/// `core->config` instead of using the passed configuration sees an empty table during the call.
pub fn load_config<C: Core + ?Sized>(core: &mut C) {
    core.config_mut().load();
    let mut config = std::mem::replace(core.config_mut(), CoreConfig::new(None));
    map_foreign_options(core, &config);
    for key in FOREIGN_CONFIG_KEYS {
        if let Some(value) = config.lookup_value(key).map(str::to_owned) {
            config.set_value(key, Some(&value));
        }
    }
    core.load_config(&config);
    *core.config_mut() = config;
}

/// `mCoreLoadForeignConfig`.
///
/// The `mDirectorySetMapOptions` branch is compiled out with `ENABLE_DIRECTORIES`, matching
/// the oracle build.
pub fn load_foreign_config<C: Core + ?Sized>(core: &mut C, config: &CoreConfig) {
    map_foreign_options(core, config);
    for key in FOREIGN_CONFIG_KEYS {
        core.config_mut().copy_value(config, key);
    }
    core.load_config(config);
}

/// `mCoreSetRTC`: points the generic RTC source at `source` and selects the custom override.
pub fn set_rtc<C: Core + ?Sized>(core: &mut C, source: Option<Box<dyn RtcCustom>>) {
    let rtc = core.rtc();
    rtc.custom = source;
    rtc.r#override = RtcOverride::Custom(RTC_CUSTOM_START);
}

/// `mCoreGetMemoryBlock`: the mapped block containing `start`, from `start` on.
pub fn get_memory_block<'a, C: Core + ?Sized>(
    core: &'a mut C,
    start: u32,
    size: &mut usize,
) -> Option<&'a mut [u8]> {
    get_memory_block_masked(core, start, size, M_CORE_MEMORY_MAPPED)
}

/// `mCoreGetMemoryBlockMasked`.
///
/// The C code adds the offset to the block pointer even when the core returned `NULL` and
/// subtracts it from the size unconditionally; the port returns `None` instead when the block
/// cannot be reached, which is the only safe equivalent.
pub fn get_memory_block_masked<'a, C: Core + ?Sized>(
    core: &'a mut C,
    start: u32,
    size: &mut usize,
    mask: u32,
) -> Option<&'a mut [u8]> {
    let block = get_memory_block_info(core, start)?.clone();
    if block.flags & mask == 0 {
        return None;
    }
    let offset = (start - block.start) as usize;
    let data = core.memory_block(block.id)?;
    if offset > data.len() {
        return None;
    }
    let data = &mut data[offset..];
    *size = data.len();
    Some(data)
}

/// `mCoreGetMemoryBlockInfo`: the first mapped block containing `address`.
pub fn get_memory_block_info<C: Core + ?Sized>(core: &C, address: u32) -> Option<&CoreMemoryBlock> {
    core.list_memory_blocks().iter().find(|block| {
        block.flags & M_CORE_MEMORY_MAPPED != 0
            && address >= block.start
            && address < block.start.wrapping_add(block.size)
    })
}

/// `mCoreGetRegisterInfo`: the register with exactly `name`.
pub fn get_register_info<'a, C: Core + ?Sized>(
    core: &'a C,
    name: &str,
) -> Option<&'a CoreRegisterInfo> {
    core.list_registers()
        .iter()
        .find(|register| register.name == name)
}

/// `mCoreCalculateFramerateRatio`.
///
/// The C code stores `core->frequency()` and `core->frameCycles()` in `uint32_t` before the
/// double arithmetic; the port keeps those conversions.
pub fn calculate_framerate_ratio<C: Core + ?Sized>(core: &C, desired_frame_rate: f64) -> f64 {
    let clock_rate = core.frequency() as u32;
    let frame_cycles = core.frame_cycles() as u32;
    f64::from(clock_rate) / (desired_frame_rate * f64::from(frame_cycles))
}

/// `mCoreLoadFile`: unloads the current ROM, then opens `path` and hands it to the core.
///
/// The `mDirectorySetOpenPath` branch is behind `ENABLE_DIRECTORIES` and is not part of this
/// build, so this is the `VFileOpen` arm.
pub fn load_file<C: Core + ?Sized>(core: &mut C, path: impl AsRef<Path>) -> bool {
    core.unload_rom();
    let Ok(mut file) = OsFile::open_read(path.as_ref()) else {
        return false;
    };
    if !core.is_rom(&mut file) {
        return false;
    }
    core.load_rom(Box::new(file))
}

/// `mCorePreloadVF`: copies the whole file into memory and loads that instead.
pub fn preload_vf<C: Core + ?Sized>(
    core: &mut C,
    mut vf: Box<dyn VFile>,
    mut callback: Option<&mut dyn FnMut(usize, usize)>,
) -> bool {
    let Ok(size) = vf.size() else {
        return false;
    };
    let size = size as usize;
    let mut memory = MemoryFile::new();
    let mut buffer = [0u8; 0x4000];
    let _ = vf.seek(SeekFrom::Start(0));
    let mut total = 0usize;
    loop {
        match vf.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                let _ = memory.write(&buffer[..read]);
                total += read;
                if let Some(callback) = callback.as_deref_mut() {
                    callback(total, size);
                }
            }
            Err(_) => return false,
        }
    }
    core.load_rom(Box::new(memory))
}

/// `mCorePreloadFile`.
pub fn preload_file<C: Core + ?Sized>(
    core: &mut C,
    path: impl AsRef<Path>,
    callback: Option<&mut dyn FnMut(usize, usize)>,
) -> bool {
    let Ok(mut file) = OsFile::open_read(path.as_ref()) else {
        return false;
    };
    if !core.is_rom(&mut file) {
        return false;
    }
    preload_vf(core, Box::new(file), callback)
}

/// `mCoreLoadSaveFile`: opens (creating if needed) and hands the file to the core.
pub fn load_save_file<C: Core + ?Sized>(
    core: &mut C,
    path: impl AsRef<Path>,
    temporary: bool,
) -> bool {
    let Ok(file) = OsFile::open_rw_create(path.as_ref()) else {
        return false;
    };
    if temporary {
        core.load_temporary_save(Box::new(file))
    } else {
        core.load_save(Box::new(file))
    }
}

/// `mCoreTakeScreenshotVF`.
///
/// The C body is entirely inside `#ifdef USE_PNG`; the oracle build (like the `serialize`
/// port) leaves `USE_PNG` undefined, so the function reports failure and leaves `vf`
/// untouched. This is the C `#else` arm, not a placeholder: enabling PNG states requires the
/// `png-io` unit, which is outside this port.
pub fn take_screenshot_vf<C: Core + ?Sized>(_core: &mut C, _vf: &mut dyn VFile) -> bool {
    false
}

/// Adapts a [`Core`] to the [`CoreState`] boundary used by the `serialize` crate.
struct CoreStateAdapter<'a, C: Core + ?Sized>(&'a mut C);

impl<C: Core + ?Sized> CoreState for CoreStateAdapter<'_, C> {
    fn state_size(&self) -> usize {
        self.0.state_size()
    }

    fn save_state(&mut self, state: &mut [u8]) {
        self.0.save_state(state);
    }

    fn load_state(&mut self, state: &[u8]) -> bool {
        self.0.load_state(state)
    }

    fn save_extra_state(&mut self, extdata: &mut StateExtdata) {
        self.0.save_extra_state(extdata);
    }

    fn load_extra_state(&mut self, extdata: &StateExtdata) {
        self.0.load_extra_state(extdata);
    }
}

/// `mCoreSaveStateNamed`.
pub fn save_state_named<C: Core + ?Sized>(core: &mut C, vf: &mut dyn VFile, flags: u32) -> bool {
    serialize::save_state_named(&mut CoreStateAdapter(core), vf, flags)
}

/// `mCoreLoadStateNamed`.
pub fn load_state_named<C: Core + ?Sized>(core: &mut C, vf: &mut dyn VFile, flags: u32) -> bool {
    serialize::load_state_named(&mut CoreStateAdapter(core), vf, flags)
}

/// A `std::fs::File` viewed as a `VFile`.
///
/// `mgba-util`'s `DiskFile` opens read/write and truncates on create; the C core opens ROMs
/// read-only and save files without truncating, so the helpers here use this adapter.
pub(crate) struct OsFile(std::fs::File);

impl OsFile {
    pub(crate) fn open_read(path: &Path) -> io::Result<Self> {
        std::fs::OpenOptions::new().read(true).open(path).map(Self)
    }

    fn open_rw_create(path: &Path) -> io::Result<Self> {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map(Self)
    }
}

impl VFile for OsFile {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }

    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0.write(buffer)
    }

    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.0.seek(position)
    }

    fn size(&self) -> io::Result<u64> {
        Ok(self.0.metadata()?.len())
    }

    fn truncate(&mut self, size: u64) -> io::Result<()> {
        self.0.set_len(size)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.0.sync_all()
    }
}
