//! The emulator side of the script bridge.
//!
//! `scripting.c` talks to a `struct mCore` through function pointers, and to
//! debugger peripherals through `mDebuggerPlatform`. This crate replaces those
//! with [`ScriptCore`], implemented by the host. Every method takes `&self` so
//! implementations can use interior mutability; that also lets a core invoke a
//! script callback from inside `run_frame` without the adapter holding a borrow.

use std::rc::Rc;

/// `enum mPlatform`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum Platform {
    /// `mPLATFORM_NONE`.
    #[default]
    None = -1,
    /// `mPLATFORM_GBA`.
    Gba = 0,
    /// `mPLATFORM_GB`.
    Gb = 1,
}

impl Platform {
    /// Converts an `mPLATFORM_*` value.
    #[must_use]
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            -1 => Some(Self::None),
            0 => Some(Self::Gba),
            1 => Some(Self::Gb),
            _ => None,
        }
    }
}

/// `struct mGameInfo`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameInfo {
    /// Internal title, equivalent to the NUL-terminated C string in `mGameInfo::title`.
    pub title: String,
    /// Product code, equivalent to `mGameInfo::code`.
    pub code: String,
}

/// `enum mCoreChecksumType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum ChecksumType {
    /// `mCHECKSUM_CRC32`.
    Crc32 = 0,
    /// `mCHECKSUM_MD5`.
    Md5 = 1,
    /// `mCHECKSUM_SHA1`.
    Sha1 = 2,
}

impl ChecksumType {
    /// Converts an `mCHECKSUM_*` value.
    #[must_use]
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Crc32),
            1 => Some(Self::Md5),
            2 => Some(Self::Sha1),
            _ => None,
        }
    }
}

/// A checksum returned by [`ScriptCore::checksum`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checksum {
    /// CRC-32. `scripting.c` stores this big-endian before handing it to Lua.
    Crc32(u32),
    /// MD5 digest.
    Md5([u8; 16]),
    /// SHA-1 digest.
    Sha1([u8; 20]),
}

impl Checksum {
    /// The bytes exposed to Lua, matching `_mScriptCoreChecksum`.
    #[must_use]
    pub fn to_bytes(self) -> Vec<u8> {
        match self {
            Self::Crc32(crc) => crc.to_be_bytes().to_vec(),
            Self::Md5(digest) => digest.to_vec(),
            Self::Sha1(digest) => digest.to_vec(),
        }
    }
}

/// `SAVESTATE_*` flags from `mgba/core/serialize.h`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SavestateFlags(pub u32);

impl SavestateFlags {
    /// `SAVESTATE_SCREENSHOT`.
    pub const SCREENSHOT: Self = Self(1);
    /// `SAVESTATE_SAVEDATA`.
    pub const SAVEDATA: Self = Self(2);
    /// `SAVESTATE_CHEATS`.
    pub const CHEATS: Self = Self(4);
    /// `SAVESTATE_RTC`.
    pub const RTC: Self = Self(8);
    /// `SAVESTATE_METADATA`.
    pub const METADATA: Self = Self(16);
    /// `SAVESTATE_ALL`.
    pub const ALL: Self = Self(31);

    /// Default flags for loading, `SAVESTATE_ALL & ~SAVESTATE_SAVEDATA`.
    pub const LOAD_DEFAULT: Self = Self(Self::ALL.0 & !Self::SAVEDATA.0);

    /// Returns true if every flag in `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for SavestateFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitAnd for SavestateFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

impl std::ops::Not for SavestateFlags {
    type Output = Self;

    fn not(self) -> Self {
        Self(!self.0)
    }
}

impl From<u32> for SavestateFlags {
    fn from(value: u32) -> Self {
        Self(value)
    }
}

impl From<SavestateFlags> for u32 {
    fn from(value: SavestateFlags) -> Self {
        value.0
    }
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
}

impl From<u32> for MemoryBlockFlags {
    fn from(value: u32) -> Self {
        Self(value)
    }
}

/// `struct mCoreMemoryBlock`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryBlock {
    /// `id`.
    pub id: usize,
    /// `internalName`, used as the key of `emu.memory`.
    pub internal_name: String,
    /// `shortName`, returned by `MemoryDomain:name()`.
    pub short_name: String,
    /// `longName`.
    pub long_name: String,
    /// `start`.
    pub start: u32,
    /// `end`, one past the last byte.
    pub end: u32,
    /// `size`.
    pub size: u32,
    /// `flags`.
    pub flags: MemoryBlockFlags,
    /// `maxSegment`.
    pub max_segment: u16,
    /// `segmentStart`.
    pub segment_start: u32,
}

impl MemoryBlock {
    /// True for the virtual "all memory" block `scripting.c` skips.
    ///
    /// The C code compares flags for equality with `mCORE_MEMORY_VIRTUAL`
    /// rather than testing the bit, so this mirrors that.
    #[must_use]
    pub const fn is_virtual(&self) -> bool {
        self.flags.0 == MemoryBlockFlags::VIRTUAL.0
    }

    /// Translates a script-visible address into a `(raw address, segment)` pair.
    ///
    /// This is the `CALCULATE_SEGMENT_INFO`/`CALCULATE_SEGMENT_ADDRESS` pair
    /// from `scripting.c`. A block with a zero-sized segment space cannot be
    /// translated; the C returns undefined values there, while this returns
    /// `None`.
    #[must_use]
    pub fn translate(&self, address: u32) -> Option<(u32, i32)> {
        let mut segment_size = self.end.wrapping_sub(self.start);
        let segment_start = self.segment_start.wrapping_sub(self.start);
        if self.segment_start != 0 {
            segment_size = segment_size.wrapping_sub(segment_start);
        }
        if segment_size == 0 {
            return None;
        }
        let mut segment_address = address % segment_size;
        let segment = address / segment_size;
        segment_address = segment_address.wrapping_add(self.start);
        if self.segment_start != 0 && segment != 0 {
            segment_address = segment_address.wrapping_add(segment_start);
        }
        Some((segment_address, segment as i32))
    }
}

/// `enum mWatchpointType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum WatchpointType {
    /// `WATCHPOINT_WRITE`.
    #[default]
    Write = 1,
    /// `WATCHPOINT_READ`.
    Read = 2,
    /// `WATCHPOINT_RW`.
    ReadWrite = 3,
    /// `WATCHPOINT_CHANGE`.
    Change = 4,
    /// `WATCHPOINT_WRITE_CHANGE`.
    WriteChange = 5,
}

impl WatchpointType {
    /// Converts a `WATCHPOINT_*` value.
    #[must_use]
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::Write),
            2 => Some(Self::Read),
            3 => Some(Self::ReadWrite),
            4 => Some(Self::Change),
            5 => Some(Self::WriteChange),
            _ => None,
        }
    }
}

/// `enum mBreakpointType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum BreakpointType {
    /// `BREAKPOINT_HARDWARE`.
    #[default]
    Hardware = 0,
    /// `BREAKPOINT_SOFTWARE`.
    Software = 1,
}

/// `struct mBreakpoint`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Breakpoint {
    /// Address.
    pub address: u32,
    /// Segment, or `-1`.
    pub segment: i32,
    /// Breakpoint type.
    pub breakpoint_type: BreakpointType,
}

/// `struct mWatchpoint`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watchpoint {
    /// First address watched.
    pub min_address: u32,
    /// One past the last address watched.
    pub max_address: u32,
    /// Segment, or `-1`.
    pub segment: i32,
    /// What access triggers the watchpoint.
    pub watch_type: WatchpointType,
}

/// `enum mDebuggerEntryReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum DebuggerEntryReason {
    /// `DEBUGGER_ENTER_MANUAL`.
    Manual = 0,
    /// `DEBUGGER_ENTER_ATTACHED`.
    Attached = 1,
    /// `DEBUGGER_ENTER_BREAKPOINT`.
    Breakpoint = 2,
    /// `DEBUGGER_ENTER_WATCHPOINT`.
    Watchpoint = 3,
    /// `DEBUGGER_ENTER_STACK`.
    StackTrace = 4,
}

/// Payload of [`DebuggerEntryInfo`], the `type` union in C.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebuggerEntryKind {
    /// A watchpoint was hit.
    Watchpoint {
        /// Value before the access.
        old_value: u32,
        /// Value after the access.
        new_value: u32,
        /// Configured watchpoint type.
        watch_type: WatchpointType,
        /// Actual access that triggered it.
        access_type: WatchpointType,
    },
    /// A breakpoint was hit.
    Breakpoint {
        /// Opcode at the breakpoint.
        opcode: u32,
        /// Breakpoint type.
        breakpoint_type: BreakpointType,
    },
    /// A stack trace entry (not exposed to scripts).
    StackTrace,
    /// No payload.
    None,
}

/// `struct mDebuggerEntryInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DebuggerEntryInfo {
    /// Address of the access or instruction.
    pub address: u32,
    /// Segment, or `-1`.
    pub segment: i32,
    /// Access width, or `0`.
    pub width: i32,
    /// The debugger breakpoint id.
    pub point_id: i64,
    /// Union payload.
    pub kind: DebuggerEntryKind,
}

impl DebuggerEntryInfo {
    /// Builds a watchpoint hit, as a debugger platform would.
    #[must_use]
    pub fn watchpoint(
        point_id: i64,
        address: u32,
        segment: i32,
        width: i32,
        old_value: u32,
        new_value: u32,
        access_type: WatchpointType,
    ) -> Self {
        Self {
            address,
            segment,
            width,
            point_id,
            kind: DebuggerEntryKind::Watchpoint {
                old_value,
                new_value,
                watch_type: access_type,
                access_type,
            },
        }
    }
}

/// A core callback, mirroring `struct mCoreCallbacks` as used by `scripting.c`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CoreEvent {
    /// A video frame finished: `frame`.
    Frame,
    /// The core crashed: `crashed`.
    Crashed,
    /// The core went to sleep: `sleep`.
    Sleep,
    /// The core shut down: `stop`.
    Stop,
    /// Keys were read: `keysRead`.
    KeysRead,
    /// Save data was updated: `savedataUpdated`.
    SavedataUpdated,
    /// An in-game alarm fired: `alarm`.
    Alarm,
    /// The memory block list changed: `memoryBlocksChanged`.
    MemoryBlocksChanged,
    /// The rumble state changed: `rumble`.
    Rumble(f32),
}

impl CoreEvent {
    /// The Lua callback name `scripting.c` triggers for this event.
    #[must_use]
    pub const fn callback_name(self) -> &'static str {
        match self {
            Self::Frame => "frame",
            Self::Crashed => "crashed",
            Self::Sleep => "sleep",
            Self::Stop => "stop",
            Self::KeysRead => "keysRead",
            Self::SavedataUpdated => "savedataUpdated",
            Self::Alarm => "alarm",
            Self::MemoryBlocksChanged => "memoryBlocksChanged",
            Self::Rumble(_) => "rumble",
        }
    }
}

/// Receives [`CoreEvent`]s from a core, normally installed by
/// [`crate::ScriptContext::attach_core`].
pub type CoreEventHandler = Rc<dyn Fn(CoreEvent)>;

/// The emulator services `scripting.c` needs.
///
/// The defaults are the "not available" behaviour of the corresponding C
/// function pointers: reads return zero, state operations fail and screenshots
/// are ignored.
pub trait ScriptCore {
    /// `platform`.
    fn platform(&self) -> Platform {
        Platform::None
    }
    /// `frameCounter`.
    fn frame_counter(&self) -> u32 {
        0
    }
    /// `frameCycles`.
    fn frame_cycles(&self) -> i32 {
        0
    }
    /// `frequency`.
    fn frequency(&self) -> i32 {
        0
    }
    /// `getGameInfo`.
    fn game_info(&self) -> GameInfo {
        GameInfo::default()
    }
    /// `romSize`.
    fn rom_size(&self) -> i64 {
        0
    }
    /// `checksum`.
    fn checksum(&self, _checksum: ChecksumType) -> Option<Checksum> {
        None
    }

    /// `loadFile`.
    fn load_file(&self, _path: &str) -> bool {
        false
    }
    /// `autoloadSave`.
    fn autoload_save(&self) -> bool {
        false
    }
    /// `loadSaveFile`.
    fn load_save_file(&self, _path: &str, _temporary: bool) -> bool {
        false
    }

    /// `reset`.
    fn reset(&self) {}
    /// `runFrame`.
    fn run_frame(&self) {}
    /// `step`.
    fn step(&self) {}

    /// `setKeys`.
    fn set_keys(&self, _keys: u32) {}
    /// `addKeys`.
    fn add_keys(&self, _keys: u32) {}
    /// `clearKeys`.
    fn clear_keys(&self, _keys: u32) {}
    /// `getKeys`.
    fn get_keys(&self) -> u32 {
        0
    }

    /// `busRead8`.
    fn bus_read8(&self, _address: u32) -> u32 {
        0
    }
    /// `busRead16`.
    fn bus_read16(&self, _address: u32) -> u32 {
        0
    }
    /// `busRead32`.
    fn bus_read32(&self, _address: u32) -> u32 {
        0
    }
    /// `busWrite8`.
    fn bus_write8(&self, _address: u32, _value: u8) {}
    /// `busWrite16`.
    fn bus_write16(&self, _address: u32, _value: u16) {}
    /// `busWrite32`.
    fn bus_write32(&self, _address: u32, _value: u32) {}

    /// `readRegister`.
    fn read_register(&self, _name: &str) -> Option<i32> {
        None
    }
    /// `writeRegister`.
    fn write_register(&self, _name: &str, _value: i32) -> bool {
        false
    }

    /// `mCoreSaveStateNamed` into a buffer.
    fn save_state(&self, _flags: SavestateFlags) -> Option<Vec<u8>> {
        None
    }
    /// `mCoreLoadStateNamed` from a buffer.
    fn load_state(&self, _data: &[u8], _flags: SavestateFlags) -> bool {
        false
    }
    /// `saveStateSlot`.
    fn save_state_slot(&self, _slot: i32, _flags: SavestateFlags) -> bool {
        false
    }
    /// `loadStateSlot`.
    fn load_state_slot(&self, _slot: i32, _flags: SavestateFlags) -> bool {
        false
    }
    /// `saveStateFile`.
    fn save_state_file(&self, _path: &str, _flags: SavestateFlags) -> bool {
        false
    }
    /// `loadStateFile`.
    fn load_state_file(&self, _path: &str, _flags: SavestateFlags) -> bool {
        false
    }

    /// `mCoreTakeScreenshot`/`mCoreTakeScreenshotVF`.
    fn take_screenshot(&self, _path: Option<&str>) {}

    /// `currentVideoSize`.
    fn video_size(&self) -> (u32, u32) {
        (0, 0)
    }
    /// `getPixels`.
    fn pixels(&self) -> Option<&[u8]> {
        None
    }
    /// Pixel format of [`ScriptCore::pixels`], exposed by `screenshotToImage`.
    fn pixel_format(&self) -> PixelFormat {
        PixelFormat::Xbgr8
    }

    /// `listMemoryBlocks`.
    fn list_memory_blocks(&self) -> Vec<MemoryBlock> {
        Vec::new()
    }
    /// `rawRead8`.
    fn raw_read8(&self, _address: u32, _segment: i32) -> u32 {
        0
    }
    /// `rawRead16`.
    fn raw_read16(&self, _address: u32, _segment: i32) -> u32 {
        0
    }
    /// `rawRead32`.
    fn raw_read32(&self, _address: u32, _segment: i32) -> u32 {
        0
    }
    /// `rawWrite8`.
    fn raw_write8(&self, _address: u32, _segment: i32, _value: u8) {}
    /// `rawWrite16`.
    fn raw_write16(&self, _address: u32, _segment: i32, _value: u16) {}
    /// `rawWrite32`.
    fn raw_write32(&self, _address: u32, _segment: i32, _value: u32) {}

    /// Whether debugger breakpoints/watchpoints are available.
    fn debugger_attached(&self) -> bool {
        true
    }
    /// `mTimingGlobalTime`.
    fn current_cycle(&self) -> u64 {
        0
    }
    /// Installs a breakpoint and returns its debugger id.
    fn set_breakpoint(&self, _breakpoint: Breakpoint) -> Option<i64> {
        None
    }
    /// Installs a watchpoint and returns its debugger id.
    fn set_watchpoint(&self, _watchpoint: Watchpoint) -> Option<i64> {
        None
    }
    /// Clears a breakpoint or watchpoint by debugger id.
    fn clear_breakpoint(&self, _id: i64) -> bool {
        false
    }

    /// Installs the sink for [`CoreEvent`]s. The context uses this to map core
    /// callbacks onto Lua callbacks.
    fn set_core_event_handler(&self, _handler: Option<CoreEventHandler>) {}
}

/// Pixel formats the core can report for `screenshotToImage`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum PixelFormat {
    /// `mCOLOR_XBGR8`.
    #[default]
    Xbgr8 = 0,
    /// `mCOLOR_RGB565`.
    Rgb565 = 1,
    /// `mCOLOR_BGR5`.
    Bgr5 = 2,
}

impl PixelFormat {
    /// The `mCOLOR_*` value, as an integer.
    #[must_use]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }
}
