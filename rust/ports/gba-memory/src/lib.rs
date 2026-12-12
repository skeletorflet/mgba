#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA memory bus, from `src/gba/memory.c`.
//!
//! [`Memory`] implements the bus as the C file does: region decode at `address >> 24`, the
//! width-specific loads and stores with their exact masks, mirrors and unaligned rotations,
//! the BIOS protection check, the ROM out-of-bounds open-bus values, the SRAM/Flash/EEPROM
//! windows, `LDM`/`STM` register transfer loops, `View`/`Patch` debugger hooks, AGB print, and
//! the cycle bookkeeping of waitstates, the ROM prefetch model and VRAM stalls. [`MemoryHost`]
//! replaces `struct GBA*`: it supplies the backing region buffers, the I/O block, savedata
//! access, the CPU state the bus inspects (PC, GPRs, prefetch, execution mode), the video
//! timing/stall inputs, and the DMA/IRQ/video/sound touch callbacks.
//!
//! Backing buffers are byte slices, matching the little-endian `LOAD_*`/`STORE_*` macros the C
//! code uses on little-endian hosts. Their required sizes are the C constants:
//!
//! * `bios` — [`GBA_SIZE_BIOS`]
//! * `wram` / `iwram` — [`GBA_SIZE_EWRAM`] / [`GBA_SIZE_IWRAM`]
//! * `palette` / `oam` — [`GBA_SIZE_PALETTE_RAM`] / [`GBA_SIZE_OAM`]
//! * `vram` — at least `0x20000`: the C masks indexes up to `0x1FFFC` into the 96 KiB region
//!   while handling the OBJ boundary mirror.
//! * `rom` — as large as the addressable ROM container ([`GBA_SIZE_ROM0`] for AGB print and
//!   patching; a smaller container is fine when those paths are never reached).
//!
//! `activeRegion`, the waitstate tables, `romSize`/`romMask`, the prefetch bookkeeping and the
//! AGB print buffer live in [`Memory`], exactly like the C `struct GBAMemory` fields. The CPU
//! fast-path pointer/mask (`cpu->memory.activeRegion`/`activeMask`) and the idle-loop analyzer
//! are CPU execution policy, not bus state: [`Memory::select_active_region`] reports the
//! selected region, source and mask to the host instead.
//!
//! Timing follows the C code: loads add 2 cycles, stores add 1, accesses below
//! [`GBA_BASE_ROM0`] run through the ROM-prefetch stall model, and VRAM accesses run through
//! the video-stall LUT. Nested SRAM accesses follow the C macros, including the `GBAStore8`
//! call that charges its own cycles before the outer width's final charge.

/// `GBA_SIZE_BIOS`.
pub const GBA_SIZE_BIOS: usize = 0x4000;
/// `GBA_SIZE_EWRAM`.
pub const GBA_SIZE_EWRAM: usize = 0x4_0000;
/// `GBA_SIZE_IWRAM`.
pub const GBA_SIZE_IWRAM: usize = 0x8000;
/// `GBA_SIZE_PALETTE_RAM`.
pub const GBA_SIZE_PALETTE_RAM: usize = 0x400;
/// `GBA_SIZE_VRAM`.
pub const GBA_SIZE_VRAM: usize = 0x1_8000;
/// Size of the VRAM backing range the C masks can reach.
pub const GBA_SIZE_VRAM_BACKING: usize = 0x2_0000;
/// `GBA_SIZE_OAM`.
pub const GBA_SIZE_OAM: usize = 0x400;
/// `GBA_SIZE_ROM0` (32 MiB ROM window).
pub const GBA_SIZE_ROM0: u32 = 0x0200_0000;
/// `GBA_SIZE_SRAM`.
pub const GBA_SIZE_SRAM: usize = 0x8000;
/// `GBA_SIZE_SRAM512`.
pub const GBA_SIZE_SRAM512: usize = 0x1_0000;
/// `GBA_SIZE_FLASH512`.
pub const GBA_SIZE_FLASH512: usize = 0x1_0000;
/// `GBA_SIZE_FLASH1M`.
pub const GBA_SIZE_FLASH1M: usize = 0x2_0000;
/// `GBA_SIZE_EEPROM`.
pub const GBA_SIZE_EEPROM: usize = 0x2000;
/// `GBA_SIZE_EEPROM512`.
pub const GBA_SIZE_EEPROM512: usize = 0x200;
/// `GBA_SIZE_AGB_PRINT`.
pub const GBA_SIZE_AGB_PRINT: usize = 0x1_0000;

/// `OFFSET_MASK`.
pub const OFFSET_MASK: u32 = 0x00FF_FFFF;
/// `BASE_OFFSET`.
pub const BASE_OFFSET: u32 = 24;
/// Lowest ROM address (`GBA_BASE_ROM0`).
pub const GBA_BASE_ROM0: u32 = 0x0800_0000;

/// `AGB_PRINT_BASE`.
pub const AGB_PRINT_BASE: u32 = 0x00FD_0000;
/// `AGB_PRINT_TOP`.
pub const AGB_PRINT_TOP: u32 = 0x00FE_0000;
/// `AGB_PRINT_PROTECT`.
pub const AGB_PRINT_PROTECT: u32 = 0x00FE_2FFE;
/// `AGB_PRINT_STRUCT`.
pub const AGB_PRINT_STRUCT: u32 = 0x00FE_20F8;
/// `AGB_PRINT_FLUSH_ADDR`.
pub const AGB_PRINT_FLUSH_ADDR: u32 = 0x00FE_209C;
/// The `_agbPrintFunc` word: `swi 0xFA; bx lr`.
pub const AGB_PRINT_FUNC: u32 = 0x4770_DFFA;

/// `SAVEDATA_FLASH_BASE`.
pub const SAVEDATA_FLASH_BASE: u32 = 0x0E00_5555;

/// `GBA_REG_DISPCNT` byte offset.
pub const GBA_REG_DISPCNT: u32 = 0x000;
/// `GBA_REG_POSTFLG` byte offset.
pub const GBA_REG_POSTFLG: u32 = 0x300;
/// `GBA_REG_MAX` (first byte outside the normal I/O block).
pub const GBA_REG_MAX: u32 = 0x20A;
/// `GBA_REG_EXWAITCNT_LO` byte offset.
pub const GBA_REG_EXWAITCNT_LO: u32 = 0x800;
/// `GBA_REG_EXWAITCNT_HI` byte offset.
pub const GBA_REG_EXWAITCNT_HI: u32 = 0x802;
/// `GBA_REG_INTERNAL_EXWAITCNT_LO` byte offset.
pub const GBA_REG_INTERNAL_EXWAITCNT_LO: u32 = 0x210;

/// `GBA_REGION_BIOS`.
pub const GBA_REGION_BIOS: i32 = 0x0;
/// `GBA_REGION_EWRAM`.
pub const GBA_REGION_EWRAM: i32 = 0x2;
/// `GBA_REGION_IWRAM`.
pub const GBA_REGION_IWRAM: i32 = 0x3;
/// `GBA_REGION_PALETTE_RAM`.
pub const GBA_REGION_PALETTE_RAM: i32 = 0x5;
/// `GBA_REGION_SRAM`.
pub const GBA_REGION_SRAM: i32 = 0xE;
/// `GBA_REGION_ROM0`.
pub const GBA_REGION_ROM0: i32 = 0x8;

/// `GBA_BASE_WAITSTATES`.
const GBA_BASE_WAITSTATES: [i32; 16] = [0, 0, 2, 0, 0, 0, 0, 0, 4, 4, 4, 4, 4, 4, 4, 0];
/// `GBA_BASE_WAITSTATES_32`.
const GBA_BASE_WAITSTATES_32: [i32; 16] = [0, 0, 5, 0, 0, 1, 1, 0, 7, 7, 9, 9, 13, 13, 9, 0];
/// `GBA_BASE_WAITSTATES_SEQ`.
const GBA_BASE_WAITSTATES_SEQ: [i32; 16] = [0, 0, 2, 0, 0, 0, 0, 0, 2, 2, 4, 4, 8, 8, 4, 0];
/// `GBA_BASE_WAITSTATES_SEQ_32`.
const GBA_BASE_WAITSTATES_SEQ_32: [i32; 16] = [0, 0, 5, 0, 0, 1, 1, 0, 5, 5, 9, 9, 17, 17, 9, 0];
/// `GBA_ROM_WAITSTATES`.
const GBA_ROM_WAITSTATES: [i32; 4] = [4, 3, 2, 8];
/// `GBA_ROM_WAITSTATES_SEQ`.
const GBA_ROM_WAITSTATES_SEQ: [i32; 6] = [2, 1, 4, 1, 8, 1];

/// `GBA_IRQ_*` value used by hosts that forward IRQ touches.
pub const GBA_IRQ_VBLANK: u8 = 0;
/// `GBA_IRQ_HBLANK`.
pub const GBA_IRQ_HBLANK: u8 = 1;
/// `GBA_IRQ_VCOUNTER`.
pub const GBA_IRQ_VCOUNTER: u8 = 2;

/// Savedata hardware (`enum GBASavedataType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedataType {
    /// No type detected yet (`GBA_SAVEDATA_AUTODETECT`).
    AutoDetect,
    /// Savedata explicitly disabled (`GBA_SAVEDATA_FORCE_NONE`).
    ForceNone,
    /// 32 KiB SRAM.
    Sram,
    /// 64 KiB Flash.
    Flash512,
    /// 128 KiB Flash.
    Flash1M,
    /// 8 KiB EEPROM.
    Eeprom,
    /// 512 B EEPROM.
    Eeprom512,
    /// 64 KiB SRAM.
    Sram512,
}

impl SavedataType {
    /// Converts the C enum value.
    #[must_use]
    pub const fn from_raw(value: i32) -> Self {
        match value {
            -1 => Self::AutoDetect,
            0 => Self::ForceNone,
            1 => Self::Sram,
            2 => Self::Flash512,
            3 => Self::Flash1M,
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
            Self::Flash1M => 3,
            Self::Eeprom => 4,
            Self::Eeprom512 => 5,
            Self::Sram512 => 6,
        }
    }
}

/// CPU execution mode (`MODE_ARM`/`MODE_THUMB`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionMode {
    /// `MODE_ARM`.
    Arm,
    /// `MODE_THUMB`.
    Thumb,
}

/// CPU memory access source (`mACCESS_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessSource {
    /// `mACCESS_UNKNOWN`.
    Unknown,
    /// `mACCESS_PROGRAM`.
    Program,
    /// `mACCESS_DMA`.
    Dma,
    /// `mACCESS_SYSTEM`.
    System,
    /// `mACCESS_DECOMPRESS`.
    Decompress,
    /// `mACCESS_COPY`.
    Copy,
}

/// Unlicensed cart type (`enum GBAUnlCartType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnlType {
    /// `GBA_UNL_CART_NONE`.
    None,
    /// `GBA_UNL_CART_VFAME`.
    Vfame,
    /// `GBA_UNL_CART_MULTICART`.
    Multicart,
}

impl UnlType {
    /// Converts the C enum value.
    #[must_use]
    pub const fn from_raw(value: i32) -> Self {
        match value {
            1 => Self::Vfame,
            2 => Self::Multicart,
            _ => Self::None,
        }
    }
}

/// `enum LSMDirection` bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LsmDirection(pub u32);

impl LsmDirection {
    /// `LSM_B`: the base register is adjusted before the transfer.
    #[must_use]
    pub const fn is_before(self) -> bool {
        self.0 & 1 != 0
    }

    /// `LSM_D`: the transfer decrements addresses.
    #[must_use]
    pub const fn is_decrement(self) -> bool {
        self.0 & 2 != 0
    }
}

/// The machine the memory bus runs on.
///
/// Region buffers and the I/O block are the host's storage, exactly as `video.vram`,
/// `memory.wram` and `memory.io` belong to the machine in C. Addresses passed to the byte
/// accessors are offsets inside each region (already masked), as the C `LOAD_*` macros index.
pub trait MemoryHost {
    /// BIOS bytes (`GBA_SIZE_BIOS`).
    fn bios(&self) -> &[u8];
    /// EWRAM bytes (`GBA_SIZE_EWRAM`).
    fn wram(&self) -> &[u8];
    /// Mutable EWRAM bytes.
    fn wram_mut(&mut self) -> &mut [u8];
    /// IWRAM bytes (`GBA_SIZE_IWRAM`).
    fn iwram(&self) -> &[u8];
    /// Mutable IWRAM bytes.
    fn iwram_mut(&mut self) -> &mut [u8];
    /// Palette RAM bytes (`GBA_SIZE_PALETTE_RAM`).
    fn palette(&self) -> &[u8];
    /// Mutable palette RAM bytes.
    fn palette_mut(&mut self) -> &mut [u8];
    /// VRAM bytes (at least `0x20000`).
    fn vram(&self) -> &[u8];
    /// Mutable VRAM bytes.
    fn vram_mut(&mut self) -> &mut [u8];
    /// OAM bytes (`GBA_SIZE_OAM`).
    fn oam(&self) -> &[u8];
    /// Mutable OAM bytes.
    fn oam_mut(&mut self) -> &mut [u8];
    /// Cartridge ROM bytes.
    fn rom(&self) -> &[u8];
    /// Mutable cartridge ROM bytes.
    fn rom_mut(&mut self) -> &mut [u8];

    /// Reads an I/O halfword through the I/O unit (`GBAIORead`).
    fn io_read(&mut self, address: u32) -> u16;
    /// Writes an I/O halfword (`GBAIOWrite`).
    fn io_write(&mut self, address: u32, value: u16);
    /// Writes an I/O byte (`GBAIOWrite8`).
    fn io_write8(&mut self, address: u32, value: u8);
    /// Writes an I/O word (`GBAIOWrite32`).
    fn io_write32(&mut self, address: u32, value: u32);
    /// Raw I/O word, bypassing the read masks (`memory.io[address >> 1]`).
    fn io_peek(&self, address: u32) -> u16;

    /// `GBARegisterDISPCNTGetMode(gba->memory.io[GBA_REG(DISPCNT)])`.
    fn display_mode(&self) -> u8;
    /// `gba->video.stallMask`.
    fn video_stall_mask(&self) -> u32;
    /// `mTimingUntil(&gba->timing, &gba->video.event)`.
    fn video_event_until(&self) -> i32;
    /// Renderer `writeVRAM` notification.
    fn write_vram(&mut self, address: u32);
    /// Renderer `writePalette` notification.
    fn write_palette(&mut self, address: u32, value: u16);
    /// Renderer `writeOAM` notification.
    fn write_oam(&mut self, index: u32);

    /// Program counter (`cpu->gprs[ARM_PC]`).
    fn pc(&self) -> u32;
    /// Sets `cpu->gprs[ARM_PC]`.
    fn set_pc(&mut self, value: u32);
    /// Reads a GPR.
    fn gpr(&self, index: usize) -> u32;
    /// Writes a GPR.
    fn set_gpr(&mut self, index: usize, value: u32);
    /// `cpu->executionMode`.
    fn execution_mode(&self) -> ExecutionMode;
    /// `cpu->prefetch[index]`.
    fn prefetch(&self, index: usize) -> u32;
    /// `cpu->memory.activeSeqCycles16`.
    fn active_seq_cycles16(&self) -> i32;
    /// `cpu->memory.activeNonseqCycles16`.
    fn active_nonseq_cycles16(&self) -> i32;
    /// Updates the four `cpu->memory.active*Cycles` fields.
    fn set_active_cycles(&mut self, seq32: i32, seq16: i32, nonseq32: i32, nonseq16: i32);
    /// `cpu->memory.activeMask`.
    fn set_active_mask(&mut self, mask: u32);
    /// `cpu->memory.accessSource`.
    fn set_access_source(&mut self, source: AccessSource);
    /// `gba->performingDMA`.
    fn performing_dma(&self) -> i32;
    /// `gba->bus` (the DMA latch).
    fn bus(&self) -> u32;
    /// `gba->dmaPC`.
    fn dma_pc(&self) -> u32;
    /// The `coreCrashed` callback `GBASetActiveRegion` invokes on a jump to an invalid region.
    fn core_crashed(&mut self) {}
    /// `_pristineCow`: make the ROM writable before a patch or AGB print backup changes it.
    fn pristine_cow(&mut self) {}
    /// `GBADMARecalculateCycles` after a waitstate change while a DMA is running.
    fn dma_recalculate_cycles(&mut self) {}
    /// Emits the text `GBAPrintFlush` logs.
    fn debug_print(&mut self, text: &[u8]) {
        let _ = text;
    }

    /// Current savedata hardware type.
    fn savedata_type(&self) -> SavedataType;
    /// Autodetect initialised SRAM (`GBASavedataInitSRAM`).
    fn savedata_init_sram(&mut self);
    /// Autodetect initialised Flash (`GBASavedataInitFlash`).
    fn savedata_init_flash(&mut self);
    /// Autodetect initialised EEPROM (`GBASavedataInitEEPROM`).
    fn savedata_init_eeprom(&mut self);
    /// `GBASavedataReadEEPROM`.
    fn savedata_read_eeprom(&mut self) -> u16;
    /// `GBASavedataWriteEEPROM`.
    fn savedata_write_eeprom(&mut self, value: u16, write_size: u32);
    /// `GBASavedataReadFlash`.
    fn savedata_read_flash(&mut self, address: u16) -> u8;
    /// `GBASavedataWriteFlash`.
    fn savedata_write_flash(&mut self, address: u16, value: u8);
    /// Direct `savedata.data[offset]` access used by the SRAM windows.
    fn savedata_read_data(&self, offset: u32) -> u8;
    /// Direct `savedata.data[offset]` write used by the SRAM windows.
    fn savedata_write_data(&mut self, offset: u32, value: u8);
    /// `savedata.dirty |= mSAVEDATA_DIRT_NEW`.
    fn savedata_mark_dirty(&mut self);

    /// Whether the cartridge has a GPIO device (`memory->hw.devices & HW_GPIO`).
    fn has_gpio(&self) -> bool {
        false
    }
    /// `GBAHardwareGPIOWrite`.
    fn gpio_write(&mut self, address: u32, value: u16) {
        let _ = (address, value);
    }
    /// Whether the cartridge has an e-Reader (`memory->hw.devices & HW_EREADER`).
    fn has_ereader(&self) -> bool {
        false
    }
    /// `GBACartEReaderRead`.
    fn ereader_read(&mut self, address: u32) -> u16 {
        let _ = address;
        0
    }
    /// `GBACartEReaderReadFlash`.
    fn ereader_read_flash(&mut self, address: u32) -> u8 {
        let _ = address;
        0
    }
    /// `GBACartEReaderWrite`.
    fn ereader_write(&mut self, address: u32, value: u16) {
        let _ = (address, value);
    }
    /// `GBACartEReaderWriteFlash`.
    fn ereader_write_flash(&mut self, address: u32, value: u8) {
        let _ = (address, value);
    }
    /// Whether the cartridge has a tilt sensor (`memory->hw.devices & HW_TILT`).
    fn has_tilt(&self) -> bool {
        false
    }
    /// `GBAHardwareTiltRead`.
    fn tilt_read(&mut self, address: u32) -> u8 {
        let _ = address;
        0
    }
    /// `GBAHardwareTiltWrite`.
    fn tilt_write(&mut self, address: u32, value: u8) {
        let _ = (address, value);
    }
    /// `memory->matrix.size`.
    fn matrix_size(&self) -> u32 {
        0
    }
    /// `GBAMatrixWrite`.
    fn matrix_write(&mut self, address: u32, value: u32) {
        let _ = (address, value);
    }
    /// `GBAMatrixWrite16`.
    fn matrix_write16(&mut self, address: u32, value: u16) {
        let _ = (address, value);
    }
    /// `memory->unl.type`.
    fn unl_type(&self) -> UnlType {
        UnlType::None
    }
    /// `GBAUnlCartWriteROM`.
    fn unl_write_rom(&mut self, address: u32, value: u16) {
        let _ = (address, value);
    }
    /// `GBAUnlCartWriteSRAM`.
    fn unl_write_sram(&mut self, address: u32, value: u8) {
        let _ = (address, value);
    }
    /// `GBAVFameGetPatternValue`.
    fn vfame_pattern(&self, address: u32, bits: u32) -> u32 {
        match bits {
            8 => address & 0xFF,
            16 => (address >> 1) & 0xFFFF,
            _ => {
                ((address >> 1) & 0xFFFF)
                    | ((((address.wrapping_add(2)) >> 1) & 0xFFFF) << 16)
            }
        }
    }
}

fn read_u8(buffer: &[u8], offset: u32) -> u8 {
    buffer[offset as usize]
}

fn read_u16(buffer: &[u8], offset: u32) -> u16 {
    let index = offset as usize;
    u16::from_le_bytes([buffer[index], buffer[index + 1]])
}

fn read_u32(buffer: &[u8], offset: u32) -> u32 {
    let index = offset as usize;
    u32::from_le_bytes([
        buffer[index],
        buffer[index + 1],
        buffer[index + 2],
        buffer[index + 3],
    ])
}

fn write_u8(buffer: &mut [u8], offset: u32, value: u8) {
    buffer[offset as usize] = value;
}

fn write_u16(buffer: &mut [u8], offset: u32, value: u16) {
    let index = offset as usize;
    let bytes = value.to_le_bytes();
    buffer[index] = bytes[0];
    buffer[index + 1] = bytes[1];
}

fn write_u32(buffer: &mut [u8], offset: u32, value: u32) {
    let index = offset as usize;
    let bytes = value.to_le_bytes();
    buffer[index..index + 4].copy_from_slice(&bytes);
}

fn to_pow2(bits: u32) -> u32 {
    if bits == 0 {
        return 0;
    }
    (bits - 1).next_power_of_two()
}

const fn vstall_t4(background: u32) -> u32 {
    0x011 << background
}

const fn vstall_t8(background: u32) -> u32 {
    0x010 << background
}

const VSTALL_A2: u32 = 0x100;
const VSTALL_A3: u32 = 0x200;
const VSTALL_B: u32 = 0x400;

/// The VRAM stall pattern table from `GBAMemoryStallVRAM`.
const STALL_LUT: [u16; 32] = [
    (vstall_t4(0) | VSTALL_A3) as u16,
    (vstall_t4(1) | VSTALL_A3) as u16,
    (vstall_t4(2) | VSTALL_A2) as u16,
    (vstall_t4(3) | VSTALL_A2 | VSTALL_B) as u16,
    (vstall_t4(0) | VSTALL_A3) as u16,
    (vstall_t4(1) | VSTALL_A3) as u16,
    (vstall_t4(2) | VSTALL_A2) as u16,
    (vstall_t4(3) | VSTALL_A2 | VSTALL_B) as u16,
    VSTALL_A3 as u16,
    VSTALL_A3 as u16,
    VSTALL_A2 as u16,
    (VSTALL_A2 | VSTALL_B) as u16,
    (vstall_t8(0) | VSTALL_A3) as u16,
    (vstall_t8(1) | VSTALL_A3) as u16,
    (vstall_t8(2) | VSTALL_A2) as u16,
    (vstall_t8(3) | VSTALL_A2 | VSTALL_B) as u16,
    VSTALL_A3 as u16,
    VSTALL_A3 as u16,
    VSTALL_A2 as u16,
    (VSTALL_A2 | VSTALL_B) as u16,
    (vstall_t4(0) | VSTALL_A3) as u16,
    (vstall_t4(1) | VSTALL_A3) as u16,
    (vstall_t4(2) | VSTALL_A2) as u16,
    (vstall_t4(3) | VSTALL_A2 | VSTALL_B) as u16,
    VSTALL_A3 as u16,
    VSTALL_A3 as u16,
    VSTALL_A2 as u16,
    (VSTALL_A2 | VSTALL_B) as u16,
    (vstall_t8(0) | VSTALL_A3) as u16,
    (vstall_t8(1) | VSTALL_A3) as u16,
    (vstall_t8(2) | VSTALL_A2) as u16,
    (vstall_t8(3) | VSTALL_A2 | VSTALL_B) as u16,
];

/// AGB print mailbox (`struct GBAPrintContext`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrintContext {
    /// `request`.
    pub request: u16,
    /// `bank`.
    pub bank: u16,
    /// `get`.
    pub get: u16,
    /// `put`.
    pub put: u16,
}

impl PrintContext {
    fn word(&self, index: usize) -> u16 {
        match index & 3 {
            0 => self.request,
            1 => self.bank,
            2 => self.get,
            _ => self.put,
        }
    }

    fn set_word(&mut self, index: usize, value: u16) {
        match index & 3 {
            0 => self.request = value,
            1 => self.bank = value,
            2 => self.get = value,
            _ => self.put = value,
        }
    }
}

/// GBA memory bus.
pub struct Memory<H: MemoryHost> {
    host: H,
    waitstates_seq32: [i32; 256],
    waitstates_seq16: [i32; 256],
    waitstates_nonseq32: [i32; 256],
    waitstates_nonseq16: [i32; 256],
    active_region: i32,
    active_mask: u32,
    prefetch: bool,
    last_prefetched_pc: u32,
    bios_prefetch: u32,
    rom_size: usize,
    rom_mask: u32,
    agb_print_protect: u16,
    agb_print_ctx: PrintContext,
    agb_print_base: u32,
    agb_print_buffer: Option<Box<[u8]>>,
    agb_print_buffer_backup: Option<Box<[u8]>>,
    agb_print_protect_backup: u16,
    agb_print_ctx_backup: PrintContext,
    agb_print_func_backup: u32,
}

impl<H: MemoryHost> Memory<H> {
    /// Builds the bus over `host`.
    ///
    /// `rom_size` and `rom_mask` initialise the C `memory.romSize`/`memory.romMask` fields; the
    /// base waitstate tables match `GBAMemoryInit`, with `activeRegion` starting at `-1`.
    #[must_use]
    pub fn new(host: H, rom_size: usize, rom_mask: u32) -> Self {
        let mut waitstates_seq32 = [0; 256];
        let mut waitstates_seq16 = [0; 256];
        let mut waitstates_nonseq32 = [0; 256];
        let mut waitstates_nonseq16 = [0; 256];
        for (i, value) in GBA_BASE_WAITSTATES.iter().enumerate() {
            waitstates_nonseq16[i] = *value;
        }
        for (i, value) in GBA_BASE_WAITSTATES_32.iter().enumerate() {
            waitstates_nonseq32[i] = *value;
        }
        for (i, value) in GBA_BASE_WAITSTATES_SEQ.iter().enumerate() {
            waitstates_seq16[i] = *value;
        }
        for (i, value) in GBA_BASE_WAITSTATES_SEQ_32.iter().enumerate() {
            waitstates_seq32[i] = *value;
        }
        for region in [GBA_REGION_SRAM as usize, 0xF] {
            waitstates_nonseq16[region] = GBA_ROM_WAITSTATES[0];
            waitstates_seq16[region] = GBA_ROM_WAITSTATES[0];
            waitstates_nonseq32[region] = 2 * GBA_ROM_WAITSTATES[0] + 1;
            waitstates_seq32[region] = 2 * GBA_ROM_WAITSTATES[0] + 1;
        }
        Self {
            host,
            waitstates_seq32,
            waitstates_seq16,
            waitstates_nonseq32,
            waitstates_nonseq16,
            active_region: -1,
            active_mask: 0,
            prefetch: false,
            last_prefetched_pc: 0,
            bios_prefetch: 0,
            rom_size,
            rom_mask,
            agb_print_protect: 0,
            agb_print_ctx: PrintContext::default(),
            agb_print_base: 0,
            agb_print_buffer: None,
            agb_print_buffer_backup: None,
            agb_print_protect_backup: 0,
            agb_print_ctx_backup: PrintContext::default(),
            agb_print_func_backup: 0,
        }
    }

    /// The host.
    #[must_use]
    pub fn host(&self) -> &H {
        &self.host
    }

    /// The mutable host.
    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// Consumes the bus and returns the host.
    #[must_use]
    pub fn into_host(self) -> H {
        self.host
    }

    /// `memory.activeRegion`.
    #[must_use]
    pub fn active_region(&self) -> i32 {
        self.active_region
    }

    /// `cpu->memory.activeMask` for the selected region.
    #[must_use]
    pub fn active_mask(&self) -> u32 {
        self.active_mask
    }

    /// `memory.prefetch`.
    #[must_use]
    pub fn prefetch(&self) -> bool {
        self.prefetch
    }

    /// `memory.lastPrefetchedPc`.
    #[must_use]
    pub fn last_prefetched_pc(&self) -> u32 {
        self.last_prefetched_pc
    }

    /// Restores `memory.lastPrefetchedPc` from a savestate, as `LOAD_32(gba->memory.
    /// lastPrefetchedPc, …)` does in `GBADeserialize`. The value feeds the ROM prefetch stall
    /// distance in [`Self::memory_stall`]; nothing else in the bus reads or writes it.
    pub fn set_last_prefetched_pc(&mut self, value: u32) {
        self.last_prefetched_pc = value;
    }

    /// `memory.biosPrefetch`.
    #[must_use]
    pub fn bios_prefetch(&self) -> u32 {
        self.bios_prefetch
    }

    /// Assigns `memory.biosPrefetch`, as the HLE BIOS does after servicing a software interrupt
    /// (`gba->memory.biosPrefetch = 0xE3A02004` in `src/gba/bios.c`).
    pub fn set_bios_prefetch(&mut self, value: u32) {
        self.bios_prefetch = value;
    }

    /// `memory.romSize`.
    #[must_use]
    pub fn rom_size(&self) -> usize {
        self.rom_size
    }

    /// `memory.romMask`.
    #[must_use]
    pub fn rom_mask(&self) -> u32 {
        self.rom_mask
    }

    /// Assigns `memory.romSize`/`memory.romMask`, as `GBALoadROM`, `_GBACoreLoadPatch` and the
    /// unlicensed-cart and AGB-print paths do before the next fetch.
    pub fn set_rom_geometry(&mut self, rom_size: usize, rom_mask: u32) {
        self.rom_size = rom_size;
        self.rom_mask = rom_mask;
    }

    /// `GBAMemory::romSize` alone (the multicart bank switch changes the window length).
    pub fn set_rom_size(&mut self, rom_size: usize) {
        self.rom_size = rom_size;
    }

    /// `memory.agbPrintProtect`.
    #[must_use]
    pub fn agb_print_protect(&self) -> u16 {
        self.agb_print_protect
    }

    /// `memory.agbPrintCtx`.
    #[must_use]
    pub fn agb_print_ctx(&self) -> PrintContext {
        self.agb_print_ctx
    }

    /// `memory.agbPrintBase`.
    #[must_use]
    pub fn agb_print_base(&self) -> u32 {
        self.agb_print_base
    }

    /// Whether `memory.agbPrintBuffer` is allocated.
    #[must_use]
    pub fn agb_print_has_buffer(&self) -> bool {
        self.agb_print_buffer.is_some()
    }

    /// `memory.waitstatesSeq32[region]`.
    #[must_use]
    pub fn waitstates_seq32(&self, region: usize) -> i32 {
        self.waitstates_seq32[region]
    }

    /// `memory.waitstatesSeq16[region]`.
    #[must_use]
    pub fn waitstates_seq16(&self, region: usize) -> i32 {
        self.waitstates_seq16[region]
    }

    /// `memory.waitstatesNonseq32[region]`.
    #[must_use]
    pub fn waitstates_nonseq32(&self, region: usize) -> i32 {
        self.waitstates_nonseq32[region]
    }

    /// `memory.waitstatesNonseq16[region]`.
    #[must_use]
    pub fn waitstates_nonseq16(&self, region: usize) -> i32 {
        self.waitstates_nonseq16[region]
    }

    /// `GBAMemoryClearAGBPrint`.
    pub fn clear_agb_print(&mut self) {
        self.active_region = -1;
        self.agb_print_protect = 0;
        self.agb_print_base = 0;
        self.agb_print_ctx = PrintContext::default();
        self.agb_print_buffer = None;
        self.agb_print_buffer_backup = None;
    }

    /// `GBALoadBad`: the open-bus value for an unreadable address.
    pub fn load_bad(&mut self) -> u32 {
        let thumb = self.host.execution_mode() == ExecutionMode::Thumb;
        let pc = self.host.pc();
        if self.host.performing_dma() != 0
            || pc.wrapping_sub(self.host.dma_pc()) == if thumb { 2 } else { 4 }
        {
            return self.host.bus();
        }
        let mut value = self.host.prefetch(1);
        if thumb {
            match pc >> BASE_OFFSET {
                region if region == GBA_REGION_BIOS as u32 || region == 7 => {
                    value <<= 16;
                    value |= self.host.prefetch(0);
                }
                region if region == GBA_REGION_IWRAM as u32 => {
                    if pc & 2 != 0 {
                        value <<= 16;
                        value |= self.host.prefetch(0);
                    } else {
                        value |= self.host.prefetch(0) << 16;
                    }
                }
                _ => value |= value << 16,
            }
        }
        value
    }

    /// `GBALoad32`.
    pub fn load32(&mut self, address: u32, cycle_counter: Option<&mut i32>) -> u32 {
        let region = address >> BASE_OFFSET;
        let value;
        let mut wait = 0i32;
        match region {
            0 => {
                if address < GBA_SIZE_BIOS as u32 {
                    if self.active_region == GBA_REGION_BIOS {
                        value = read_u32(self.host.bios(), address & !3);
                    } else {
                        value = self.bios_prefetch;
                    }
                } else {
                    value = self.load_bad();
                }
            }
            2 => {
                value = read_u32(self.host.wram(), address & (GBA_SIZE_EWRAM as u32 - 4));
                wait += self.waitstates_nonseq32[GBA_REGION_EWRAM as usize];
            }
            3 => {
                value = read_u32(self.host.iwram(), address & (GBA_SIZE_IWRAM as u32 - 4));
            }
            4 => {
                let masked = address & OFFSET_MASK;
                let low = self.host.io_read(masked & !3);
                let high = self.host.io_read((masked & !1) | 2);
                value = u32::from(low) | (u32::from(high) << 16);
            }
            5 => {
                value = read_u32(
                    self.host.palette(),
                    address & (GBA_SIZE_PALETTE_RAM as u32 - 4),
                );
                wait += self.waitstates_nonseq32[GBA_REGION_PALETTE_RAM as usize];
            }
            6 => {
                let mode = self.host.display_mode();
                let mirrored = address & 0x0001_FFFF;
                if mirrored >= GBA_SIZE_VRAM as u32 {
                    if (address & (GBA_SIZE_VRAM as u32 | 0x0001_4000))
                        == GBA_SIZE_VRAM as u32
                        && mode >= 3
                    {
                        value = 0;
                    } else {
                        value = read_u32(self.host.vram(), address & 0x0001_7FFC);
                    }
                } else {
                    value = read_u32(self.host.vram(), address & 0x0001_FFFC);
                }
                wait += 1;
                if self.host.video_stall_mask() != 0
                    && mirrored
                        < if mode >= 3 { 0x0001_4000 } else { 0x0001_0000 }
                {
                    wait += self.memory_stall_vram(wait, 1);
                }
            }
            7 => {
                value = read_u32(self.host.oam(), address & (GBA_SIZE_OAM as u32 - 4));
            }
            8..=13 => {
                wait += self.waitstates_nonseq32[region as usize];
                if (address & (GBA_SIZE_ROM0 - 4)) < self.rom_size as u32 {
                    value = read_u32(self.host.rom(), address & (GBA_SIZE_ROM0 - 4));
                } else if self.host.unl_type() == UnlType::Vfame {
                    value = self.host.vfame_pattern(address, 32);
                } else {
                    let aligned = address & !3;
                    value = ((aligned >> 1) & 0xFFFF)
                        | (((aligned.wrapping_add(2) >> 1) & 0xFFFF) << 16);
                }
            }
            14 | 15 => {
                wait = self.waitstates_nonseq16[region as usize];
                let mut byte = self.load8(address, None);
                byte |= byte << 8;
                byte |= byte << 16;
                value = byte;
            }
            _ => {
                value = self.load_bad();
            }
        }
        if let Some(counter) = cycle_counter {
            wait += 2;
            if address < GBA_BASE_ROM0 {
                wait = self.memory_stall(wait);
            }
            *counter += wait;
        }
        value.rotate_right((address & 3) << 3)
    }

    /// `GBALoad16`.
    pub fn load16(&mut self, address: u32, cycle_counter: Option<&mut i32>) -> u32 {
        let region = address >> BASE_OFFSET;
        let value;
        let mut wait = 0i32;
        match region {
            0 => {
                if address < GBA_SIZE_BIOS as u32 {
                    if self.active_region == GBA_REGION_BIOS {
                        value = u32::from(read_u16(self.host.bios(), address & !1));
                    } else {
                        value = u32::from(
                            (self.bios_prefetch >> ((address & 2) * 8)) as u16,
                        );
                    }
                } else {
                    value = (self.load_bad() >> ((address & 2) * 8)) & 0xFFFF;
                }
            }
            2 => {
                value = u32::from(read_u16(
                    self.host.wram(),
                    address & (GBA_SIZE_EWRAM as u32 - 2),
                ));
                wait = self.waitstates_nonseq16[GBA_REGION_EWRAM as usize];
            }
            3 => {
                value = u32::from(read_u16(
                    self.host.iwram(),
                    address & (GBA_SIZE_IWRAM as u32 - 2),
                ));
            }
            4 => {
                value = u32::from(self.host.io_read(address & (OFFSET_MASK - 1)));
            }
            5 => {
                value = u32::from(read_u16(
                    self.host.palette(),
                    address & (GBA_SIZE_PALETTE_RAM as u32 - 2),
                ));
            }
            6 => {
                let mode = self.host.display_mode();
                let mirrored = address & 0x0001_FFFF;
                let mut skip_stall = false;
                if mirrored >= GBA_SIZE_VRAM as u32 {
                    if (address & (GBA_SIZE_VRAM as u32 | 0x0001_4000))
                        == GBA_SIZE_VRAM as u32
                        && mode >= 3
                    {
                        value = 0;
                        skip_stall = true;
                    } else {
                        value = u32::from(read_u16(self.host.vram(), address & 0x0001_7FFE));
                    }
                } else {
                    value = u32::from(read_u16(self.host.vram(), address & 0x0001_FFFE));
                }
                if !skip_stall
                    && self.host.video_stall_mask() != 0
                    && mirrored
                        < if mode >= 3 { 0x0001_4000 } else { 0x0001_0000 }
                {
                    wait += self.memory_stall_vram(wait, 0);
                }
            }
            7 => {
                value = u32::from(read_u16(
                    self.host.oam(),
                    address & (GBA_SIZE_OAM as u32 - 2),
                ));
            }
            8..=12 => {
                wait = self.waitstates_nonseq16[region as usize];
                if (address & (GBA_SIZE_ROM0 - 2)) < self.rom_size as u32 {
                    value = u32::from(read_u16(
                        self.host.rom(),
                        address & (GBA_SIZE_ROM0 - 2),
                    ));
                } else if self.host.unl_type() == UnlType::Vfame {
                    value = self.host.vfame_pattern(address, 16);
                } else if (address & (GBA_SIZE_ROM0 - 2)) >= AGB_PRINT_BASE {
                    let print_address = address & OFFSET_MASK;
                    if print_address == AGB_PRINT_PROTECT {
                        value = u32::from(self.agb_print_protect);
                    } else if print_address < AGB_PRINT_TOP
                        || (print_address & 0x00FF_FFF8) == AGB_PRINT_STRUCT
                    {
                        value = self.agb_print_load(address) as i16 as u32;
                    } else {
                        value = (address >> 1) & 0xFFFF;
                    }
                } else {
                    value = (address >> 1) & 0xFFFF;
                }
            }
            13 => {
                wait = self.waitstates_nonseq16[region as usize];
                let savedata = self.host.savedata_type();
                if savedata == SavedataType::Eeprom || savedata == SavedataType::Eeprom512 {
                    value = u32::from(self.host.savedata_read_eeprom());
                } else if (address & 0x0DFC_0000) >= 0x0DF8_0000 && self.host.has_ereader() {
                    value = u32::from(self.host.ereader_read(address));
                } else if (address & (GBA_SIZE_ROM0 - 2)) < self.rom_size as u32 {
                    value = u32::from(read_u16(
                        self.host.rom(),
                        address & (GBA_SIZE_ROM0 - 2),
                    ));
                } else if self.host.unl_type() == UnlType::Vfame {
                    value = self.host.vfame_pattern(address, 16);
                } else {
                    value = (address >> 1) & 0xFFFF;
                }
            }
            14 | 15 => {
                wait = self.waitstates_nonseq16[region as usize];
                let mut byte = self.load8(address, None);
                byte |= byte << 8;
                value = byte;
            }
            _ => {
                value = (self.load_bad() >> ((address & 2) * 8)) & 0xFFFF;
            }
        }
        if let Some(counter) = cycle_counter {
            wait += 2;
            if address < GBA_BASE_ROM0 {
                wait = self.memory_stall(wait);
            }
            *counter += wait;
        }
        value.rotate_right((address & 1) << 3)
    }

    /// `GBALoad8`.
    pub fn load8(&mut self, address: u32, cycle_counter: Option<&mut i32>) -> u32 {
        let region = address >> BASE_OFFSET;
        let mut value = 0u32;
        let mut wait = 0i32;
        match region {
            0 => {
                if address < GBA_SIZE_BIOS as u32 {
                    if self.active_region == GBA_REGION_BIOS {
                        value = u32::from(read_u8(self.host.bios(), address));
                    } else {
                        value = u32::from(
                            (self.bios_prefetch >> ((address & 3) * 8)) as u8,
                        );
                    }
                } else {
                    value = (self.load_bad() >> ((address & 3) * 8)) & 0xFF;
                }
            }
            2 => {
                value = u32::from(read_u8(
                    self.host.wram(),
                    address & (GBA_SIZE_EWRAM as u32 - 1),
                ));
                wait = self.waitstates_nonseq16[GBA_REGION_EWRAM as usize];
            }
            3 => {
                value = u32::from(read_u8(
                    self.host.iwram(),
                    address & (GBA_SIZE_IWRAM as u32 - 1),
                ));
            }
            4 => {
                value = u32::from(
                    (self.host.io_read(address & 0xFFFE) >> ((address & 1) << 3)) as u8,
                );
            }
            5 => {
                value = u32::from(read_u8(
                    self.host.palette(),
                    address & (GBA_SIZE_PALETTE_RAM as u32 - 1),
                ));
            }
            6 => {
                let mode = self.host.display_mode();
                let mirrored = address & 0x0001_FFFF;
                let mut skip_stall = false;
                if mirrored >= GBA_SIZE_VRAM as u32 {
                    if (address & (GBA_SIZE_VRAM as u32 | 0x0001_4000))
                        == GBA_SIZE_VRAM as u32
                        && mode >= 3
                    {
                        value = 0;
                        skip_stall = true;
                    } else {
                        value = u32::from(read_u8(self.host.vram(), address & 0x0001_7FFF));
                    }
                } else {
                    value = u32::from(read_u8(self.host.vram(), address & 0x0001_FFFF));
                }
                if !skip_stall && self.host.video_stall_mask() != 0 {
                    wait += self.memory_stall_vram(wait, 0);
                }
            }
            7 => {
                value = u32::from(read_u8(
                    self.host.oam(),
                    address & (GBA_SIZE_OAM as u32 - 1),
                ));
            }
            8..=13 => {
                wait = self.waitstates_nonseq16[region as usize];
                if (address & (GBA_SIZE_ROM0 - 1)) < self.rom_size as u32 {
                    value = u32::from(read_u8(
                        self.host.rom(),
                        address & (GBA_SIZE_ROM0 - 1),
                    ));
                } else if self.host.unl_type() == UnlType::Vfame {
                    value = self.host.vfame_pattern(address, 8);
                } else {
                    value = ((address >> 1) >> ((address & 1) * 8)) & 0xFF;
                }
            }
            14 | 15 => {
                wait = self.waitstates_nonseq16[region as usize];
                let savedata = self.host.savedata_type();
                if savedata == SavedataType::AutoDetect {
                    self.host.savedata_init_sram();
                }
                let savedata = self.host.savedata_type();
                if self.host.performing_dma() == 1 {
                    // value stays zero
                } else if self.host.has_ereader() && (address & 0x0E00_FF80) >= 0x0E00_FF80 {
                    value = u32::from(self.host.ereader_read_flash(address));
                } else if savedata == SavedataType::Sram {
                    value = u32::from(
                        self.host.savedata_read_data(address & (GBA_SIZE_SRAM as u32 - 1)),
                    );
                } else if savedata == SavedataType::Flash512 || savedata == SavedataType::Flash1M
                {
                    value = u32::from(self.host.savedata_read_flash(address as u16));
                } else if self.host.has_tilt() {
                    value = u32::from(self.host.tilt_read(address & OFFSET_MASK));
                } else if savedata == SavedataType::Sram512 {
                    value = u32::from(
                        self.host.savedata_read_data(address & (GBA_SIZE_SRAM512 as u32 - 1)),
                    );
                } else {
                    value = 0xFF;
                }
                value &= 0xFF;
            }
            _ => {
                value = (self.load_bad() >> ((address & 3) * 8)) & 0xFF;
            }
        }
        if let Some(counter) = cycle_counter {
            wait += 2;
            if address < GBA_BASE_ROM0 {
                wait = self.memory_stall(wait);
            }
            *counter += wait;
        }
        value
    }

    /// `GBAStore32`.
    pub fn store32(&mut self, address: u32, value: u32, mut cycle_counter: Option<&mut i32>) {
        let region = address >> BASE_OFFSET;
        let mut wait = 0i32;
        match region {
            2 => {
                write_u32(
                    self.host.wram_mut(),
                    address & (GBA_SIZE_EWRAM as u32 - 4),
                    value,
                );
                wait += self.waitstates_nonseq32[GBA_REGION_EWRAM as usize];
            }
            3 => {
                write_u32(
                    self.host.iwram_mut(),
                    address & (GBA_SIZE_IWRAM as u32 - 4),
                    value,
                );
            }
            4 => {
                self.host.io_write32(address & (OFFSET_MASK - 3), value);
            }
            5 => {
                let offset = address & (GBA_SIZE_PALETTE_RAM as u32 - 4);
                let old = read_u32(self.host.palette(), offset);
                if old != value {
                    write_u32(self.host.palette_mut(), offset, value);
                    self.host.write_palette(offset + 2, (value >> 16) as u16);
                    self.host.write_palette(offset, value as u16);
                }
                wait += self.waitstates_nonseq32[GBA_REGION_PALETTE_RAM as usize];
            }
            6 => {
                let mode = self.host.display_mode();
                let mirrored = address & 0x0001_FFFF;
                let mut offset = 0;
                let mut store = true;
                if mirrored >= GBA_SIZE_VRAM as u32 {
                    if (address & (GBA_SIZE_VRAM as u32 | 0x0001_4000))
                        == GBA_SIZE_VRAM as u32
                        && mode >= 3
                    {
                        store = false;
                    } else {
                        offset = address & 0x0001_7FFC;
                    }
                } else {
                    offset = address & 0x0001_FFFC;
                }
                if store {
                    let old = read_u32(self.host.vram(), offset);
                    if old != value {
                        write_u32(self.host.vram_mut(), offset, value);
                        self.host.write_vram(offset + 2);
                        self.host.write_vram(offset);
                    }
                }
                wait += 1;
                if self.host.video_stall_mask() != 0
                    && mirrored
                        < if mode >= 3 { 0x0001_4000 } else { 0x0001_0000 }
                {
                    wait += self.memory_stall_vram(wait, 1);
                }
            }
            7 => {
                let offset = address & (GBA_SIZE_OAM as u32 - 4);
                let old = read_u32(self.host.oam(), offset);
                if old != value {
                    write_u32(self.host.oam_mut(), offset, value);
                    self.host.write_oam(offset >> 1);
                    self.host.write_oam((offset >> 1) + 1);
                }
            }
            8..=13 => {
                wait += self.waitstates_nonseq32[region as usize];
                if self.host.matrix_size() != 0 && (address & 0x01FF_FF00) == 0x0080_0100 {
                    self.host.matrix_write(address & 0x3C, value);
                }
            }
            14 | 15 => {
                let byte = (value >> (8 * (address & 3))) as u8;
                self.store8(address, byte, cycle_counter.as_deref_mut());
                // The macro reuses the counter for the inner GBAStore8 call; the outer width's
                // final charge is added below.
            }
            _ => {}
        }
        if let Some(counter) = cycle_counter {
            wait += 1;
            if address < GBA_BASE_ROM0 {
                wait = self.memory_stall(wait);
            }
            *counter += wait;
        }
    }

    /// `GBAStore16`.
    pub fn store16(&mut self, address: u32, value: u16, mut cycle_counter: Option<&mut i32>) {
        let region = address >> BASE_OFFSET;
        let mut wait = 0i32;
        match region {
            2 => {
                write_u16(
                    self.host.wram_mut(),
                    address & (GBA_SIZE_EWRAM as u32 - 2),
                    value,
                );
                wait = self.waitstates_nonseq16[GBA_REGION_EWRAM as usize];
            }
            3 => {
                write_u16(
                    self.host.iwram_mut(),
                    address & (GBA_SIZE_IWRAM as u32 - 2),
                    value,
                );
            }
            4 => {
                self.host.io_write(address & (OFFSET_MASK - 1), value);
            }
            5 => {
                let offset = address & (GBA_SIZE_PALETTE_RAM as u32 - 2);
                let old = read_u16(self.host.palette(), offset);
                if old != value {
                    write_u16(self.host.palette_mut(), offset, value);
                    self.host.write_palette(offset, value);
                }
            }
            6 => {
                let mode = self.host.display_mode();
                let mirrored = address & 0x0001_FFFF;
                if mirrored >= GBA_SIZE_VRAM as u32 {
                    if (address & (GBA_SIZE_VRAM as u32 | 0x0001_4000))
                        == GBA_SIZE_VRAM as u32
                        && mode >= 3
                    {
                        // Bad VRAM Store16: no write, no stall.
                    } else {
                        let offset = address & 0x0001_7FFE;
                        let old = read_u16(self.host.vram(), offset);
                        if old != value {
                            write_u16(self.host.vram_mut(), offset, value);
                            self.host.write_vram(offset);
                        }
                        if self.host.video_stall_mask() != 0
                            && mirrored
                                < if mode >= 3 { 0x0001_4000 } else { 0x0001_0000 }
                        {
                            wait += self.memory_stall_vram(wait, 0);
                        }
                    }
                } else {
                    let offset = address & 0x0001_FFFE;
                    let old = read_u16(self.host.vram(), offset);
                    if old != value {
                        write_u16(self.host.vram_mut(), offset, value);
                        self.host.write_vram(offset);
                    }
                    if self.host.video_stall_mask() != 0
                        && mirrored
                            < if mode >= 3 { 0x0001_4000 } else { 0x0001_0000 }
                    {
                        wait += self.memory_stall_vram(wait, 0);
                    }
                }
            }
            7 => {
                let offset = address & (GBA_SIZE_OAM as u32 - 2);
                let old = read_u16(self.host.oam(), offset);
                if old != value {
                    write_u16(self.host.oam_mut(), offset, value);
                    self.host.write_oam(offset >> 1);
                }
            }
            8 | 9 => {
                if region == 8 {
                    let gpio = address & 0x00FF_FFFE;
                    if matches!(gpio, 0xC4 | 0xC6 | 0xC8) {
                        if !self.host.has_gpio() {
                            // GPIO write on a cartridge without GPIO: dropped.
                            return self.finish_store(address, wait, cycle_counter);
                        }
                        self.host.gpio_write(gpio, value);
                        return self.finish_store(address, 0, cycle_counter);
                    }
                    if self.host.matrix_size() != 0
                        && (address & 0x01FF_FF00) == 0x0080_0100
                    {
                        self.host.matrix_write16(address & 0x3C, value);
                        return self.finish_store(address, 0, cycle_counter);
                    }
                }
                if (address & OFFSET_MASK) >= AGB_PRINT_BASE {
                    let print_address = address & OFFSET_MASK;
                    if print_address == AGB_PRINT_PROTECT {
                        self.agb_print_protect = value;
                        if self.agb_print_buffer.is_none() {
                            self.agb_print_buffer = Some(vec![0; GBA_SIZE_AGB_PRINT].into_boxed_slice());
                            if self.rom_size >= GBA_SIZE_ROM0 as usize / 2 {
                                let mut base = 0;
                                if self.rom_size == GBA_SIZE_ROM0 as usize {
                                    base = address & 0x0100_0000;
                                }
                                self.agb_print_base = base;
                                let offset = (AGB_PRINT_TOP | base) as usize;
                                self.agb_print_buffer_backup = Some(
                                    self.host.rom()[offset..offset + GBA_SIZE_AGB_PRINT]
                                        .to_vec()
                                        .into_boxed_slice(),
                                );
                                self.agb_print_protect_backup = read_u16(
                                    self.host.rom(),
                                    AGB_PRINT_PROTECT | base,
                                );
                                self.agb_print_ctx_backup = PrintContext {
                                    request: read_u16(
                                        self.host.rom(),
                                        AGB_PRINT_STRUCT | base,
                                    ),
                                    bank: read_u16(
                                        self.host.rom(),
                                        (AGB_PRINT_STRUCT | base) + 2,
                                    ),
                                    get: read_u16(
                                        self.host.rom(),
                                        (AGB_PRINT_STRUCT | base) + 4,
                                    ),
                                    put: read_u16(
                                        self.host.rom(),
                                        (AGB_PRINT_STRUCT | base) + 6,
                                    ),
                                };
                                self.agb_print_func_backup = read_u32(
                                    self.host.rom(),
                                    AGB_PRINT_FLUSH_ADDR | base,
                                );
                            }
                        }
                        if value == 0x20 {
                            self.agb_print_store(address, value);
                        }
                        return self.finish_store(address, 0, cycle_counter);
                    }
                    if self.agb_print_protect == 0x20
                        && (print_address < AGB_PRINT_TOP
                            || (print_address & 0x00FF_FFF8) == AGB_PRINT_STRUCT)
                    {
                        self.agb_print_store(address, value);
                        return self.finish_store(address, 0, cycle_counter);
                    }
                }
                if self.host.unl_type() != UnlType::None {
                    self.host
                        .unl_write_rom(address & (GBA_SIZE_ROM0 - 1), value);
                }
            }
            13 => {
                if (address & 0x0DFC_0000) >= 0x0DF8_0000 && self.host.has_ereader() {
                    self.host.ereader_write(address, value);
                } else {
                    if self.host.savedata_type() == SavedataType::AutoDetect {
                        self.host.savedata_init_eeprom();
                    }
                    let savedata = self.host.savedata_type();
                    if savedata == SavedataType::Eeprom512 || savedata == SavedataType::Eeprom {
                        self.host.savedata_write_eeprom(value, 1);
                    }
                }
            }
            14 | 15 => {
                let shifted = if address & 1 != 0 {
                    value >> 8
                } else {
                    value
                };
                self.store8(address, shifted as u8, cycle_counter.as_deref_mut());
            }
            _ => {}
        }
        self.finish_store(address, wait, cycle_counter);
    }

    /// `GBAStore8`.
    pub fn store8(&mut self, address: u32, value: u8, mut cycle_counter: Option<&mut i32>) {
        let region = address >> BASE_OFFSET;
        let mut wait = 0i32;
        match region {
            2 => {
                write_u8(
                    self.host.wram_mut(),
                    address & (GBA_SIZE_EWRAM as u32 - 1),
                    value,
                );
                wait = self.waitstates_nonseq16[GBA_REGION_EWRAM as usize];
            }
            3 => {
                write_u8(
                    self.host.iwram_mut(),
                    address & (GBA_SIZE_IWRAM as u32 - 1),
                    value,
                );
            }
            4 => {
                self.host.io_write8(address & OFFSET_MASK, value);
            }
            5 => {
                self.store16(
                    address & !1,
                    u16::from(value) | (u16::from(value) << 8),
                    cycle_counter.as_deref_mut(),
                );
            }
            6 => {
                let mode = self.host.display_mode();
                let mirrored = address & 0x0001_FFFF;
                let boundary = if mode >= 3 { 0x0001_4000 } else { 0x0001_0000 };
                if mirrored >= boundary {
                    // Cannot Store8 to OBJ: no write, no stall.
                } else {
                    let offset = address & 0x0001_FFFE;
                    let old = read_u16(self.host.vram(), offset);
                    let wide = i32::from(value) | (i32::from(value as i8) << 8);
                    if i32::from(old) != wide {
                        write_u16(self.host.vram_mut(), offset, u16::from(value) * 0x0101);
                        self.host.write_vram(offset);
                    }
                    if self.host.video_stall_mask() != 0 {
                        wait += self.memory_stall_vram(wait, 0);
                    }
                }
            }
            7 => {
                // Cannot Store8 to OAM.
            }
            8 => {
                // Unimplemented memory Store8 to ROM.
            }
            14 | 15 => {
                let savedata = self.host.savedata_type();
                if savedata == SavedataType::AutoDetect {
                    if address == SAVEDATA_FLASH_BASE {
                        self.host.savedata_init_flash();
                    } else {
                        self.host.savedata_init_sram();
                    }
                }
                let savedata = self.host.savedata_type();
                if self.host.has_ereader() && (address & 0x0E00_FF80) >= 0x0E00_FF80 {
                    self.host.ereader_write_flash(address, value);
                } else if savedata == SavedataType::Flash512 || savedata == SavedataType::Flash1M {
                    self.host.savedata_write_flash(address as u16, value);
                } else if savedata == SavedataType::Sram {
                    if self.host.unl_type() != UnlType::None {
                        self.host.unl_write_sram(address & 0xFFFF, value);
                    } else {
                        self.host
                            .savedata_write_data(address & (GBA_SIZE_SRAM as u32 - 1), value);
                    }
                    self.host.savedata_mark_dirty();
                } else if self.host.has_tilt() {
                    self.host.tilt_write(address & OFFSET_MASK, value);
                } else if savedata == SavedataType::Sram512 {
                    self.host
                        .savedata_write_data(address & (GBA_SIZE_SRAM512 as u32 - 1), value);
                    self.host.savedata_mark_dirty();
                }
                wait = self.waitstates_nonseq16[GBA_REGION_SRAM as usize];
            }
            _ => {}
        }
        if let Some(counter) = cycle_counter {
            wait += 1;
            if address < GBA_BASE_ROM0 {
                wait = self.memory_stall(wait);
            }
            *counter += wait;
        }
    }

    fn finish_store(&mut self, address: u32, wait: i32, cycle_counter: Option<&mut i32>) {
        if let Some(counter) = cycle_counter {
            let mut wait = wait + 1;
            if address < GBA_BASE_ROM0 {
                wait = self.memory_stall(wait);
            }
            *counter += wait;
        }
    }

    /// `GBAView32`.
    pub fn view32(&mut self, address: u32) -> u32 {
        let address = address & !3;
        match address >> BASE_OFFSET {
            0 => {
                if address < GBA_SIZE_BIOS as u32 {
                    read_u32(self.host.bios(), address)
                } else {
                    0
                }
            }
            2 | 3 | 5 | 6 | 7 | 8..=13 => self.load32(address, None),
            4 => u32::from(self.view16(address)) | (u32::from(self.view16(address + 2)) << 16),
            14 => {
                let mut value = self.load8(address, None);
                value |= self.load8(address + 1, None) << 8;
                value |= self.load8(address + 2, None) << 16;
                value |= self.load8(address + 3, None) << 24;
                value
            }
            _ => 0,
        }
    }

    /// `GBAView16`.
    pub fn view16(&mut self, address: u32) -> u16 {
        let address = address & !1;
        match address >> BASE_OFFSET {
            0 => {
                if address < GBA_SIZE_BIOS as u32 {
                    read_u16(self.host.bios(), address)
                } else {
                    0
                }
            }
            2 | 3 | 5 | 6 | 7 | 8..=13 => self.load16(address, None) as u16,
            4 => {
                let offset = address & OFFSET_MASK;
                if offset < GBA_REG_MAX || offset == GBA_REG_POSTFLG {
                    self.host.io_peek(offset)
                } else if offset == GBA_REG_EXWAITCNT_LO || offset == GBA_REG_EXWAITCNT_HI {
                    let adjusted = address.wrapping_add(
                        GBA_REG_INTERNAL_EXWAITCNT_LO.wrapping_sub(GBA_REG_EXWAITCNT_LO),
                    );
                    self.host.io_peek(adjusted & OFFSET_MASK)
                } else {
                    0
                }
            }
            14 => {
                let mut value = self.load8(address, None);
                value |= self.load8(address + 1, None) << 8;
                value as u16
            }
            _ => 0,
        }
    }

    /// `GBAView8`.
    pub fn view8(&mut self, address: u32) -> u8 {
        match address >> BASE_OFFSET {
            0 => {
                if address < GBA_SIZE_BIOS as u32 {
                    read_u8(self.host.bios(), address)
                } else {
                    0
                }
            }
            2 | 3 | 8..=14 => self.load8(address, None) as u8,
            4..=7 => (self.view16(address) >> ((address & 1) * 8)) as u8,
            _ => 0,
        }
    }

    /// `GBAPatch32`; returns the previous word.
    pub fn patch32(&mut self, address: u32, value: u32) -> i32 {
        let mut old = -1i32;
        match address >> BASE_OFFSET {
            2 => {
                let offset = address & (GBA_SIZE_EWRAM as u32 - 4);
                old = read_u32(self.host.wram(), offset) as i32;
                write_u32(self.host.wram_mut(), offset, value);
            }
            3 => {
                let offset = address & (GBA_SIZE_IWRAM as u32 - 4);
                old = read_u32(self.host.iwram(), offset) as i32;
                write_u32(self.host.iwram_mut(), offset, value);
            }
            4 => {}
            5 => {
                let offset = address & (GBA_SIZE_PALETTE_RAM as u32 - 4);
                old = read_u32(self.host.palette(), offset) as i32;
                write_u32(self.host.palette_mut(), offset, value);
                self.host.write_palette(offset, value as u16);
                self.host.write_palette(offset + 2, (value >> 16) as u16);
            }
            6 => {
                let (offset, valid) = if address & 0x0001_FFFF < GBA_SIZE_VRAM as u32 {
                    (address & 0x0001_FFFC, true)
                } else {
                    (address & 0x0001_7FFC, true)
                };
                if valid {
                    old = read_u32(self.host.vram(), offset) as i32;
                    write_u32(self.host.vram_mut(), offset, value);
                    self.host.write_vram(offset);
                    self.host.write_vram(offset | 2);
                }
            }
            7 => {
                let offset = address & (GBA_SIZE_OAM as u32 - 4);
                old = read_u32(self.host.oam(), offset) as i32;
                write_u32(self.host.oam_mut(), offset, value);
                self.host.write_oam(offset >> 1);
                self.host.write_oam((offset + 2) >> 1);
            }
            8..=13 => {
                self.host.pristine_cow();
                let offset = address & (GBA_SIZE_ROM0 - 4);
                if offset >= self.rom_size as u32 {
                    self.rom_size = offset as usize + 4;
                    self.rom_mask = to_pow2(self.rom_size as u32) - 1;
                }
                old = read_u32(self.host.rom(), offset) as i32;
                write_u32(self.host.rom_mut(), offset, value);
            }
            14 | 15 if self.host.savedata_type() == SavedataType::Sram => {
                let offset = address & (GBA_SIZE_SRAM as u32 - 4);
                let mut word = u32::from(self.host.savedata_read_data(offset));
                word |= u32::from(self.host.savedata_read_data(offset + 1)) << 8;
                word |= u32::from(self.host.savedata_read_data(offset + 2)) << 16;
                word |= u32::from(self.host.savedata_read_data(offset + 3)) << 24;
                old = word as i32;
                self.host.savedata_write_data(offset, value as u8);
                self.host.savedata_write_data(offset + 1, (value >> 8) as u8);
                self.host.savedata_write_data(offset + 2, (value >> 16) as u8);
                self.host.savedata_write_data(offset + 3, (value >> 24) as u8);
            }
            14 | 15 => {}
            _ => {}
        }
        old
    }

    /// `GBAPatch16`; returns the previous halfword.
    pub fn patch16(&mut self, address: u32, value: u16) -> i16 {
        let mut old = -1i16;
        match address >> BASE_OFFSET {
            2 => {
                let offset = address & (GBA_SIZE_EWRAM as u32 - 2);
                old = read_u16(self.host.wram(), offset) as i16;
                write_u16(self.host.wram_mut(), offset, value);
            }
            3 => {
                let offset = address & (GBA_SIZE_IWRAM as u32 - 2);
                old = read_u16(self.host.iwram(), offset) as i16;
                write_u16(self.host.iwram_mut(), offset, value);
            }
            4 => {}
            5 => {
                let offset = address & (GBA_SIZE_PALETTE_RAM as u32 - 2);
                old = read_u16(self.host.palette(), offset) as i16;
                write_u16(self.host.palette_mut(), offset, value);
                self.host.write_palette(offset, value);
            }
            6 => {
                let offset = if address & 0x0001_FFFF < GBA_SIZE_VRAM as u32 {
                    address & 0x0001_FFFE
                } else {
                    address & 0x0001_7FFE
                };
                old = read_u16(self.host.vram(), offset) as i16;
                write_u16(self.host.vram_mut(), offset, value);
                self.host.write_vram(offset);
            }
            7 => {
                let offset = address & (GBA_SIZE_OAM as u32 - 2);
                old = read_u16(self.host.oam(), offset) as i16;
                write_u16(self.host.oam_mut(), offset, value);
                self.host.write_oam(offset >> 1);
            }
            8..=13 => {
                self.host.pristine_cow();
                let offset = address & (GBA_SIZE_ROM0 - 2);
                if offset >= self.rom_size as u32 {
                    self.rom_size = offset as usize + 2;
                    self.rom_mask = to_pow2(self.rom_size as u32) - 1;
                }
                old = read_u16(self.host.rom(), offset) as i16;
                write_u16(self.host.rom_mut(), offset, value);
            }
            14 | 15 if self.host.savedata_type() == SavedataType::Sram => {
                let offset = address & (GBA_SIZE_SRAM as u32 - 2);
                old = (u16::from(self.host.savedata_read_data(offset))
                    | (u16::from(self.host.savedata_read_data(offset + 1)) << 8))
                    as i16;
                self.host.savedata_write_data(offset, value as u8);
                self.host.savedata_write_data(offset + 1, (value >> 8) as u8);
            }
            14 | 15 => {}
            _ => {}
        }
        old
    }

    /// `GBAPatch8`; returns the previous byte.
    pub fn patch8(&mut self, address: u32, value: u8) -> i8 {
        let mut old = -1i8;
        match address >> BASE_OFFSET {
            2 => {
                let offset = address & (GBA_SIZE_EWRAM as u32 - 1);
                old = read_u8(self.host.wram(), offset) as i8;
                write_u8(self.host.wram_mut(), offset, value);
            }
            3 => {
                let offset = address & (GBA_SIZE_IWRAM as u32 - 1);
                old = read_u8(self.host.iwram(), offset) as i8;
                write_u8(self.host.iwram_mut(), offset, value);
            }
            4 => {}
            5 => {
                let offset = address & (GBA_SIZE_PALETTE_RAM as u32 - 2);
                let mut aligned = read_u16(self.host.palette(), offset);
                if address & 1 != 0 {
                    old = (aligned >> 8) as i8;
                    aligned = (aligned & 0xFF) | (u16::from(value) << 8);
                } else {
                    old = aligned as i8;
                    aligned = (aligned & 0xFF00) | u16::from(value);
                }
                write_u16(self.host.palette_mut(), offset, aligned);
                self.host.write_palette(offset, aligned);
            }
            6 => {
                let offset = if address & 0x0001_FFFF < GBA_SIZE_VRAM as u32 {
                    address & 0x0001_FFFE
                } else {
                    address & 0x0001_7FFE
                };
                let mut aligned = read_u16(self.host.vram(), offset);
                if address & 1 != 0 {
                    old = (aligned >> 8) as i8;
                    aligned = (aligned & 0xFF) | (u16::from(value) << 8);
                } else {
                    old = aligned as i8;
                    aligned = (aligned & 0xFF00) | u16::from(value);
                }
                write_u16(self.host.vram_mut(), offset, aligned);
                self.host.write_vram(offset);
            }
            7 => {
                let offset = address & (GBA_SIZE_OAM as u32 - 2);
                let mut aligned = read_u16(self.host.oam(), offset);
                if address & 1 != 0 {
                    old = (aligned >> 8) as i8;
                    aligned = (aligned & 0xFF) | (u16::from(value) << 8);
                } else {
                    old = aligned as i8;
                    aligned = (aligned & 0xFF00) | u16::from(value);
                }
                write_u16(self.host.oam_mut(), offset, aligned);
                self.host.write_oam(offset >> 1);
            }
            8..=13 => {
                self.host.pristine_cow();
                let offset = address & (GBA_SIZE_ROM0 - 2);
                if offset >= self.rom_size as u32 {
                    self.rom_size = offset as usize + 2;
                    self.rom_mask = to_pow2(self.rom_size as u32) - 1;
                }
                let byte_offset = address & (GBA_SIZE_ROM0 - 1);
                old = read_u8(self.host.rom(), byte_offset) as i8;
                write_u8(self.host.rom_mut(), byte_offset, value);
            }
            14 | 15 if self.host.savedata_type() == SavedataType::Sram => {
                let offset = address & (GBA_SIZE_SRAM as u32 - 1);
                old = self.host.savedata_read_data(offset) as i8;
                self.host.savedata_write_data(offset, value);
            }
            14 | 15 => {}
            _ => {}
        }
        old
    }

    /// `GBALoadMultiple`.
    pub fn load_multiple(
        &mut self,
        address: u32,
        mask: u32,
        direction: LsmDirection,
        cycle_counter: Option<&mut i32>,
    ) -> u32 {
        let mut offset = 4u32;
        let mut popcount = 0u32;
        let mut address = address;
        if direction.is_decrement() {
            offset = (-4i32) as u32;
            popcount = mask.count_ones();
            address = address.wrapping_sub((popcount << 2).wrapping_sub(4));
        }
        if direction.is_before() {
            address = address.wrapping_add(offset);
        }
        let address_misalign = address & 3;
        let mut region = address >> BASE_OFFSET;
        if region < GBA_REGION_SRAM as u32 {
            address &= 0xFFFF_FFFC;
        }
        let mut wait = self.waitstates_seq32[region as usize]
            - self.waitstates_nonseq32[region as usize];

        if mask == 0 {
            let value = self.load_multiple_element(region, address, &mut wait);
            self.host.set_gpr(15, value);
            wait += 16;
            address = address.wrapping_add(64);
        }
        for i in (0..16).step_by(4) {
            for j in 0..4 {
                if mask & (1 << (i + j)) != 0 {
                    let value =
                        self.load_multiple_element(region, address, &mut wait);
                    self.host.set_gpr(i + j, value);
                    wait += 1;
                    address = address.wrapping_add(4);
                }
            }
        }

        if let Some(counter) = cycle_counter {
            wait += 1;
            if address < GBA_BASE_ROM0 {
                wait = self.memory_stall(wait);
            }
            *counter += wait;
        }
        if direction.is_before() {
            address = address.wrapping_sub(offset);
        }
        if direction.is_decrement() {
            address = address.wrapping_sub((popcount << 2).wrapping_add(4));
        }
        region = address >> BASE_OFFSET;
        let _ = region;
        address | address_misalign
    }

    /// `GBAStoreMultiple`.
    pub fn store_multiple(
        &mut self,
        address: u32,
        mask: u32,
        direction: LsmDirection,
        mut cycle_counter: Option<&mut i32>,
    ) -> u32 {
        let mut offset = 4u32;
        let mut popcount = 0u32;
        let mut address = address;
        if direction.is_decrement() {
            offset = (-4i32) as u32;
            popcount = mask.count_ones();
            address = address.wrapping_sub((popcount << 2).wrapping_sub(4));
        }
        if direction.is_before() {
            address = address.wrapping_add(offset);
        }
        let address_misalign = address & 3;
        let region = address >> BASE_OFFSET;
        if region < GBA_REGION_SRAM as u32 {
            address &= 0xFFFF_FFFC;
        }
        let mut wait = self.waitstates_seq32[region as usize]
            - self.waitstates_nonseq32[region as usize];

        if mask == 0 {
            let mode = self.host.execution_mode();
            let value = self
                .host
                .pc()
                .wrapping_add(if mode == ExecutionMode::Arm { 4 } else { 2 });
            self.store_multiple_element(
                region,
                address,
                value,
                &mut wait,
                cycle_counter.as_deref_mut(),
            );
            wait += 16;
            address = address.wrapping_add(64);
        }
        for i in (0..16).step_by(4) {
            for j in 0..4 {
                if mask & (1 << (i + j)) != 0 {
                    let mut value = self.host.gpr(i + j);
                    if i + j == 15 {
                        value = value.wrapping_add(4);
                    }
                    self.store_multiple_element(
                        region,
                        address,
                        value,
                        &mut wait,
                        cycle_counter.as_deref_mut(),
                    );
                    wait += 1;
                    address = address.wrapping_add(4);
                }
            }
        }

        if let Some(counter) = cycle_counter {
            if address < GBA_BASE_ROM0 {
                wait = self.memory_stall(wait);
            }
            *counter += wait;
        }
        if direction.is_before() {
            address = address.wrapping_sub(offset);
        }
        if direction.is_decrement() {
            address = address.wrapping_sub((popcount << 2).wrapping_add(4));
        }
        address | address_misalign
    }

    fn load_multiple_element(&mut self, region: u32, address: u32, wait: &mut i32) -> u32 {
        match region {
            0 => {
                if address < GBA_SIZE_BIOS as u32 {
                    if self.active_region == GBA_REGION_BIOS {
                        read_u32(self.host.bios(), address & !3)
                    } else {
                        self.bios_prefetch
                    }
                } else {
                    self.load_bad()
                }
            }
            2 => {
                let value = read_u32(self.host.wram(), address & (GBA_SIZE_EWRAM as u32 - 4));
                *wait += self.waitstates_seq32[GBA_REGION_EWRAM as usize];
                value
            }
            3 => read_u32(self.host.iwram(), address & (GBA_SIZE_IWRAM as u32 - 4)),
            4 => {
                let masked = address & OFFSET_MASK;
                let low = self.host.io_read(masked & !3);
                let high = self.host.io_read((masked & !1) | 2);
                u32::from(low) | (u32::from(high) << 16)
            }
            5 => {
                let value = read_u32(
                    self.host.palette(),
                    address & (GBA_SIZE_PALETTE_RAM as u32 - 4),
                );
                *wait += self.waitstates_seq32[GBA_REGION_PALETTE_RAM as usize];
                value
            }
            6 => {
                let mode = self.host.display_mode();
                let mirrored = address & 0x0001_FFFF;
                let value = if mirrored >= GBA_SIZE_VRAM as u32 {
                    if (address & (GBA_SIZE_VRAM as u32 | 0x0001_4000))
                        == GBA_SIZE_VRAM as u32
                        && mode >= 3
                    {
                        0
                    } else {
                        read_u32(self.host.vram(), address & 0x0001_7FFC)
                    }
                } else {
                    read_u32(self.host.vram(), address & 0x0001_FFFC)
                };
                *wait += 1;
                if self.host.video_stall_mask() != 0
                    && mirrored
                        < if mode >= 3 { 0x0001_4000 } else { 0x0001_0000 }
                {
                    *wait += self.memory_stall_vram(*wait, 1);
                }
                value
            }
            7 => read_u32(self.host.oam(), address & (GBA_SIZE_OAM as u32 - 4)),
            8..=13 => {
                *wait += self.waitstates_seq32[region as usize];
                if (address & (GBA_SIZE_ROM0 - 4)) < self.rom_size as u32 {
                    read_u32(self.host.rom(), address & (GBA_SIZE_ROM0 - 4))
                } else if self.host.unl_type() == UnlType::Vfame {
                    self.host.vfame_pattern(address, 32)
                } else {
                    let aligned = address & !3;
                    ((aligned >> 1) & 0xFFFF)
                        | ((((aligned.wrapping_add(2)) >> 1) & 0xFFFF) << 16)
                }
            }
            14 | 15 => {
                *wait = self.waitstates_nonseq16[region as usize];
                let mut value = self.load8(address, None);
                value |= value << 8;
                value |= value << 16;
                value
            }
            _ => self.load_bad(),
        }
    }

    fn store_multiple_element(
        &mut self,
        region: u32,
        address: u32,
        value: u32,
        wait: &mut i32,
        cycle_counter: Option<&mut i32>,
    ) {
        match region {
            2 => {
                write_u32(
                    self.host.wram_mut(),
                    address & (GBA_SIZE_EWRAM as u32 - 4),
                    value,
                );
                *wait += self.waitstates_seq32[GBA_REGION_EWRAM as usize];
            }
            3 => {
                write_u32(
                    self.host.iwram_mut(),
                    address & (GBA_SIZE_IWRAM as u32 - 4),
                    value,
                );
            }
            4 => {
                self.host.io_write32(address & (OFFSET_MASK - 3), value);
            }
            5 => {
                let offset = address & (GBA_SIZE_PALETTE_RAM as u32 - 4);
                let old = read_u32(self.host.palette(), offset);
                if old != value {
                    write_u32(self.host.palette_mut(), offset, value);
                    self.host.write_palette(offset + 2, (value >> 16) as u16);
                    self.host.write_palette(offset, value as u16);
                }
                *wait += self.waitstates_seq32[GBA_REGION_PALETTE_RAM as usize];
            }
            6 => {
                let mode = self.host.display_mode();
                let mirrored = address & 0x0001_FFFF;
                let mut offset = 0;
                let mut store = true;
                if mirrored >= GBA_SIZE_VRAM as u32 {
                    if (address & (GBA_SIZE_VRAM as u32 | 0x0001_4000))
                        == GBA_SIZE_VRAM as u32
                        && mode >= 3
                    {
                        store = false;
                    } else {
                        offset = address & 0x0001_7FFC;
                    }
                } else {
                    offset = address & 0x0001_FFFC;
                }
                if store {
                    let old = read_u32(self.host.vram(), offset);
                    if old != value {
                        write_u32(self.host.vram_mut(), offset, value);
                        self.host.write_vram(offset + 2);
                        self.host.write_vram(offset);
                    }
                }
                *wait += 1;
                if self.host.video_stall_mask() != 0
                    && mirrored
                        < if mode >= 3 { 0x0001_4000 } else { 0x0001_0000 }
                {
                    *wait += self.memory_stall_vram(*wait, 1);
                }
            }
            7 => {
                let offset = address & (GBA_SIZE_OAM as u32 - 4);
                let old = read_u32(self.host.oam(), offset);
                if old != value {
                    write_u32(self.host.oam_mut(), offset, value);
                    self.host.write_oam(offset >> 1);
                    self.host.write_oam((offset >> 1) + 1);
                }
            }
            8..=13 => {
                *wait += self.waitstates_seq32[region as usize];
                if self.host.matrix_size() != 0 && (address & 0x01FF_FF00) == 0x0080_0100 {
                    self.host.matrix_write(address & 0x3C, value);
                }
            }
            14 | 15 => {
                let byte = (value >> (8 * (address & 3))) as u8;
                self.store8(address, byte, cycle_counter);
            }
            _ => {}
        }
    }

    /// `GBAMemoryStall`: the ROM prefetch model.
    pub fn memory_stall(&mut self, mut wait: i32) -> i32 {
        if self.active_region < GBA_REGION_ROM0 || !self.prefetch {
            return wait;
        }
        let mut previous_loads = 0i32;
        let distance = self.last_prefetched_pc.wrapping_sub(self.host.pc());
        let mut max_loads = 8i32;
        if distance < 16 {
            previous_loads = (distance >> 1) as i32;
            max_loads -= previous_loads;
        }
        let sequential = self.host.active_seq_cycles16();
        let mut stall = sequential + 1;
        let mut loads = 1i32;
        while stall < wait && loads < max_loads {
            stall += sequential;
            loads += 1;
        }
        self.last_prefetched_pc = self
            .host
            .pc()
            .wrapping_add((2 * (loads + previous_loads - 1)) as u32);
        if stall > wait {
            wait = stall;
        }
        wait -= self.host.active_nonseq_cycles16() - sequential;
        wait -= stall;
        wait
    }

    /// `GBAMemoryStallVRAM`.
    pub fn memory_stall_vram(&mut self, wait: i32, mut extra: i32) -> i32 {
        let until = self.host.video_event_until();
        let period = (-until) & 0x1F;
        let mut stall = until;
        let mask = self.host.video_stall_mask();
        for i in 0..16 {
            if STALL_LUT[((period + i) & 0x1F) as usize] as u32 & mask == 0 {
                if extra == 0 {
                    stall = i;
                    break;
                }
                extra -= 1;
            }
        }
        stall -= wait;
        stall.max(0)
    }

    /// `GBASetActiveRegion`, without the CPU's idle-loop analyzer.
    ///
    /// Returns the active region after the call (`-1` for an invalid address). The host receives
    /// the region's fast-path mask, access source and active cycles; the BIOS prefetch latch and
    /// `memory.activeRegion` are updated exactly as in C.
    pub fn select_active_region(&mut self, address: u32) -> i32 {
        let new_region = (address >> BASE_OFFSET) as i32;
        self.last_prefetched_pc = 0;
        if new_region == self.active_region {
            let thumb = self.host.execution_mode() == ExecutionMode::Thumb;
            if thumb {
                self.active_mask |= 2;
            } else {
                self.active_mask &= !3;
            }
            self.host.set_active_mask(self.active_mask);
            if new_region < GBA_REGION_ROM0
                || (address & (GBA_SIZE_ROM0 - 1)) < self.rom_size as u32
            {
                return self.active_region;
            }
        }
        if self.active_region == GBA_REGION_BIOS {
            self.bios_prefetch = self.host.prefetch(1);
        }
        let mut mask;
        let source;
        match new_region {
            0 => {
                source = AccessSource::System;
                mask = GBA_SIZE_BIOS as u32 - 1;
            }
            2 => {
                source = AccessSource::Program;
                mask = GBA_SIZE_EWRAM as u32 - 1;
            }
            3 => {
                source = AccessSource::Program;
                mask = GBA_SIZE_IWRAM as u32 - 1;
            }
            5 => {
                source = AccessSource::Program;
                mask = GBA_SIZE_PALETTE_RAM as u32 - 1;
            }
            6 => {
                source = AccessSource::Program;
                mask = if address & 0x10000 != 0 {
                    0x7FFF
                } else {
                    0xFFFF
                };
            }
            7 => {
                source = AccessSource::Program;
                mask = GBA_SIZE_OAM as u32 - 1;
            }
            8..=13 => {
                source = AccessSource::Program;
                mask = self.rom_mask;
                if (address & (GBA_SIZE_ROM0 - 1)) < self.rom_size as u32 {
                    // In-bounds: use the ROM mask.
                } else if (address & 0x00FF_FFFE) == AGB_PRINT_FLUSH_ADDR
                    && self.agb_print_protect == 0x20
                {
                    mask = 3;
                } else {
                    self.active_region = -1;
                    self.active_mask = 0;
                    self.host.set_active_mask(0);
                    self.host.core_crashed();
                    return -1;
                }
            }
            _ => {
                self.active_region = -1;
                self.active_mask = 0;
                self.host.set_active_mask(0);
                self.host.core_crashed();
                return -1;
            }
        }
        self.active_region = new_region;
        let thumb = self.host.execution_mode() == ExecutionMode::Thumb;
        mask &= (-(if thumb { 2i32 } else { 4i32 })) as u32;
        self.active_mask = mask;
        self.host.set_access_source(source);
        self.host.set_active_mask(mask);
        let seq32 = self.waitstates_seq32[new_region as usize];
        let seq16 = self.waitstates_seq16[new_region as usize];
        let nonseq32 = self.waitstates_nonseq32[new_region as usize];
        let nonseq16 = self.waitstates_nonseq16[new_region as usize];
        self.host
            .set_active_cycles(seq32, seq16, nonseq32, nonseq16);
        self.active_region
    }

    /// `GBAAdjustWaitstates`.
    pub fn adjust_waitstates(&mut self, parameters: u16) {
        let sram = (parameters & 0x0003) as usize;
        let ws0 = ((parameters & 0x000C) >> 2) as usize;
        let ws0seq = ((parameters & 0x0010) >> 4) as usize;
        let ws1 = ((parameters & 0x0060) >> 5) as usize;
        let ws1seq = ((parameters & 0x0080) >> 7) as usize;
        let ws2 = ((parameters & 0x0300) >> 8) as usize;
        let ws2seq = ((parameters & 0x0400) >> 10) as usize;
        let prefetch = parameters & 0x4000 != 0;

        for region in [GBA_REGION_SRAM, 0xF] {
            let region = region as usize;
            self.waitstates_nonseq16[region] = GBA_ROM_WAITSTATES[sram];
            self.waitstates_seq16[region] = GBA_ROM_WAITSTATES[sram];
            self.waitstates_nonseq32[region] = 2 * GBA_ROM_WAITSTATES[sram] + 1;
            self.waitstates_seq32[region] = 2 * GBA_ROM_WAITSTATES[sram] + 1;
        }

        for (base, ws, seq_index) in [
            (8usize, ws0, ws0seq),
            (0xA, ws1, ws1seq + 2),
            (0xC, ws2, ws2seq + 4),
        ] {
            for region in [base, base + 1] {
                self.waitstates_nonseq16[region] = GBA_ROM_WAITSTATES[ws];
                self.waitstates_seq16[region] = GBA_ROM_WAITSTATES_SEQ[seq_index];
            }
        }
        for base in [8usize, 0xA, 0xC] {
            for region in [base, base + 1] {
                self.waitstates_nonseq32[region] = self.waitstates_nonseq16[region]
                    + 1
                    + self.waitstates_seq16[region];
                self.waitstates_seq32[region] = 2 * self.waitstates_seq16[region] + 1;
            }
        }

        self.prefetch = prefetch;
        if (0..256).contains(&self.active_region) {
            let region = self.active_region as usize;
            self.host.set_active_cycles(
                self.waitstates_seq32[region],
                self.waitstates_seq16[region],
                self.waitstates_nonseq32[region],
                self.waitstates_nonseq16[region],
            );
        }

        if self.agb_print_buffer_backup.is_some() {
            self.host.pristine_cow();
            let phi = (parameters >> 11) & 3;
            let base = self.agb_print_base;
            if phi == 3 {
                if let Some(buffer) = self.agb_print_buffer.as_deref() {
                    let offset = ((AGB_PRINT_TOP | base) & !3) as usize;
                    self.host.rom_mut()[offset..offset + GBA_SIZE_AGB_PRINT]
                        .copy_from_slice(buffer);
                }
                write_u16(
                    self.host.rom_mut(),
                    AGB_PRINT_PROTECT | base,
                    self.agb_print_protect,
                );
                self.store_agb_backup_ctx(base, self.agb_print_ctx);
                write_u32(
                    self.host.rom_mut(),
                    AGB_PRINT_FLUSH_ADDR | base,
                    AGB_PRINT_FUNC,
                );
            } else if let Some(buffer) = self.agb_print_buffer_backup.as_deref() {
                let offset = ((AGB_PRINT_TOP | base) & !3) as usize;
                self.host.rom_mut()[offset..offset + GBA_SIZE_AGB_PRINT]
                    .copy_from_slice(buffer);
                write_u16(
                    self.host.rom_mut(),
                    AGB_PRINT_PROTECT | base,
                    self.agb_print_protect_backup,
                );
                self.store_agb_backup_ctx(base, self.agb_print_ctx_backup);
                write_u32(
                    self.host.rom_mut(),
                    AGB_PRINT_FLUSH_ADDR | base,
                    self.agb_print_func_backup,
                );
            }
        }

        if self.host.performing_dma() != 0 {
            self.host.dma_recalculate_cycles();
        }
    }

    fn store_agb_backup_ctx(&mut self, base: u32, ctx: PrintContext) {
        write_u16(
            self.host.rom_mut(),
            AGB_PRINT_STRUCT | base,
            ctx.request,
        );
        write_u16(
            self.host.rom_mut(),
            (AGB_PRINT_STRUCT | base) + 2,
            ctx.bank,
        );
        write_u16(
            self.host.rom_mut(),
            (AGB_PRINT_STRUCT | base) + 4,
            ctx.get,
        );
        write_u16(
            self.host.rom_mut(),
            (AGB_PRINT_STRUCT | base) + 6,
            ctx.put,
        );
    }

    /// `GBAAdjustEWRAMWaitstates`.
    pub fn adjust_ewram_waitstates(&mut self, parameters: u16) {
        let wait = 15 - i32::from((parameters >> 8) & 0xF);
        if wait == 0 {
            // The C code logs and refuses to set EWRAM to zero waitstates.
            return;
        }
        let region = GBA_REGION_EWRAM as usize;
        self.waitstates_nonseq16[region] = wait;
        self.waitstates_seq16[region] = wait;
        self.waitstates_nonseq32[region] = 2 * wait + 1;
        self.waitstates_seq32[region] = 2 * wait + 1;
        if (0..256).contains(&self.active_region) {
            let active = self.active_region as usize;
            self.host.set_active_cycles(
                self.waitstates_seq32[active],
                self.waitstates_seq16[active],
                self.waitstates_nonseq32[active],
                self.waitstates_nonseq16[active],
            );
        }
    }

    /// `GBAPrintFlush`.
    pub fn print_flush(&mut self) {
        if self.agb_print_buffer.is_none() {
            return;
        }
        let mut output = [0u8; 0x101];
        let mut index = 0usize;
        while self.agb_print_ctx.get != self.agb_print_ctx.put && index < 0x100 {
            let address = u32::from(self.agb_print_ctx.get) & !1;
            let mut value = read_u16(
                self.agb_print_buffer.as_deref().unwrap_or(&[]),
                address,
            );
            if self.agb_print_ctx.get & 1 != 0 {
                value >>= 8;
            } else {
                value &= 0xFF;
            }
            output[index] = value as u8;
            output[index + 1] = 0;
            self.agb_print_ctx.get = self.agb_print_ctx.get.wrapping_add(1);
            index += 1;
        }
        let stored = self.agb_print_ctx.get;
        self.agb_print_store(
            (AGB_PRINT_STRUCT + 4) | self.agb_print_base,
            stored,
        );
        self.host.debug_print(&output[..index]);
    }

    fn agb_print_store(&mut self, address: u32, value: u16) {
        let print_address = address & OFFSET_MASK;
        if print_address < AGB_PRINT_TOP {
            if let Some(buffer) = self.agb_print_buffer.as_mut() {
                write_u16(buffer, address & (GBA_SIZE_AGB_PRINT as u32 - 2), value);
            }
        } else if (address & 0x00FF_FFF8) == AGB_PRINT_STRUCT {
            let index = ((address & 7) >> 1) as usize;
            self.agb_print_ctx.set_word(index, value);
        }
        if self.rom_size == GBA_SIZE_ROM0 as usize {
            self.host.pristine_cow();
            write_u16(
                self.host.rom_mut(),
                address & (GBA_SIZE_ROM0 - 2),
                value,
            );
        } else if self.agb_print_ctx.bank == 0xFD
            && self.rom_size >= GBA_SIZE_ROM0 as usize / 2
        {
            self.host.pristine_cow();
            write_u16(
                self.host.rom_mut(),
                address & (GBA_SIZE_ROM0 / 2 - 2),
                value,
            );
        }
    }

    fn agb_print_load(&mut self, address: u32) -> u16 {
        let mut value = (address >> 1) as u16;
        if address < AGB_PRINT_TOP {
            if let Some(buffer) = self.agb_print_buffer.as_deref() {
                value = read_u16(buffer, address & (GBA_SIZE_AGB_PRINT as u32 - 1));
            }
        } else if (address & 0x00FF_FFF8) == AGB_PRINT_STRUCT {
            value = self
                .agb_print_ctx
                .word(((address & 7) >> 1) as usize);
        }
        value
    }
}
