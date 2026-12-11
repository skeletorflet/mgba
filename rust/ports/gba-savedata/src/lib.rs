#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA savedata unit (`src/gba/savedata.c`).
//!
//! [`SaveData`] keeps the command state machine, the flash bank latch, the EEPROM bit counters
//! and the dirty/timing bookkeeping of the C original. Everything that belongs to the rest of
//! the machine is behind [`SaveHost`]: the save medium bytes (the C `VFile` mapping and the
//! `savedata->data` pointer), the timing scheduler (`savedata->dust`), the
//! `memoryBlocksChanged` callback and the final sync hook.
//!
//! The save medium is addressed by absolute byte offset. The C code keeps a `currentBank`
//! pointer into the mapping; [`SaveData`] keeps the equivalent offset
//! ([`SaveData::bank_offset`]) and asks the host for bytes, so no backing allocation can be
//! invalidated by a bank switch or by growing the file.
//!
//! The port covers initialization, type forcing, Flash 64K/128K commands (erase, program, ID,
//! bank switch), EEPROM 512B/8K read and write handshakes, the 512B-to-8K promotion, dirty
//! tracking and the serialized savedata state. The `VFile` mask/unmask and clone/load helpers
//! (`GBASavedataMask`/`Unmask`/`Clone`/`Load`) are deployment plumbing rather than savedata
//! state; they stay behind [`SaveHost::save_sync`] and the host's own file API.
//!
//! The RTC save-file snapshot (`GBASavedataRTCWrite`/`RTCRead`) reads cartridge RTC state and
//! converts BCD through the local timezone, so it is host state too: [`SaveHost::savedata_synced`]
//! is called at the same point as the C RTC write. `savedata.c` never touches the IO register
//! file or the IRQ controller, so [`SaveHost`] exposes neither.
//!
//! Timing follows the C code exactly: a Flash program schedules 650 cycles, a chip/sector erase
//! 30000 cycles and an EEPROM bit write 115000 cycles, always descheduling the previous
//! settling event first.

/// Size of an SRAM save (`GBA_SIZE_SRAM`).
pub const GBA_SIZE_SRAM: usize = 0x8000;
/// Size of a 512 KiB SRAM save (`GBA_SIZE_SRAM512`).
pub const GBA_SIZE_SRAM512: usize = 0x1_0000;
/// Size of a 512 KiB Flash save (`GBA_SIZE_FLASH512`).
pub const GBA_SIZE_FLASH512: usize = 0x1_0000;
/// Size of a 1 MiB Flash save (`GBA_SIZE_FLASH1M`).
pub const GBA_SIZE_FLASH1M: usize = 0x2_0000;
/// Size of an 8 KiB EEPROM save (`GBA_SIZE_EEPROM`).
pub const GBA_SIZE_EEPROM: usize = 0x2000;
/// Size of a 512 B EEPROM save (`GBA_SIZE_EEPROM512`).
pub const GBA_SIZE_EEPROM512: usize = 0x200;

/// Flash program delay (`FLASH_PROGRAM_CYCLES`).
pub const FLASH_PROGRAM_CYCLES: i32 = 650;
/// Flash chip/sector erase delay (`FLASH_ERASE_CYCLES`).
pub const FLASH_ERASE_CYCLES: i32 = 30_000;
/// EEPROM bit-write settling delay (`EEPROM_SETTLE_CYCLES`).
pub const EEPROM_SETTLE_CYCLES: i32 = 115_000;

/// Dirty bit: new data was written (`mSAVEDATA_DIRT_NEW`).
pub const SAVEDATA_DIRT_NEW: i32 = 1;
/// Dirty bit: data has been seen (`mSAVEDATA_DIRT_SEEN`).
pub const SAVEDATA_DIRT_SEEN: i32 = 2;
/// Frames between a write and the clean-up sync (`mSAVEDATA_CLEANUP_THRESHOLD`).
pub const SAVEDATA_CLEANUP_THRESHOLD: u32 = 15;

/// Flash command byte (`FLASH_COMMAND_START`).
pub const FLASH_COMMAND_START: u8 = 0xAA;
/// Flash command byte (`FLASH_COMMAND_CONTINUE`).
pub const FLASH_COMMAND_CONTINUE: u8 = 0x55;
/// Flash command byte (`FLASH_COMMAND_ERASE_CHIP`).
pub const FLASH_COMMAND_ERASE_CHIP: u8 = 0x10;
/// Flash command byte (`FLASH_COMMAND_ERASE_SECTOR`).
pub const FLASH_COMMAND_ERASE_SECTOR: u8 = 0x30;
/// No pending Flash command (`FLASH_COMMAND_NONE`, also `EEPROM_COMMAND_NULL`).
pub const FLASH_COMMAND_NONE: u8 = 0x00;
/// Flash erase command (`FLASH_COMMAND_ERASE`).
pub const FLASH_COMMAND_ERASE: u8 = 0x80;
/// Flash ID command (`FLASH_COMMAND_ID`).
pub const FLASH_COMMAND_ID: u8 = 0x90;
/// Flash program command (`FLASH_COMMAND_PROGRAM`).
pub const FLASH_COMMAND_PROGRAM: u8 = 0xA0;
/// Flash bank-switch command (`FLASH_COMMAND_SWITCH_BANK`).
pub const FLASH_COMMAND_SWITCH_BANK: u8 = 0xB0;
/// Flash terminate command (`FLASH_COMMAND_TERMINATE`).
pub const FLASH_COMMAND_TERMINATE: u8 = 0xF0;

/// No EEPROM header bits yet (`EEPROM_COMMAND_NULL`).
pub const EEPROM_COMMAND_NULL: u8 = 0;
/// EEPROM header bit one (`EEPROM_COMMAND_PENDING`).
pub const EEPROM_COMMAND_PENDING: u8 = 1;
/// EEPROM write command (`EEPROM_COMMAND_WRITE`).
pub const EEPROM_COMMAND_WRITE: u8 = 2;
/// EEPROM read command, address phase (`EEPROM_COMMAND_READ_PENDING`).
pub const EEPROM_COMMAND_READ_PENDING: u8 = 3;
/// EEPROM read command, data phase (`EEPROM_COMMAND_READ`).
pub const EEPROM_COMMAND_READ: u8 = 4;

/// High command address (`FLASH_BASE_HI`).
pub const FLASH_BASE_HI: u16 = 0x5555;
/// Low command address (`FLASH_BASE_LO`).
pub const FLASH_BASE_LO: u16 = 0x2AAA;

/// Panasonic 512 KiB Flash ID (`FLASH_PANASONIC_MN63F805MNP`).
pub const FLASH_PANASONIC_MN63F805MNP: u16 = 0x1B32;
/// Sanyo 1 MiB Flash ID (`FLASH_SANYO_LE26FV10N1TS`).
pub const FLASH_SANYO_LE26FV10N1TS: u16 = 0x1362;
/// Atmel 512 KiB Flash ID (`FLASH_ATMEL_AT29LV512`).
pub const FLASH_ATMEL_AT29LV512: u16 = 0x3D1F;
/// Macronix 1 MiB Flash ID (`FLASH_MACRONIX_MX29L010`).
pub const FLASH_MACRONIX_MX29L010: u16 = 0x09C2;
/// SST 512 KiB Flash ID (`FLASH_SST_39LVF512`).
pub const FLASH_SST_39LVF512: u16 = 0xD4BF;

/// Save hardware type (`enum GBASavedataType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SavedataType {
    /// No type detected yet (`GBA_SAVEDATA_AUTODETECT`).
    #[default]
    AutoDetect,
    /// Save hardware explicitly disabled (`GBA_SAVEDATA_FORCE_NONE`).
    ForceNone,
    /// 32 KiB SRAM (`GBA_SAVEDATA_SRAM`).
    Sram,
    /// 64 KiB Flash (`GBA_SAVEDATA_FLASH512`).
    Flash512,
    /// 128 KiB Flash (`GBA_SAVEDATA_FLASH1M`).
    Flash1m,
    /// 8 KiB EEPROM (`GBA_SAVEDATA_EEPROM`).
    Eeprom,
    /// 512 B EEPROM (`GBA_SAVEDATA_EEPROM512`).
    Eeprom512,
    /// 64 KiB SRAM (`GBA_SAVEDATA_SRAM512`).
    Sram512,
}

impl SavedataType {
    /// Converts the C enum value (auto-detect is `-1`).
    #[must_use]
    pub const fn from_raw(value: i32) -> Self {
        match value {
            -1 => Self::AutoDetect,
            0 => Self::ForceNone,
            1 => Self::Sram,
            2 => Self::Flash512,
            3 => Self::Flash1m,
            4 => Self::Eeprom,
            5 => Self::Eeprom512,
            6 => Self::Sram512,
            _ => Self::AutoDetect,
        }
    }

    /// The C enum value.
    #[must_use]
    pub const fn raw(self) -> i32 {
        match self {
            Self::AutoDetect => -1,
            Self::ForceNone => 0,
            Self::Sram => 1,
            Self::Flash512 => 2,
            Self::Flash1m => 3,
            Self::Eeprom => 4,
            Self::Eeprom512 => 5,
            Self::Sram512 => 6,
        }
    }

    /// Whether this is one of the Flash variants.
    #[must_use]
    pub const fn is_flash(self) -> bool {
        matches!(self, Self::Flash512 | Self::Flash1m)
    }

    /// Whether this is one of the EEPROM variants.
    #[must_use]
    pub const fn is_eeprom(self) -> bool {
        matches!(self, Self::Eeprom | Self::Eeprom512)
    }

    /// The fixed save size of a concrete type; `None` for auto-detect and force-none.
    #[must_use]
    pub const fn capacity(self) -> Option<usize> {
        match self {
            Self::Sram => Some(GBA_SIZE_SRAM),
            Self::Sram512 => Some(GBA_SIZE_SRAM512),
            Self::Flash512 => Some(GBA_SIZE_FLASH512),
            Self::Flash1m => Some(GBA_SIZE_FLASH1M),
            Self::Eeprom => Some(GBA_SIZE_EEPROM),
            Self::Eeprom512 => Some(GBA_SIZE_EEPROM512),
            Self::AutoDetect | Self::ForceNone => None,
        }
    }
}

/// Flash state machine (`enum FlashStateMachine`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlashState {
    /// Waiting for `0xAA` at `0x5555` (`FLASH_STATE_RAW`).
    #[default]
    Raw,
    /// Saw `0xAA`; waiting for `0x55` at `0x2AAA` (`FLASH_STATE_START`).
    Start,
    /// Saw the unlock sequence; the next write is a command (`FLASH_STATE_CONTINUE`).
    Continue,
}

impl FlashState {
    /// The C enum value.
    #[must_use]
    pub const fn raw(self) -> u8 {
        match self {
            Self::Raw => 0,
            Self::Start => 1,
            Self::Continue => 2,
        }
    }
}

/// The machine the savedata unit runs on.
///
/// `save_*` methods model the mapped save medium (`savedata->data`/`savedata->vf`). The unit
/// accesses it by absolute offset relative to the start of the medium. `dust_*` models the
/// `settling` event that the C code installs in `struct mTiming`; the host owns the event list,
/// the unit only asks whether it is still armed and with what absolute deadline.
pub trait SaveHost {
    /// Size of the save medium in bytes (`VFile::size`).
    fn save_len(&self) -> usize;
    /// Reads one byte from the save medium.
    fn read_save(&self, offset: usize) -> u8;
    /// Writes one byte to the save medium.
    fn write_save(&mut self, offset: usize, value: u8);
    /// Fills `len` bytes of the save medium with `value`.
    fn fill_save(&mut self, offset: usize, len: usize, value: u8);
    /// Grows the save medium to `size`, zero-filling as `VFile::truncate` does.
    fn resize_save(&mut self, size: usize);
    /// Flushes the first `len` bytes (`VFile::sync`); returns whether the write took.
    fn save_sync(&mut self, offset: usize, len: usize) -> bool;
    /// Whether the medium is mapped writable (`mapMode & MAP_WRITE`).
    fn save_writeable(&self) -> bool;

    /// The current scheduler clock (`mTimingCurrentTime`).
    fn current_time(&self) -> i32;
    /// Whether the settling event is currently armed (`mTimingIsScheduled`).
    fn dust_scheduled(&self) -> bool;
    /// Arms the settling event `delay` cycles from now (`mTimingSchedule`).
    fn schedule_dust(&mut self, delay: i32);
    /// Disarms the settling event (`mTimingDeschedule`).
    fn deschedule_dust(&mut self);
    /// The armed event's absolute deadline in scheduler cycles.
    fn dust_when(&self) -> i32;

    /// Invokes the `memoryBlocksChanged` core callback.
    fn memory_blocks_changed(&mut self);

    /// Called after a successful clean-up sync, mirroring the `GBASavedataRTCWrite` call in
    /// `GBASavedataClean`. Hosts without an RTC can keep the default.
    fn savedata_synced(&mut self) {}
}

/// The savedata-owned portion of a savestate, matching `GBASerializedState::savedata`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Savestate {
    /// Save hardware type.
    pub savedata_type: SavedataType,
    /// Pending command byte.
    pub command: u8,
    /// Flash state machine.
    pub flash_state: FlashState,
    /// Bit 4 of the serialized flags: the current bank is the upper 64 KiB.
    pub flash_bank: bool,
    /// EEPROM read bits left.
    pub read_bits_remaining: i8,
    /// EEPROM read byte address accumulator.
    pub read_address: u32,
    /// EEPROM write byte address accumulator.
    pub write_address: u32,
    /// Flash sector that is settling.
    pub settling: u16,
    /// Remaining cycles until the settling event fires, when one is armed.
    pub settling_dust: Option<u32>,
}

/// The GBA savedata unit (`struct GBASavedata` without the embedded event and file objects).
#[derive(Clone, Debug)]
pub struct SaveData {
    savedata_type: SavedataType,
    command: u8,
    flash_state: FlashState,
    read_bits_remaining: i8,
    read_address: u32,
    write_address: u32,
    bank_offset: usize,
    settling: u16,
    dirty: i32,
    dirt_age: u32,
    mapped: bool,
    file_present: bool,
}

impl Default for SaveData {
    fn default() -> Self {
        Self::new()
    }
}

impl SaveData {
    /// Creates the state `GBASavedataInit` leaves behind with a save file attached.
    #[must_use]
    pub fn new() -> Self {
        Self {
            savedata_type: SavedataType::AutoDetect,
            command: EEPROM_COMMAND_NULL,
            flash_state: FlashState::Raw,
            read_bits_remaining: 0,
            read_address: 0,
            write_address: 0,
            bank_offset: 0,
            settling: 0,
            dirty: 0,
            dirt_age: 0,
            mapped: false,
            file_present: true,
        }
    }

    /// Save hardware type.
    #[must_use]
    pub const fn savedata_type(&self) -> SavedataType {
        self.savedata_type
    }

    /// Pending command byte (`savedata->command`).
    #[must_use]
    pub const fn command(&self) -> u8 {
        self.command
    }

    /// Flash state machine.
    #[must_use]
    pub const fn flash_state(&self) -> FlashState {
        self.flash_state
    }

    /// EEPROM read bits left.
    #[must_use]
    pub const fn read_bits_remaining(&self) -> i8 {
        self.read_bits_remaining
    }

    /// EEPROM read address accumulator.
    #[must_use]
    pub const fn read_address(&self) -> u32 {
        self.read_address
    }

    /// EEPROM write address accumulator.
    #[must_use]
    pub const fn write_address(&self) -> u32 {
        self.write_address
    }

    /// Byte offset of the active Flash bank into the save medium.
    #[must_use]
    pub const fn bank_offset(&self) -> usize {
        self.bank_offset
    }

    /// Flash sector that is settling (`savedata->settling`).
    #[must_use]
    pub const fn settling(&self) -> u16 {
        self.settling
    }

    /// Dirty bits (`savedata->dirty`).
    #[must_use]
    pub const fn dirty(&self) -> i32 {
        self.dirty
    }

    /// Frame at which the save last became dirty (`savedata->dirtAge`).
    #[must_use]
    pub const fn dirt_age(&self) -> u32 {
        self.dirt_age
    }

    /// Whether the save medium is currently mapped.
    #[must_use]
    pub const fn is_mapped(&self) -> bool {
        self.mapped
    }

    /// Marks the save dirty, as `memory.c` does for direct SRAM stores.
    pub fn mark_dirty(&mut self) {
        self.dirty |= SAVEDATA_DIRT_NEW;
    }

    /// `GBASavedataReset`: clears the command and the Flash unlock state.
    pub fn reset(&mut self) {
        self.command = EEPROM_COMMAND_NULL;
        self.flash_state = FlashState::Raw;
    }

    /// `GBASavedataDeinit`: unmaps the save and drops the type back to auto-detect.
    ///
    /// The host keeps the medium bytes, as the C `VFile` outlives the mapping.
    pub fn deinit(&mut self) {
        self.mapped = false;
        self.file_present = false;
        self.savedata_type = SavedataType::AutoDetect;
    }

    /// `GBASavedataSize`: the fixed type size, the medium size for auto-detect, or zero.
    #[must_use]
    pub fn size<H: SaveHost + ?Sized>(&self, host: &H) -> usize {
        match self.savedata_type {
            SavedataType::AutoDetect if self.file_present => host.save_len(),
            SavedataType::AutoDetect | SavedataType::ForceNone => 0,
            savedata_type => savedata_type.capacity().unwrap_or(0),
        }
    }

    /// `GBASavedataForceType`: switches the save hardware type.
    pub fn force_type<H: SaveHost + ?Sized>(&mut self, host: &mut H, savedata_type: SavedataType) {
        if self.savedata_type == savedata_type {
            return;
        }
        if self.savedata_type != SavedataType::AutoDetect {
            let file_present = self.file_present;
            self.deinit();
            // GBASavedataInit(savedata, vf) reattaches the same file (which may be null) and
            // resets the state machine.
            self.file_present = file_present;
            self.command = EEPROM_COMMAND_NULL;
            self.flash_state = FlashState::Raw;
            self.dirty = 0;
            self.dirt_age = 0;
        }
        match savedata_type {
            SavedataType::Flash512 | SavedataType::Flash1m => {
                self.savedata_type = savedata_type;
                self.init_flash(host);
                return;
            }
            SavedataType::Eeprom | SavedataType::Eeprom512 => {
                self.savedata_type = savedata_type;
                self.init_eeprom(host);
                return;
            }
            SavedataType::Sram => {
                self.init_sram(host);
                return;
            }
            SavedataType::Sram512 => {
                self.init_sram512(host);
                return;
            }
            SavedataType::ForceNone => self.savedata_type = SavedataType::ForceNone,
            SavedataType::AutoDetect => {}
        }
        host.memory_blocks_changed();
    }

    /// `GBASavedataInitFlash`: maps 64/128 KiB of Flash and selects bank 0.
    pub fn init_flash<H: SaveHost + ?Sized>(&mut self, host: &mut H) {
        if self.savedata_type == SavedataType::AutoDetect {
            self.savedata_type = SavedataType::Flash512;
        }
        if !self.savedata_type.is_flash() {
            return;
        }
        let flash_size = if self.savedata_type == SavedataType::Flash1m {
            GBA_SIZE_FLASH1M
        } else {
            GBA_SIZE_FLASH512
        };
        let end = host.save_len();
        if end < flash_size {
            host.resize_save(flash_size);
        }
        self.bank_offset = 0;
        self.mapped = true;
        if end < GBA_SIZE_FLASH512 {
            host.fill_save(end, flash_size - end, 0xFF);
        }
        host.memory_blocks_changed();
    }

    /// `GBASavedataInitEEPROM`: maps 512 B or 8 KiB of EEPROM.
    pub fn init_eeprom<H: SaveHost + ?Sized>(&mut self, host: &mut H) {
        if self.savedata_type == SavedataType::AutoDetect {
            self.savedata_type = SavedataType::Eeprom512;
        } else if !self.savedata_type.is_eeprom() {
            return;
        }
        let eeprom_size = if self.savedata_type == SavedataType::Eeprom {
            GBA_SIZE_EEPROM
        } else {
            GBA_SIZE_EEPROM512
        };
        let end = host.save_len();
        if end < eeprom_size {
            host.resize_save(eeprom_size);
        }
        self.mapped = true;
        if end < GBA_SIZE_EEPROM512 {
            host.fill_save(end, GBA_SIZE_EEPROM512 - end, 0xFF);
        }
        host.memory_blocks_changed();
    }

    /// `GBASavedataInitSRAM`: maps 32 KiB of SRAM.
    pub fn init_sram<H: SaveHost + ?Sized>(&mut self, host: &mut H) {
        if self.savedata_type != SavedataType::AutoDetect {
            return;
        }
        self.savedata_type = SavedataType::Sram;
        let end = host.save_len();
        if end < GBA_SIZE_SRAM {
            host.resize_save(GBA_SIZE_SRAM);
        }
        self.mapped = true;
        if end < GBA_SIZE_SRAM {
            host.fill_save(end, GBA_SIZE_SRAM - end, 0xFF);
        }
        host.memory_blocks_changed();
    }

    /// `GBASavedataInitSRAM512`: maps 64 KiB of SRAM.
    pub fn init_sram512<H: SaveHost + ?Sized>(&mut self, host: &mut H) {
        if self.savedata_type != SavedataType::AutoDetect {
            return;
        }
        self.savedata_type = SavedataType::Sram512;
        let end = host.save_len();
        if end < GBA_SIZE_SRAM512 {
            host.resize_save(GBA_SIZE_SRAM512);
        }
        self.mapped = true;
        if end < GBA_SIZE_SRAM512 {
            host.fill_save(end, GBA_SIZE_SRAM512 - end, 0xFF);
        }
        host.memory_blocks_changed();
    }

    /// `GBASavedataReadFlash`: command ID, settling data# polling, or normal byte read.
    #[must_use]
    pub fn read_flash<H: SaveHost + ?Sized>(&self, host: &H, address: u16) -> u8 {
        if self.command == FLASH_COMMAND_ID {
            if self.savedata_type == SavedataType::Flash512 {
                if address < 2 {
                    return (FLASH_PANASONIC_MN63F805MNP >> (address * 8)) as u8;
                }
            } else if self.savedata_type == SavedataType::Flash1m && address < 2 {
                return (FLASH_SANYO_LE26FV10N1TS >> (address * 8)) as u8;
            }
        }
        let offset = self.bank_offset + usize::from(address);
        if host.dust_scheduled() && (address >> 12) == self.settling {
            return (host.read_save(offset) ^ 0x80) & 0x80;
        }
        host.read_save(offset)
    }

    /// `GBASavedataWriteFlash`: the Flash unlock state machine and commands.
    pub fn write_flash<H: SaveHost + ?Sized>(&mut self, host: &mut H, address: u16, value: u8) {
        match self.flash_state {
            FlashState::Raw => match self.command {
                FLASH_COMMAND_PROGRAM => {
                    self.dirty |= SAVEDATA_DIRT_NEW;
                    host.write_save(self.bank_offset + usize::from(address), value);
                    self.command = FLASH_COMMAND_NONE;
                    host.deschedule_dust();
                    host.schedule_dust(FLASH_PROGRAM_CYCLES);
                }
                FLASH_COMMAND_SWITCH_BANK => {
                    if address == 0 && value < 2 {
                        self.flash_switch_bank(host, i32::from(value));
                    }
                    self.command = FLASH_COMMAND_NONE;
                }
                _ => {
                    if address == FLASH_BASE_HI && value == FLASH_COMMAND_START {
                        self.flash_state = FlashState::Start;
                    }
                }
            },
            FlashState::Start => {
                if address == FLASH_BASE_LO && value == FLASH_COMMAND_CONTINUE {
                    self.flash_state = FlashState::Continue;
                } else {
                    self.flash_state = FlashState::Raw;
                }
            }
            FlashState::Continue => {
                self.flash_state = FlashState::Raw;
                if address == FLASH_BASE_HI {
                    match self.command {
                        FLASH_COMMAND_NONE => match value {
                            FLASH_COMMAND_ERASE
                            | FLASH_COMMAND_ID
                            | FLASH_COMMAND_PROGRAM
                            | FLASH_COMMAND_SWITCH_BANK => self.command = value,
                            _ => {}
                        },
                        FLASH_COMMAND_ERASE => {
                            if value == FLASH_COMMAND_ERASE_CHIP {
                                self.flash_erase(host);
                            }
                            self.command = FLASH_COMMAND_NONE;
                        }
                        FLASH_COMMAND_ID => {
                            if value == FLASH_COMMAND_TERMINATE {
                                self.command = FLASH_COMMAND_NONE;
                            }
                        }
                        _ => self.command = FLASH_COMMAND_NONE,
                    }
                } else if self.command == FLASH_COMMAND_ERASE && value == FLASH_COMMAND_ERASE_SECTOR
                {
                    self.flash_erase_sector(host, address);
                    self.command = FLASH_COMMAND_NONE;
                }
            }
        }
    }

    /// `GBASavedataWriteEEPROM`: header bits, address bits and write data bits.
    pub fn write_eeprom<H: SaveHost + ?Sized>(
        &mut self,
        host: &mut H,
        value: u16,
        write_size: u32,
    ) {
        match self.command {
            EEPROM_COMMAND_PENDING => {
                self.command <<= 1;
                self.command |= (value & 1) as u8;
                if self.command == EEPROM_COMMAND_WRITE {
                    self.write_address = 0;
                } else {
                    self.read_address = 0;
                }
            }
            EEPROM_COMMAND_WRITE => {
                if write_size > 65 {
                    self.write_address <<= 1;
                    self.write_address |= ((value & 1) as u32) << 6;
                } else if write_size == 1 {
                    self.command = EEPROM_COMMAND_NULL;
                } else if (self.write_address >> 3) < GBA_SIZE_EEPROM as u32 {
                    let byte = (self.write_address >> 3) as usize;
                    self.ensure_eeprom(host, byte);
                    let bit = 0x7 - (self.write_address & 0x7);
                    let mut current = host.read_save(byte);
                    current &= !(1 << bit);
                    current |= ((value & 1) as u8) << bit;
                    self.dirty |= SAVEDATA_DIRT_NEW;
                    host.write_save(byte, current);
                    host.deschedule_dust();
                    host.schedule_dust(EEPROM_SETTLE_CYCLES);
                    self.write_address += 1;
                }
            }
            EEPROM_COMMAND_READ_PENDING => {
                if write_size > 1 {
                    self.read_address <<= 1;
                    if value & 1 != 0 {
                        self.read_address |= 0x40;
                    }
                } else {
                    self.read_bits_remaining = 68;
                    self.command = EEPROM_COMMAND_READ;
                }
            }
            _ => self.command = (value & 1) as u8,
        }
    }

    /// `GBASavedataReadEEPROM`: the 4-bit dummy phase, then 64 data bits.
    #[must_use]
    pub fn read_eeprom<H: SaveHost + ?Sized>(&mut self, host: &mut H) -> u16 {
        if self.command != EEPROM_COMMAND_READ {
            return if host.dust_scheduled() { 0 } else { 1 };
        }
        self.read_bits_remaining = self.read_bits_remaining.wrapping_sub(1);
        if self.read_bits_remaining < 64 {
            // The C expression promotes the int8_t to int; the address adds it as uint32.
            let step = 63 - i32::from(self.read_bits_remaining);
            let address = self.read_address.wrapping_add(step as u32) >> 3;
            let address = address as usize;
            self.ensure_eeprom(host, address);
            if address >= GBA_SIZE_EEPROM {
                return 0xFF;
            }
            let data = host.read_save(address) >> (7 - (step & 0x7));
            if self.read_bits_remaining == 0 {
                self.command = EEPROM_COMMAND_NULL;
            }
            return u16::from(data & 1);
        }
        0
    }

    /// `GBASavedataClean`: the dirty/age state machine and the sync hook.
    pub fn clean<H: SaveHost + ?Sized>(&mut self, host: &mut H, frame_count: u32) {
        if !self.file_present {
            return;
        }
        if savedata_clean(&mut self.dirty, &mut self.dirt_age, frame_count) && host.save_writeable()
        {
            let size = self.size(host);
            if self.mapped && host.save_sync(0, size) {
                host.savedata_synced();
            }
        }
    }

    /// `GBASavedataSerialize`: captures the savedata state and the settling deadline.
    #[must_use]
    pub fn serialize<H: SaveHost + ?Sized>(&self, host: &H) -> Savestate {
        Savestate {
            savedata_type: self.savedata_type,
            command: self.command,
            flash_state: self.flash_state,
            flash_bank: self.bank_offset == GBA_SIZE_FLASH512,
            read_bits_remaining: self.read_bits_remaining,
            read_address: self.read_address,
            write_address: self.write_address,
            settling: self.settling,
            settling_dust: host
                .dust_scheduled()
                .then(|| host.dust_when().wrapping_sub(host.current_time()) as u32),
        }
    }

    /// `GBASavedataDeserialize`: restores the savedata state, forcing the save type and the
    /// Flash bank when the saved state requires it.
    pub fn deserialize<H: SaveHost + ?Sized>(&mut self, host: &mut H, state: &Savestate) {
        if self.savedata_type != state.savedata_type {
            self.force_type(host, state.savedata_type);
        }
        self.command = state.command;
        self.flash_state = state.flash_state;
        self.read_bits_remaining = state.read_bits_remaining;
        self.read_address = state.read_address;
        self.write_address = state.write_address;
        self.settling = state.settling;
        if self.savedata_type == SavedataType::Flash1m {
            self.flash_switch_bank(host, i32::from(state.flash_bank));
        }
        if let Some(when) = state.settling_dust {
            host.schedule_dust(when as i32);
        }
    }

    /// `_ensureEeprom`: promotes 512 B EEPROM to 8 KiB when an address needs it.
    fn ensure_eeprom<H: SaveHost + ?Sized>(&mut self, host: &mut H, size: usize) {
        if size < GBA_SIZE_EEPROM512 || self.savedata_type == SavedataType::Eeprom {
            return;
        }
        self.savedata_type = SavedataType::Eeprom;
        if host.save_len() < GBA_SIZE_EEPROM {
            host.resize_save(GBA_SIZE_EEPROM);
            host.fill_save(
                GBA_SIZE_EEPROM512,
                GBA_SIZE_EEPROM - GBA_SIZE_EEPROM512,
                0xFF,
            );
        }
        host.memory_blocks_changed();
    }

    /// `_flashSwitchBank`: upgrades 64 KiB Flash to 128 KiB when bank 1 is selected.
    fn flash_switch_bank<H: SaveHost + ?Sized>(&mut self, host: &mut H, bank: i32) {
        if bank > 0 && self.savedata_type == SavedataType::Flash512 {
            self.savedata_type = SavedataType::Flash1m;
            if host.save_len() < GBA_SIZE_FLASH1M {
                host.resize_save(GBA_SIZE_FLASH1M);
                host.fill_save(GBA_SIZE_FLASH512, GBA_SIZE_FLASH512, 0xFF);
            }
            host.memory_blocks_changed();
        }
        self.bank_offset = (bank as usize) << 16;
    }

    /// `_flashErase`: chip erase over the whole Flash.
    fn flash_erase<H: SaveHost + ?Sized>(&mut self, host: &mut H) {
        self.dirty |= SAVEDATA_DIRT_NEW;
        let size = if self.savedata_type == SavedataType::Flash1m {
            GBA_SIZE_FLASH1M
        } else {
            GBA_SIZE_FLASH512
        };
        host.fill_save(0, size, 0xFF);
    }

    /// `_flashEraseSector`: 4 KiB sector erase in the current bank plus settling timer.
    fn flash_erase_sector<H: SaveHost + ?Sized>(&mut self, host: &mut H, sector_start: u16) {
        self.dirty |= SAVEDATA_DIRT_NEW;
        const SECTOR_SIZE: usize = 0x1000;
        self.settling = sector_start >> 12;
        host.deschedule_dust();
        host.schedule_dust(FLASH_ERASE_CYCLES);
        let offset = self.bank_offset + (usize::from(sector_start) & !(SECTOR_SIZE - 1));
        host.fill_save(offset, SECTOR_SIZE, 0xFF);
    }
}

/// `mSavedataClean`: advances the dirty/age state machine and reports whether to sync.
#[must_use]
pub fn savedata_clean(dirty: &mut i32, dirt_age: &mut u32, frame_count: u32) -> bool {
    if *dirty & SAVEDATA_DIRT_NEW != 0 {
        *dirt_age = frame_count;
        *dirty &= !SAVEDATA_DIRT_NEW;
        if *dirty & SAVEDATA_DIRT_SEEN == 0 {
            *dirty |= SAVEDATA_DIRT_SEEN;
        }
    } else if *dirty & SAVEDATA_DIRT_SEEN != 0
        && frame_count.wrapping_sub(*dirt_age) > SAVEDATA_CLEANUP_THRESHOLD
    {
        *dirty = 0;
        return true;
    }
    false
}
