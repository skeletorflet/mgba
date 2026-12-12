//! The GBA machine: `struct GBA` and the unit integration.
//!
//! [`GbaSystem`] owns a [`gba_memory::Memory`] bus whose host is [`SystemHost`]. The host holds
//! the region buffers, the ported I/O register storage, the CPU frame and the unit objects. Unit
//! callbacks need `&mut` access to both the unit and the host, which safe Rust cannot express
//! through two fields at once; the unit objects therefore live in an `Rc<RefCell<Units>>` and
//! every callback takes the unit out, runs it against the host, and puts it back. That is the
//! same aliasing the C code has through `gba->unit` pointers, without `unsafe`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use arm_core::{Arm, ExecutionMode, InterruptHandler, LsmDirection, PrivilegeMode};
use gba_audio::{Audio, AudioEvent, AudioHost, StereoSample};
use gba_cart_hardware::{
    HW_GPIO, HW_RTC, HW_TILT, Hardware as CartHardware, Host as CartHost, Matrix, UnlCart,
    UnlCartType,
};
use gba_dma::{Dma, SavedataKind};
use gba_ereader::{Ereader, HW_EREADER};
use gba_io::{Io, IoHost, RegisterHost};
use gba_memory::{
    AccessSource as MemoryAccessSource, Memory, MemoryHost, SavedataType as MemorySavedataType,
};
use gba_savedata::{SaveData, SaveHost, SavedataType};
use gba_sio::{GBA_IRQ_SIO, Sio, SioHost, SioMode, SioRegister};
use gba_timer::{TimerHost, TimerRegister, Timers};
use gba_video::{Video, VideoHost};
use sio_drivers::link::{GBA_IO_WORDS, GbaLinkHost, GbaLinkSnapshot};

use crate::renderer::{SoftwareRenderer, VideoMemoryUpdates};
use crate::serial::{SerialDriverHandle, SerialEffects, SerialSnapshot};
use crate::util::{crc32, popcount32, to_pow2};
use crate::vfs::File;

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
/// Size of the VRAM backing range (`memory.c` masks up to `0x1FFFC`).
pub const GBA_SIZE_VRAM_BACKING: usize = 0x2_0000;
/// `GBA_SIZE_OAM`.
pub const GBA_SIZE_OAM: usize = 0x400;
/// `GBA_SIZE_ROM0`.
pub const GBA_SIZE_ROM0: usize = 0x0200_0000;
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
/// `GBA_ARM7TDMI_FREQUENCY`.
pub const GBA_ARM7TDMI_FREQUENCY: i32 = 0x100_0000;
/// `GBA_IRQ_DELAY`.
pub const GBA_IRQ_DELAY: i32 = 7;
/// `GBA_IRQ_GAMEPAK`.
pub const GBA_IRQ_GAMEPAK: u8 = 0xD;
/// The luminance a board with no installed source reports.
///
/// The C GUI runner always installs a `GBALuminanceSource` whose level-zero `_readLux` is
/// `0xFF - 0x16`; a core without a source therefore reads like that default sensor.
pub const GBA_DEFAULT_LUMINANCE: u8 = 0xFF - 0x16;
/// `LOGO_CRC32`: the CRC32 of the BIOS logo bytes.
pub const LOGO_CRC32: u32 = 0xD0BE_B55E;

const GBA_REG_DISPCNT: usize = 0x000 >> 1;
const GBA_REG_VCOUNT: usize = 0x006 >> 1;
const GBA_REG_IE: usize = 0x200 >> 1;
const GBA_REG_IF: usize = 0x202 >> 1;
const GBA_REG_IME: usize = 0x208 >> 1;
const GBA_REG_POSTFLG: usize = 0x300 >> 1;
const GBA_REG_SOUNDCNT_X: usize = 0x084 >> 1;

const GBA_BASE_ROM0: u32 = 0x0800_0000;
const GBA_BASE_EWRAM: u32 = 0x0200_0000;
const GBA_BASE_IWRAM: u32 = 0x0300_0000;
const GBA_BASE_IO: u32 = 0x0400_0000;
const GBA_BASE_PALETTE_RAM: u32 = 0x0500_0000;
const GBA_BASE_VRAM: u32 = 0x0600_0000;
const GBA_BASE_OAM: u32 = 0x0700_0000;
const GBA_BASE_ROM1: u32 = 0x0900_0000;
const GBA_BASE_ROM2: u32 = 0x0A00_0000;
const GBA_BASE_SRAM: u32 = 0x0E00_0000;

/// `GBA_REGION_BIOS`: the region id `memory.activeRegion` holds while the BIOS is mapped.
pub(crate) const GBA_REGION_BIOS: i32 = 0;

const GBA_SP_BASE_SYSTEM: u32 = 0x0300_7F00;
const GBA_SP_BASE_IRQ: u32 = 0x0300_7FA0;
const GBA_SP_BASE_SUPERVISOR: u32 = 0x0300_7FE0;
const BASE_RESET: u32 = 0;
const WORD_SIZE_ARM: u32 = 4;
const WORD_SIZE_THUMB: u32 = 2;

/// A peripheral handle. The C core stores an untyped pointer; Rust callers store a stable
/// identifier for the attached device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeripheralHandle(pub usize);

/// `struct mRotationSource`: the host's tilt/gyro source (`gba->rotationSource`).
///
/// The C core calls the function pointers directly. This is the seam a frontend implements to
/// feed a controller or a synthetic device; [`crate::GbaSystem::set_rotation_source`] installs
/// one.
pub trait RotationSource {
    /// `mRotationSource::sample`, called by the cartridge GPIO handler before a read.
    fn sample(&mut self) {}
    /// `mRotationSource::readTiltX`.
    fn read_tilt_x(&mut self) -> i32;
    /// `mRotationSource::readTiltY`.
    fn read_tilt_y(&mut self) -> i32;
    /// `mRotationSource::readGyroZ`.
    fn read_gyro_z(&mut self) -> i32;
}

/// `struct GBALuminanceSource`: the host's solar sensor (`gba->luminanceSource`).
///
/// `sample` mirrors the optional `GBALuminanceSource::sample` hook and `read_luminance`
/// mirrors `readLuminance`; the cartridge GPIO handler samples before every light-sensor read.
/// [`crate::GbaSystem::set_luminance_source`] installs one.
pub trait LuminanceSource {
    /// `GBALuminanceSource::sample`, called before a reading when the source supplies it.
    fn sample(&mut self) {}
    /// `GBALuminanceSource::readLuminance`.
    fn read_luminance(&mut self) -> u8;
}

/// `struct mRumble`: the host's rumble sink (`gba->rumble`).
///
/// `set_rumble` mirrors `mRumble::setRumble` (enable state plus the cycles since the last call);
/// `integrate` mirrors `mRumble::integrate`, called once per emulated frame.
pub trait Rumble {
    /// `mRumble::setRumble`.
    fn set_rumble(&mut self, enable: bool, since_last: u32);
    /// `mRumble::integrate`.
    fn integrate(&mut self, period: u32) {
        let _ = period;
    }
}

/// The machine information `mCore::getGameInfo` fills.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameInfo {
    /// `title[17]`.
    pub title: [u8; 17],
    /// `system[4]`, always `b"AGB"`.
    pub system: [u8; 4],
    /// `code[5]`.
    pub code: [u8; 5],
    /// `maker[3]`.
    pub maker: [u8; 3],
    /// Cartridge version.
    pub version: u8,
}

/// An entry in the core's video/timing event trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameEvent {
    /// `GBAFrameStarted`.
    FrameStarted,
    /// `GBAFrameEnded`.
    FrameEnded,
    /// `mCoreSyncPostFrame`.
    PostFrame,
    /// `GBAInterrupt`.
    Interrupt,
    /// A scheduled IRQ reached the CPU.
    Irq {
        /// `GBA_IRQ_*`.
        irq: u8,
        /// The cycle the event fired.
        at: i32,
    },
}

/// The `mTiming` scheduler state used by the board.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    /// `mTiming::masterCycles`.
    pub master_cycles: u32,
    /// `mTiming::relativeCycles` (the CPU cycle offset).
    pub relative_cycles: i32,
    /// `mTiming::globalCycles`.
    pub global_cycles: u64,
}

impl Clock {
    /// `mTimingCurrentTime`.
    #[must_use]
    pub const fn current_time(self) -> i32 {
        self.master_cycles.wrapping_add(self.relative_cycles as u32) as i32
    }

    /// Advances the master clock.
    pub fn advance(&mut self, cycles: i32) {
        self.master_cycles = self.master_cycles.wrapping_add(cycles as u32);
        self.global_cycles = self.global_cycles.wrapping_add(cycles as u64);
    }
}

/// The unit objects, taken out of the `RefCell` while a callback runs.
#[derive(Default)]
pub struct Units {
    pub video: Option<Video<SoftwareRenderer>>,
    pub audio: Option<Audio>,
    pub timers: Option<Timers>,
    pub dma: Option<Dma>,
    pub sio: Option<Sio>,
    pub savedata: Option<SaveData>,
}

/// `struct ARMInterruptHandler` for the standalone CPU frame held by the host.
struct NullIrq;
impl InterruptHandler for NullIrq {}

/// Placeholder `struct ARMMemory` for the board's CPU frame.
///
/// The real callbacks are [`crate::bus::BusMemory`]; this frame cannot own them because the bus
/// owns the host that owns the frame. It carries the register/banked state, and the board
/// replays the reset pipeline (`ARMWritePC`) and every instruction fetch through the bus, so no
/// load or store is ever served here.
struct NullMemory;
impl arm_core::Memory for NullMemory {
    fn load32(&mut self, _address: u32, _cycles: Option<&mut i32>) -> u32 {
        0
    }
    fn load16(&mut self, _address: u32, _cycles: Option<&mut i32>) -> u32 {
        0
    }
    fn load8(&mut self, _address: u32, _cycles: Option<&mut i32>) -> u32 {
        0
    }
    fn store32(&mut self, _address: u32, _value: i32, _cycles: Option<&mut i32>) {}
    fn store16(&mut self, _address: u32, _value: i16, _cycles: Option<&mut i32>) {}
    fn store8(&mut self, _address: u32, _value: i8, _cycles: Option<&mut i32>) {}
    fn load_multiple(
        &mut self,
        _base_address: u32,
        _mask: i32,
        _direction: LsmDirection,
        _cycles: Option<&mut i32>,
    ) -> u32 {
        0
    }
    fn store_multiple(
        &mut self,
        _base_address: u32,
        _mask: i32,
        _direction: LsmDirection,
        _cycles: Option<&mut i32>,
    ) {
    }
    fn active_mask(&self) -> u32 {
        0
    }
    fn active_seq_cycles32(&self) -> u32 {
        0
    }
    fn active_seq_cycles16(&self) -> u32 {
        0
    }
    fn active_nonseq_cycles32(&self) -> u32 {
        0
    }
    fn active_nonseq_cycles16(&self) -> u32 {
        0
    }
    fn set_active_region(&mut self, _address: u32) {}
    fn load_active32(&mut self, _address: u32) -> u32 {
        0
    }
    fn load_active16(&mut self, _address: u32) -> u32 {
        0
    }
    fn set_thumb_mode(&mut self, _thumb: bool) {}
    fn stall(&mut self, _wait: i32) -> i32 {
        0
    }
    fn access_source(&self) -> arm_core::AccessSource {
        arm_core::AccessSource::Unknown
    }
    fn set_access_source(&mut self, _source: arm_core::AccessSource) {}
}

/// A DMA control-register write that arrived while the DMA unit was busy transferring.
///
/// The transfer owns the [`Dma`] value for the duration of [`Dma::event`], so a bus store into
/// `DMAxSAD`/`DAD`/`CNT_HI` cannot run the unit's write handler immediately. The host records
/// the write here and the board replays it on the same [`Dma`] once the transfer returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingDmaWrite {
    /// `GBADMAWriteSAD`.
    Source(usize, u32),
    /// `GBADMAWriteDAD`.
    Destination(usize, u32),
    /// `GBADMAWriteCNT_HI`.
    Control(usize, u16),
}

/// `struct GBA` storage plus the machine services the units call.
pub struct SystemHost {
    /// `gba->cpu`.
    pub cpu: Arm,
    /// `memory.bios`.
    pub bios: Vec<u8>,
    /// Whether a BIOS file is loaded (`gba->biosVf != NULL`).
    pub bios_loaded: bool,
    /// `memory.wram`.
    pub wram: Vec<u8>,
    /// `memory.iwram`.
    pub iwram: Vec<u8>,
    /// `video.palette`.
    pub pram: Vec<u8>,
    /// `video.vram` (backed by 128 KiB so the OBJ mirror is addressable).
    pub vram: Vec<u8>,
    /// `video.oam.raw`.
    pub oam: Vec<u8>,
    /// Video-memory writes the renderer has not observed yet.
    pub renderer_updates: VideoMemoryUpdates,
    /// `memory.rom`.
    pub rom: Vec<u8>,
    /// `memory.activeRegion`, mirrored from the bus by [`crate::bus::BusMemory`]. The I/O unit
    /// reads it for the BIOS-only register checks (`gba->memory.activeRegion ==
    /// GBA_REGION_BIOS`); `-1` means no region is selected.
    pub active_region: i32,
    /// `cpu->memory.activeRegion` resolved to a region id. `GBAMemoryReset` clears
    /// `memory.activeRegion` but leaves the CPU's active pointer mapped, so this survives a
    /// reset; [`crate::bus::BusMemory`] fetches from it.
    pub fetch_region: i32,
    /// `memory.romSize`.
    pub rom_size: usize,
    /// `memory.romMask`.
    pub rom_mask: u32,
    /// `gba->pristineRomSize`.
    pub pristine_size: usize,
    /// `gba->yankedRomSize`: the size a yanked cartridge restores on reset.
    pub yanked_rom_size: usize,
    /// `gba->isPristine`.
    pub is_pristine: bool,
    /// `gba->romCrc32`.
    pub rom_crc32: u32,
    /// `memory.io` storage (`struct RegisterHost`).
    pub io: RegisterHost,
    /// The unit objects.
    pub units: Rc<RefCell<Units>>,
    /// `gba->timing`.
    pub clock: Clock,
    /// `gba->keysActive`.
    pub keys_active: u16,
    /// `gba->keysLast`.
    pub keys_last: u16,
    /// `gba->allowOpposingDirections`.
    pub allow_opposing_directions: bool,
    /// `gba->memory.hw`: GPIO pins, RTC and the sensor devices.
    pub cart_hw: CartHardware,
    /// `gba->memory.ereader`: the e-Reader serial state machine and dot-code buffer.
    pub ereader: Ereader,
    /// `gba->memory.matrix`.
    pub matrix: Matrix,
    /// `gba->memory.unl`.
    pub cart_unl: UnlCart,
    /// The pristine cartridge file, when it can differ from [`Self::rom`] (`romVf`).
    pub rom_file: Vec<u8>,
    /// `gba->idleLoop`.
    pub idle_loop: u32,
    /// `gba->idleOptimization`.
    pub idle_optimization: i32,
    /// `gba->vbaBugCompat`.
    pub vba_bug_compat: bool,
    /// `gba->memory.savedata` medium bytes.
    pub save: Vec<u8>,
    /// Whether a save medium is attached.
    pub save_present: bool,
    /// Whether the medium is mapped writable.
    pub save_writeable: bool,
    /// `state.savedata` state snapshot pending a save.
    pub video_events: Vec<FrameEvent>,
    /// `state.audio` events pending a save.
    pub audio_buffer: Vec<StereoSample>,
    /// Pending audio event deadlines (`mTimingEvent::when`).
    pub audio_events: [Option<i32>; 2],
    /// Pending IRQ event deadline (`irqEvent.when`).
    pub irq_pending: Option<i32>,
    /// Pending DMA event deadline (`memory.dmaEvent.when`).
    pub dma_event_at: Option<i32>,
    /// Pending SIO event deadline (`sio.completeEvent.when`).
    pub sio_event_at: Option<i32>,
    /// Pending SIO driver event deadline (`driver->event.when`).
    pub sio_driver_event_at: Option<i32>,
    /// The installed serial driver's machine-side host, when it is a lockstep peer.
    pub sio_link: Option<GbaLinkHost>,
    /// The installed serial driver's machine-side host, when it is an external driver
    /// (Dolphin, Game Boy Player).
    pub sio_external: Option<SerialDriverHandle>,
    /// `gba->bus`.
    pub bus: u32,
    /// `gba->dmaPC`.
    pub dma_pc: u32,
    /// `gba->performingDMA`.
    pub performing_dma: i32,
    /// Control-register writes that arrived while [`Self::units`]' DMA unit was mid-transfer.
    pub(crate) pending_dma_writes: Vec<PendingDmaWrite>,
    /// `gba->cpuBlocked`.
    pub cpu_blocked: bool,
    /// `gba->haltPending`.
    pub halt_pending: bool,
    /// `cpu->halted`.
    pub halted: bool,
    /// `cpu->stopped` equivalent (`GBAStop`).
    pub stopped: bool,
    /// `cpu->memory.accessSource`.
    pub access_source: MemoryAccessSource,
    /// The four active waitstate fields mirrored from the bus.
    pub active_cycles: [i32; 4],
    /// `memory.activeMask`.
    pub active_mask: u32,
    /// `gba->debug`.
    pub debug: bool,
    /// `gba->debugString`.
    pub debug_string: [u8; 0x100],
    /// Waitstate parameters written through the I/O hook, drained into the bus by the system.
    pub pending_waitstates: Option<u16>,
    /// EWRAM waitstate parameters, drained like [`Self::pending_waitstates`].
    pub pending_ewram_waitstates: Option<u16>,
    /// `gba->earlyExit`.
    pub early_exit: bool,
    /// `gba->biosStall`.
    pub bios_stall: u32,
    /// `gba->lastRumble`.
    pub last_rumble: i32,
    /// `gba->biosChecksum`.
    pub bios_checksum: u32,
    /// `gba->rotationSource` handle.
    pub rotation_source: Option<PeripheralHandle>,
    /// `gba->luminanceSource` handle.
    pub luminance_source: Option<PeripheralHandle>,
    /// `gba->rumble` handle.
    pub rumble: Option<PeripheralHandle>,
    /// `gba->rotationSource`: the ported rotation source installed by the host.
    pub rotation: Option<Box<dyn RotationSource>>,
    /// `gba->luminanceSource`: the ported solar sensor installed by the host.
    pub luminance: Option<Box<dyn LuminanceSource>>,
    /// `gba->rumble`: the ported rumble sink installed by the host.
    pub rumble_sink: Option<Box<dyn Rumble>>,
    /// `gba->memory.savedata.dust` deadline.
    pub dust_at: Option<i32>,
}

impl SystemHost {
    /// Fills a zeroed `struct GBA` with the HLE BIOS and the `GBAMemoryInit` defaults.
    #[must_use]
    pub fn new() -> Self {
        let renderer_updates = VideoMemoryUpdates::new();
        let units = Units {
            video: Some(Video::new(SoftwareRenderer::with_updates(
                renderer_updates.clone(),
            ))),
            audio: Some(Audio::new(gba_audio::GBA_AUDIO_SAMPLES)),
            timers: Some(Timers::new()),
            dma: Some(Dma::new()),
            sio: Some(Sio::new()),
            savedata: Some(SaveData::new()),
        };
        let mut host = Self {
            cpu: Arm::new(NullMemory, NullIrq),
            bios: gba_hle_bios(),
            bios_loaded: false,
            wram: vec![0; GBA_SIZE_EWRAM],
            iwram: vec![0; GBA_SIZE_IWRAM],
            pram: vec![0; GBA_SIZE_PALETTE_RAM],
            vram: vec![0; GBA_SIZE_VRAM_BACKING],
            oam: vec![0; GBA_SIZE_OAM],
            renderer_updates,
            rom: Vec::new(),
            active_region: -1,
            fetch_region: -1,
            rom_size: 0,
            rom_mask: 0,
            pristine_size: 0,
            yanked_rom_size: 0,
            is_pristine: false,
            rom_crc32: 0,
            io: RegisterHost::new(),
            units: Rc::new(RefCell::new(units)),
            clock: Clock::default(),
            keys_active: 0,
            keys_last: 0x400,
            allow_opposing_directions: true,
            cart_hw: CartHardware::new(),
            ereader: Ereader::new(),
            matrix: Matrix::default(),
            cart_unl: UnlCart::default(),
            rom_file: Vec::new(),
            idle_loop: 0xFFFF_FFFF,
            idle_optimization: gba_overrides::IDLE_LOOP_REMOVE,
            vba_bug_compat: false,
            save: Vec::new(),
            save_present: false,
            save_writeable: false,
            video_events: Vec::new(),
            audio_buffer: Vec::new(),
            audio_events: [None; 2],
            irq_pending: None,
            dma_event_at: None,
            sio_event_at: None,
            sio_driver_event_at: None,
            sio_link: None,
            sio_external: None,
            bus: 0,
            dma_pc: 0,
            performing_dma: 0,
            pending_dma_writes: Vec::new(),
            cpu_blocked: false,
            halt_pending: false,
            halted: false,
            stopped: false,
            access_source: MemoryAccessSource::Unknown,
            active_cycles: [0; 4],
            active_mask: 0,
            debug: false,
            debug_string: [0; 0x100],
            pending_waitstates: None,
            pending_ewram_waitstates: None,
            early_exit: false,
            bios_stall: 0,
            last_rumble: 0,
            bios_checksum: gba_bios_checksum(&gba_hle_bios()),
            rotation_source: None,
            luminance_source: None,
            rumble: None,
            rotation: None,
            luminance: None,
            rumble_sink: None,
            dust_at: None,
        };
        host.io.set_has_bios_file(false);
        host.bios_checksum = gba_bios_checksum(&host.bios);
        host
    }

    /// `GBAMemoryInit`'s visible part: the initial I/O values and waitstates.
    pub fn init_io(&mut self) {
        self.io.set_has_bios_file(self.bios_loaded);
        self.io.set_vcount(0);
        Io::init(self);
    }

    /// Takes a unit out of [`Self::units`].
    fn take_video(&self) -> Video<SoftwareRenderer> {
        self.units
            .borrow_mut()
            .video
            .take()
            .expect("video unit is installed")
    }

    fn put_video(&self, video: Video<SoftwareRenderer>) {
        self.units.borrow_mut().video = Some(video);
    }

    fn take_audio(&self) -> Audio {
        self.units
            .borrow_mut()
            .audio
            .take()
            .expect("audio unit is installed")
    }

    fn put_audio(&self, audio: Audio) {
        self.units.borrow_mut().audio = Some(audio);
    }

    fn take_timers(&self) -> Timers {
        self.units
            .borrow_mut()
            .timers
            .take()
            .expect("timer unit is installed")
    }

    fn put_timers(&self, timers: Timers) {
        self.units.borrow_mut().timers = Some(timers);
    }

    fn take_dma(&self) -> Dma {
        self.units
            .borrow_mut()
            .dma
            .take()
            .expect("DMA unit is installed")
    }

    fn put_dma(&self, dma: Dma) {
        self.units.borrow_mut().dma = Some(dma);
    }

    fn take_sio(&self) -> Sio {
        self.units
            .borrow_mut()
            .sio
            .take()
            .expect("SIO unit is installed")
    }

    fn put_sio(&self, sio: Sio) {
        self.units.borrow_mut().sio = Some(sio);
    }

    fn take_savedata(&self) -> SaveData {
        self.units
            .borrow_mut()
            .savedata
            .take()
            .expect("savedata unit is installed")
    }

    fn put_savedata(&self, savedata: SaveData) {
        self.units.borrow_mut().savedata = Some(savedata);
    }

    pub(crate) fn with_video<R>(
        &mut self,
        f: impl FnOnce(&mut Video<SoftwareRenderer>, &mut Self) -> R,
    ) -> R {
        let mut video = self.take_video();
        let result = f(&mut video, self);
        self.put_video(video);
        result
    }

    pub(crate) fn with_audio<R>(&mut self, f: impl FnOnce(&mut Audio, &mut Self) -> R) -> R {
        let mut audio = self.take_audio();
        let result = f(&mut audio, self);
        self.put_audio(audio);
        result
    }

    pub(crate) fn with_timers<R>(&mut self, f: impl FnOnce(&mut Timers, &mut Self) -> R) -> R {
        let mut timers = self.take_timers();
        let result = f(&mut timers, self);
        self.put_timers(timers);
        result
    }

    pub(crate) fn with_dma<R>(&mut self, f: impl FnOnce(&mut Dma, &mut Self) -> R) -> R {
        self.try_with_dma(f)
            .expect("DMA unit is installed outside a transfer")
    }

    /// Runs `f` against the DMA unit when it is installed.
    ///
    /// The unit is absent while [`GbaSystem`] is executing [`Dma::event`] against the bus; bus
    /// accesses performed by the transfer that come back to a DMA control register then queue a
    /// [`PendingDmaWrite`] instead of re-entering the unit.
    pub(crate) fn try_with_dma<R>(
        &mut self,
        f: impl FnOnce(&mut Dma, &mut Self) -> R,
    ) -> Option<R> {
        let mut dma = self.units.borrow_mut().dma.take()?;
        let result = f(&mut dma, self);
        self.put_dma(dma);
        Some(result)
    }

    /// Applies the changes an external serial host reported.
    fn apply_serial_effects(&mut self, effects: SerialEffects) {
        if let Some(when) = effects.driver_event_at {
            self.sio_driver_event_at = when;
        }
        if !effects.io.is_empty() {
            let io = self.io.io_mut();
            for (index, value) in effects.io {
                if let Some(slot) = io.get_mut(index) {
                    *slot = value;
                }
            }
        }
        if let Some(value) = effects.last_rumble {
            self.last_rumble = value;
        }
        if effects.irq {
            self.raise_irq(GBA_IRQ_SIO, 0);
        }
    }

    pub(crate) fn with_sio<R>(&mut self, f: impl FnOnce(&mut Sio, &mut Self) -> R) -> R {
        let mut sio = self.take_sio();
        let link = self.sio_link.clone();
        let external = self.sio_external.clone();
        if let Some(host) = &external {
            let snapshot = SerialSnapshot {
                time: self.current_time(),
                io: self.io.io(),
            };
            host.borrow_mut().enter(snapshot);
        }
        if let Some(link) = &link {
            let mut io = [0u16; GBA_IO_WORDS];
            let source = self.io.io();
            let len = source.len().min(GBA_IO_WORDS);
            io[..len].copy_from_slice(&source[..len]);
            link.push(GbaLinkSnapshot {
                time: self.current_time(),
                mode: sio.mode().unwrap_or(SioMode::Normal8),
                siocnt: sio.siocnt(),
                rcnt: sio.rcnt(),
                io,
                driver_event_at: self.sio_driver_event_at,
                complete_event_at: self.sio_event_at,
            });
        }
        let result = f(&mut sio, self);
        if let Some(host) = &external {
            let effects = host.borrow_mut().leave();
            self.apply_serial_effects(effects);
        }
        if let Some(link) = &link {
            let effects = link.pull();
            if effects.siocnt_changed {
                sio.set_siocnt(effects.siocnt);
            }
            if effects.rcnt_changed {
                sio.set_rcnt(effects.rcnt);
            }
            self.sio_event_at = effects.complete_event_at;
            self.sio_driver_event_at = effects.driver_event_at;
            if effects.interrupt {
                self.early_exit = true;
            }
        }
        self.put_sio(sio);
        result
    }

    pub(crate) fn with_savedata<R>(&mut self, f: impl FnOnce(&mut SaveData, &mut Self) -> R) -> R {
        let mut savedata = self.take_savedata();
        let result = f(&mut savedata, self);
        self.put_savedata(savedata);
        result
    }

    /// `mTimingCurrentTime`.
    #[must_use]
    pub const fn current_time(&self) -> i32 {
        self.clock.current_time()
    }

    /// The current video scanline.
    #[must_use]
    pub fn vcount(&self) -> i32 {
        self.units
            .borrow()
            .video
            .as_ref()
            .map_or(0, |video| video.vcount())
    }

    /// The video frame counter.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.units
            .borrow()
            .video
            .as_ref()
            .map_or(0, |video| video.frame_counter())
    }

    /// The audio sample interval (`GBAAudioSampleRate` divides the ARM frequency by it).
    #[must_use]
    pub fn audio_sample_interval(&self) -> i32 {
        self.units
            .borrow()
            .audio
            .as_ref()
            .map_or(gba_audio::SAMPLE_INTERVAL, |audio| audio.sample_interval)
    }

    /// The queued audio frames.
    #[must_use]
    pub fn audio_samples(&self) -> usize {
        self.units
            .borrow()
            .audio
            .as_ref()
            .map_or(0, |audio| audio.samples)
    }

    /// `gba->audio.masterVolume`.
    #[must_use]
    pub fn master_volume(&self) -> i32 {
        self.units
            .borrow()
            .audio
            .as_ref()
            .map_or(0, |audio| audio.master_volume)
    }

    /// Sets `gba->audio.masterVolume`.
    pub fn set_master_volume(&mut self, volume: i32) {
        if let Some(audio) = self.units.borrow_mut().audio.as_mut() {
            audio.master_volume = volume;
        }
    }

    /// Sets `gba->video.frameskip`.
    pub fn set_frameskip(&mut self, frameskip: i32) {
        if let Some(video) = self.units.borrow_mut().video.as_mut() {
            video.set_frameskip(frameskip);
        }
    }

    /// `gba->video.frameskip`.
    #[must_use]
    pub fn frameskip(&self) -> i32 {
        self.units
            .borrow()
            .video
            .as_ref()
            .map_or(0, |video| video.frameskip())
    }

    /// Whether a BIOS image is loaded (`gba->biosVf != NULL`).
    #[must_use]
    pub const fn has_bios(&self) -> bool {
        self.bios_loaded
    }

    /// The loaded ROM bytes (`memory.rom`), empty when no ROM is loaded.
    #[must_use]
    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    /// The loaded ROM bytes, mutably.
    pub fn rom_mut(&mut self) -> &mut [u8] {
        &mut self.rom
    }

    /// The save medium bytes.
    #[must_use]
    pub fn save_data(&self) -> &[u8] {
        &self.save
    }

    /// The current savedata hardware type.
    #[must_use]
    pub fn savedata_type(&self) -> SavedataType {
        self.units
            .borrow()
            .savedata
            .as_ref()
            .map_or(SavedataType::AutoDetect, SaveData::savedata_type)
    }

    /// `GBASavedataSize`.
    #[must_use]
    pub fn savedata_size(&self) -> usize {
        self.units
            .borrow()
            .savedata
            .as_ref()
            .map_or(0, |savedata| savedata.size(self))
    }

    /// `GBACartEReaderQueueCard`: hand a raw e-Reader card image to the next scan.
    pub fn queue_ereader_card(&mut self, data: &[u8]) -> bool {
        self.ereader.queue_card(data)
    }

    /// `GBASavedataForceType`.
    pub fn force_savedata(&mut self, savedata_type: SavedataType) {
        self.with_savedata(|savedata, host| savedata.force_type(host, savedata_type));
    }

    /// `GBASavedataInitFlash`.
    pub fn init_flash(&mut self) {
        self.with_savedata(|savedata, host| savedata.init_flash(host));
    }

    /// `GBASavedataInitEEPROM`.
    pub fn init_eeprom(&mut self) {
        self.with_savedata(|savedata, host| savedata.init_eeprom(host));
    }

    /// `GBASavedataInitSRAM`.
    pub fn init_sram(&mut self) {
        self.with_savedata(|savedata, host| savedata.init_sram(host));
    }

    /// `GBASavedataInitSRAM512`.
    pub fn init_sram512(&mut self) {
        self.with_savedata(|savedata, host| savedata.init_sram512(host));
    }

    /// `GBASavedataMask`.
    pub fn mask_savedata(&mut self, data: &[u8], writeback: bool) {
        self.save.clear();
        self.save.extend_from_slice(data);
        self.save_present = true;
        self.save_writeable = !writeback;
    }

    /// `GBASavedataUnmask`: reattaches the write medium.
    pub fn unmask_savedata(&mut self) {
        self.save_writeable = true;
    }

    /// `GBASavedataClone` into `out`.
    pub fn clone_savedata(&mut self, out: &mut dyn File) -> bool {
        let size = self.savedata_size();
        if size == 0 {
            return true;
        }
        let mut buffer = vec![0u8; size];
        self.with_savedata(|savedata, host| {
            for (offset, byte) in buffer.iter_mut().enumerate() {
                *byte = host.read_save(offset);
            }
            savedata.mark_dirty();
        });
        out.seek(0, crate::vfs::Seek::Start);
        out.write(&buffer) == size
    }

    /// `GBASavedataLoad`.
    pub fn load_savedata(&mut self, data: &[u8]) -> bool {
        let size = self.savedata_size();
        if size == 0 {
            return false;
        }
        if data.len() < size {
            return false;
        }
        self.save.clear();
        self.save.extend_from_slice(&data[..size]);
        self.save_present = true;
        true
    }

    /// `GBASavedataDeinit`.
    pub fn deinit_savedata(&mut self) {
        self.with_savedata(|savedata, _| savedata.deinit());
        self.save.clear();
        self.save_present = false;
    }

    /// `GBATestIRQ`: arm the delayed IRQ when `IE & IF` is nonzero.
    pub fn test_irq(&mut self, cycles_late: u32) {
        let ie = self.io.io()[GBA_REG_IE];
        let if_ = self.io.io()[GBA_REG_IF];
        if ie & if_ != 0 && self.irq_pending.is_none() {
            self.irq_pending = Some(
                self.current_time()
                    .wrapping_add(GBA_IRQ_DELAY)
                    .wrapping_sub(cycles_late as i32),
            );
        }
    }

    /// `GBARaiseIRQ`.
    pub fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        let value = self.io.io()[GBA_REG_IF] | (1 << irq);
        self.io.io_mut()[GBA_REG_IF] = value;
        self.test_irq(cycles_late);
    }

    /// `GBAHalt`.
    pub fn halt(&mut self) {
        self.halt_pending = false;
        self.halted = true;
    }

    /// `GBAStop`.
    pub fn stop(&mut self) {
        self.halt_pending = false;
        self.stopped = true;
    }

    /// `GBATestKeypadIRQ`.
    pub fn test_keypad_irq(&mut self) {
        Io::test_keypad_irq(self);
    }

    /// `GBAGetGameInfo`.
    #[must_use]
    pub fn game_info(&self) -> GameInfo {
        let mut info = GameInfo {
            system: *b"AGB\0",
            ..GameInfo::default()
        };
        let cartridge = if self.rom.is_empty() {
            None
        } else {
            Some(self.rom.as_slice())
        };
        if let Some(cart) = cartridge {
            let title_len = cart.len().min(0xAC + 12);
            if cart.len() >= 0xB0 {
                info.title[..12].copy_from_slice(&cart[0xA0..0xAC]);
                info.code[..4].copy_from_slice(&cart[0xAC..0xB0]);
                info.maker[..2].copy_from_slice(&cart[0xB0..0xB2]);
                info.version = cart.get(0xBC).copied().unwrap_or(0);
            } else {
                let _ = title_len;
            }
        } else {
            info.title[..7].copy_from_slice(b"(BIOS)\0");
        }
        info
    }

    /// The cartridge header base: a bootleg multicart keeps the header at the start of the
    /// backing file, not at the current bank window (`GBAUnlCartSerialize` in C).
    fn cartridge_base(&self) -> &[u8] {
        if self.cart_unl.typ == UnlCartType::Multicart && !self.rom_file.is_empty() {
            &self.rom_file
        } else {
            &self.rom
        }
    }

    /// The loaded cartridge id (`struct GBACartridge::id`), or zero.
    #[must_use]
    pub fn cartridge_id(&self) -> u32 {
        let cartridge = self.cartridge_base();
        if cartridge.len() >= 0xB0 {
            u32::from_le_bytes([
                cartridge[0xAC],
                cartridge[0xAD],
                cartridge[0xAE],
                cartridge[0xAF],
            ])
        } else {
            0
        }
    }

    /// The loaded cartridge title.
    #[must_use]
    pub fn cartridge_title(&self) -> [u8; 12] {
        let mut title = [0; 12];
        let cartridge = self.cartridge_base();
        if cartridge.len() >= 0xAC {
            title.copy_from_slice(&cartridge[0xA0..0xAC]);
        }
        title
    }
}

impl Default for SystemHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SystemHost {
    fn drop(&mut self) {
        // `GBADestroy` clears the unit objects after the bus/renderer teardown.
        *self.units.borrow_mut() = Units::default();
    }
}

pub(crate) fn read_u16(buffer: &[u8], offset: u32) -> u32 {
    let index = offset as usize & !1;
    if index + 1 < buffer.len() {
        u32::from(u16::from_le_bytes([buffer[index], buffer[index + 1]]))
    } else {
        0
    }
}

pub(crate) fn read_u32(buffer: &[u8], offset: u32) -> u32 {
    let index = offset as usize & !3;
    if index + 3 < buffer.len() {
        u32::from_le_bytes([
            buffer[index],
            buffer[index + 1],
            buffer[index + 2],
            buffer[index + 3],
        ])
    } else {
        0
    }
}

/// The HLE BIOS image (`src/gba/hle-bios.c` is ported in `gba-hle-bios`; this crate keeps the
/// image inline so `GbaSystem` has no extra dependency).
fn gba_hle_bios() -> Vec<u8> {
    gba_hle_bios::HleBios.build().to_vec()
}

/// `GBAChecksum`: the sum of the BIOS words.
#[must_use]
pub fn gba_bios_checksum(bios: &[u8]) -> u32 {
    bios.as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .fold(0u32, u32::wrapping_add)
}

/// The `struct GBA` plus the memory bus.
pub struct GbaSystem {
    memory: Memory<SystemHost>,
    executor: Option<Box<dyn CpuExecutor>>,
}

/// The instruction-execution seam.
///
/// `core.c` drives the machine through `ARMRunLoop`, `ARMRun` and `ARMReset`. Those functions
/// live in `arm.c`; this crate ports the board orchestration and accepts the CPU driver through
/// this trait. [`GbaSystem::new`] installs proportional clock stepping when no executor is
/// attached, so timing, IRQ, frame and DMA traces still advance deterministically.
pub trait CpuExecutor {
    /// `ARMRunLoop`.
    fn run_loop(&mut self, system: &mut GbaSystem);
    /// `ARMRun`.
    fn step(&mut self, system: &mut GbaSystem);
}

impl GbaSystem {
    /// `GBACreate` + `GBAMemoryInit`: an empty machine with the HLE BIOS.
    #[must_use]
    pub fn new() -> Self {
        let mut host = SystemHost::new();
        host.init_io();
        let mut system = Self {
            memory: Memory::new(host, 0, 0),
            executor: None,
        };
        system.host_mut().with_timers(|timers, host| {
            let _ = timers;
            // `GBATimerInit` only records event metadata; `Timers::new` already zeroed it.
            let _ = host;
        });
        system
    }

    /// Attaches the CPU driver.
    pub fn set_executor(&mut self, executor: Box<dyn CpuExecutor>) {
        self.executor = Some(executor);
    }

    /// Detaches the CPU driver.
    pub fn clear_executor(&mut self) {
        self.executor = None;
    }

    /// Installs `gba->rotationSource`: the source the cartridge GPIO handler samples for tilt
    /// and gyroscope reads (`mCore::setPeripheral(mPERIPH_ROTATION, ...)`).
    pub fn set_rotation_source(&mut self, source: Option<Box<dyn RotationSource>>) {
        self.host_mut().rotation = source;
    }

    /// Installs `gba->luminanceSource`: the solar sensor the cartridge GPIO handler samples
    /// (`mCore::setPeripheral(mPERIPH_GBA_LUMINANCE, ...)`).
    pub fn set_luminance_source(&mut self, source: Option<Box<dyn LuminanceSource>>) {
        self.host_mut().luminance = source;
    }

    /// Removes the installed luminance source (`gba->luminanceSource = NULL`).
    pub fn clear_luminance_source(&mut self) {
        self.host_mut().luminance = None;
    }

    /// Reads the solar sensor: `luminanceSource->sample` then `readLuminance`, or the default
    /// level-zero GUI reading when no source is installed.
    pub fn luminance(&mut self) -> u8 {
        match self.host_mut().luminance.as_mut() {
            Some(source) => {
                source.sample();
                source.read_luminance()
            }
            None => GBA_DEFAULT_LUMINANCE,
        }
    }

    /// Installs `gba->rumble`: the sink `_rumbleReadPins` and `GBAFrameEnded` drive
    /// (`mCore::setPeripheral(mPERIPH_RUMBLE, ...)`).
    pub fn set_rumble(&mut self, sink: Option<Box<dyn Rumble>>) {
        self.host_mut().rumble_sink = sink;
    }

    /// Installs a GBA lockstep peer on the serial unit.
    ///
    /// The board builds the driver's machine-side host from its own SIO page and scheduler, so
    /// the caller only supplies the shared coordinator and this player's requested id.
    pub fn attach_lockstep(
        &mut self,
        coordinator: &Arc<Mutex<sio_drivers::GbaLockstepCoordinator>>,
        requested_id: Option<i32>,
    ) -> bool {
        if self.host().sio_link.is_some() || self.sio_driver_attached() {
            return false;
        }
        let link = GbaLinkHost::new();
        link.set_requested_id(requested_id);
        let mut driver = link.new_driver();
        if !driver.attach(coordinator) {
            return false;
        }
        let host = self.host_mut();
        host.sio_link = Some(link);
        host.with_sio(|sio, _| sio.set_driver(Some(Box::new(driver))));
        true
    }

    /// Removes the lockstep driver from the serial unit and the coordinator.
    pub fn detach_lockstep(&mut self) {
        if self.host().sio_link.is_none() {
            return;
        }
        let host = self.host_mut();
        host.sio_driver_event_at = None;
        host.with_sio(|sio, _| sio.set_driver(None));
        host.sio_driver_event_at = None;
        host.sio_event_at = None;
        host.sio_link = None;
    }

    /// The installed lockstep host, when the serial unit has one.
    #[must_use]
    pub fn link(&self) -> Option<&GbaLinkHost> {
        self.host().sio_link.as_ref()
    }

    /// Installs the machine-side host an external serial driver reads.
    ///
    /// This must be set before [`Self::attach_sio_driver`] so the driver's `init`/`reset`
    /// callbacks can schedule their timing event.
    pub fn set_serial_host(&mut self, host: Option<SerialDriverHandle>) {
        self.host_mut().sio_external = host;
    }

    /// Whether the serial unit has a driver attached (`sio->driver != NULL`).
    #[must_use]
    pub fn sio_driver_attached(&self) -> bool {
        self.host()
            .units
            .borrow()
            .sio
            .as_ref()
            .is_some_and(Sio::driver_attached)
    }

    /// Installs an external serial driver, keeping its event deadline in the scheduler.
    pub fn attach_sio_driver(&mut self, driver: Box<dyn gba_sio::SioDriver>) -> bool {
        if self.host().sio_link.is_some() || self.sio_driver_attached() {
            return false;
        }
        let host = self.host_mut();
        host.sio_driver_event_at = None;
        host.with_sio(|sio, _| sio.set_driver(Some(driver)));
        self.sio_driver_attached()
    }

    /// Removes the external serial driver and its timing event.
    pub fn detach_sio_driver(&mut self) {
        if !self.sio_driver_attached() {
            return;
        }
        let host = self.host_mut();
        host.sio_driver_event_at = None;
        host.with_sio(|sio, _| sio.set_driver(None));
        host.sio_driver_event_at = None;
    }

    /// Whether the lockstep coordinator is sleeping this player.
    #[must_use]
    pub fn link_asleep(&self) -> bool {
        self.link().is_some_and(GbaLinkHost::asleep)
    }

    /// The driver event deadline, or `None` when it is descheduled.
    #[must_use]
    pub fn link_next_event(&self) -> Option<i32> {
        self.host().sio_driver_event_at
    }

    /// Runs the driver-owned event with the given lateness.
    pub fn run_link_event(&mut self, cycles_late: u32) {
        let host = self.host_mut();
        host.sio_driver_event_at = None;
        host.with_sio(|sio, _| sio.run_driver_event(cycles_late));
    }

    /// The bus host (`struct GBA` storage).
    #[must_use]
    pub fn host(&self) -> &SystemHost {
        self.memory.host()
    }

    /// The bus host, mutably.
    pub fn host_mut(&mut self) -> &mut SystemHost {
        self.memory.host_mut()
    }

    /// The memory bus.
    #[must_use]
    pub fn memory(&self) -> &Memory<SystemHost> {
        &self.memory
    }

    /// The memory bus, mutably.
    pub fn memory_mut(&mut self) -> &mut Memory<SystemHost> {
        &mut self.memory
    }

    /// The ARM core's memory callbacks (`struct ARMMemory`) resolved against this machine.
    pub fn bus(&mut self) -> crate::bus::BusMemory<'_> {
        crate::bus::BusMemory::new(self)
    }

    /// `ARMWritePC` through the bus.
    pub fn write_pc(&mut self) {
        self.write_pc_through_bus();
    }

    /// `_ARMSetMode`'s `activeMask` and execution-mode update, without changing the region.
    pub fn set_thumb_mode(&mut self, thumb: bool) {
        self.bus().set_thumb_mode(thumb);
    }

    /// `LOAD_32(cpu->memory.activeRegion, address & cpu->memory.activeMask)`.
    #[must_use]
    pub fn fetch_active32(&mut self, address: u32) -> u32 {
        let mask = self.memory.host().active_mask;
        self.bus().load_active32(address & mask)
    }

    /// `LOAD_16(cpu->memory.activeRegion, address & cpu->memory.activeMask)`.
    #[must_use]
    pub fn fetch_active16(&mut self, address: u32) -> u32 {
        let mask = self.memory.host().active_mask;
        self.bus().load_active16(address & mask)
    }

    /// Pushes the host's `romSize`/`romMask` into the bus after a load, patch or unload.
    pub fn sync_rom_geometry(&mut self) {
        let host = self.memory.host();
        let (rom_size, rom_mask) = (host.rom_size, host.rom_mask);
        self.memory.set_rom_geometry(rom_size, rom_mask);
    }

    /// Installs a ROM window backed by [`SystemHost::rom_file`] (`_multicartSettle` and
    /// `GBAUnlCartDeserialize`). Returns whether the window was in range.
    pub(crate) fn apply_rom_window(&mut self, offset: usize, size: usize) -> bool {
        let host = self.host_mut();
        if offset
            .checked_add(size)
            .is_none_or(|end| end > host.rom_file.len())
            || size > host.rom.len()
        {
            return false;
        }
        if size != 0 {
            host.rom[..size].copy_from_slice(&host.rom_file[offset..offset + size]);
        }
        host.rom_size = size;
        let rom_size = host.rom_size;
        self.memory.set_rom_size(rom_size);
        true
    }

    /// `_multicartSettle`: copies the selected page into the ROM window.
    fn dispatch_multicart_settle(&mut self) {
        let window = self.host_mut().cart_unl.settle();
        if let Some((offset, size)) = window {
            self.apply_rom_window(offset, size);
        }
    }

    /// `GBASetActiveRegion`: re-points the bus's active region and mirrors `memory.activeRegion`
    /// for the BIOS-only I/O checks. [`crate::bus::BusMemory`] also records the region the CPU
    /// fetches from.
    pub fn select_active_region(&mut self, address: u32) -> i32 {
        let region = self.memory.select_active_region(address);
        self.memory.host_mut().active_region = region;
        region
    }

    /// `mTimingCurrentTime`.
    #[must_use]
    pub fn current_time(&self) -> i32 {
        self.host().current_time()
    }

    /// `video.frameCounter`.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.host().frame_counter()
    }

    /// `ARMReset` + `GBAReset`.
    pub fn reset(&mut self) {
        self.reset_cpu();
        self.reset_board();
    }

    fn reset_cpu(&mut self) {
        let host = self.host_mut();
        host.cpu.reset();
        host.cpu.set_privilege_mode(PrivilegeMode::IRQ);
        host.cpu.state.regs.gprs[arm_core::ARM_SP] = GBA_SP_BASE_IRQ as i32;
        host.cpu.set_privilege_mode(PrivilegeMode::SUPERVISOR);
        host.cpu.state.regs.gprs[arm_core::ARM_SP] = GBA_SP_BASE_SUPERVISOR as i32;
        host.cpu.set_privilege_mode(PrivilegeMode::SYSTEM);
        host.cpu.state.regs.gprs[arm_core::ARM_SP] = GBA_SP_BASE_SYSTEM as i32;
        host.active_mask = 0;
        host.active_region = -1;
        // `ARMReset` zeroes PC and `ARMWritePC` fills both pipeline slots from address 0. The
        // frame's own reset ran without memory, so the fetch is replayed through the bus.
        host.cpu.state.regs.gprs[arm_core::ARM_PC] = 0;
        host.cpu.state.prefetch = [0; 2];
        self.write_pc_through_bus();
    }

    /// `ARMWritePC` against the ported bus.
    ///
    /// `ARMReset` and `GBASkipBIOS` both end with `ARMWritePC`: it selects the active region,
    /// masks the address with the new `activeMask`, fills both prefetch slots and leaves PC one
    /// instruction past the start. The board's CPU frame needs the slots filled for the CPU
    /// crate to start executing, so the fetch is performed through [`crate::bus::BusMemory`].
    /// The cycle count `ARMWritePC` returns is discarded by both C callers.
    fn write_pc_through_bus(&mut self) {
        let state = &self.memory.host().cpu.state;
        let thumb = state.execution_mode == ExecutionMode::Thumb;
        let width = if thumb {
            WORD_SIZE_THUMB
        } else {
            WORD_SIZE_ARM
        };
        let mut pc = (state.regs.gprs[arm_core::ARM_PC] as u32) & !(WORD_SIZE_THUMB - 1);
        let (low, high) = {
            let mut bus = self.bus();
            bus.set_active_region(pc);
            let mask = bus.active_mask();
            let low = if thumb {
                bus.load_active16(pc & mask)
            } else {
                bus.load_active32(pc & mask)
            };
            pc = pc.wrapping_add(width);
            let high = if thumb {
                bus.load_active16(pc & mask)
            } else {
                bus.load_active32(pc & mask)
            };
            (low, high)
        };
        let state = &mut self.memory.host_mut().cpu.state;
        state.prefetch = [low, high];
        state.regs.gprs[arm_core::ARM_PC] = pc as i32;
    }

    fn reset_board(&mut self) {
        let host = self.host_mut();
        host.save_writeable = true;
        host.cpu_blocked = false;
        host.early_exit = false;
        host.dma_pc = 0;
        host.bios_stall = 0;
        host.keys_last = 0x400;
        if host.yanked_rom_size != 0 {
            host.rom_size = host.yanked_rom_size;
            host.rom_mask = to_pow2(host.rom_size as u32) - 1;
            host.yanked_rom_size = 0;
        }
        host.last_rumble = 0;
        host.clock = Clock::default();
        host.irq_pending = None;
        host.dma_event_at = None;
        host.sio_event_at = None;
        host.sio_driver_event_at = None;
        host.audio_events = [None; 2];

        // GBAMemoryReset.
        host.wram.fill(0);
        host.iwram.fill(0);
        host.io.io_mut().fill(0);
        host.pending_waitstates = Some(0);
        host.pending_ewram_waitstates = Some(0x0D00);
        host.video_events.clear();
        host.bus = 0;
        host.access_source = MemoryAccessSource::Unknown;
        host.halted = false;
        host.stopped = false;
        host.halt_pending = false;
        host.debug = false;
        host.debug_string = [0; 0x100];

        // GBASavedataUnmask / reset.
        host.with_savedata(|savedata, _| {
            savedata.reset();
        });
        host.unmask_savedata();

        // `mTimingClear` reaches the units through their event deadlines.
        host.audio_events = [None; 2];
        host.irq_pending = None;

        // GBAVideoReset.
        host.with_video(|video, host| {
            video.reset(host);
        });

        // GBAAudioReset.
        host.with_audio(|audio, host| {
            audio.reset(host);
        });

        // GBAIOInit.
        host.init_io();

        // GBATimerInit.
        host.with_timers(|timers, _| {
            *timers = Timers::new();
        });

        // GBASIOReset.
        host.with_sio(|sio, _| {
            sio.reset();
        });

        // GBAMemoryReset tail: cartridge hardware, unlicensed cart and matrix.
        host.cart_hw.reset();
        host.cart_hw.devices &= !(gba_overrides::HW_GB_PLAYER as u32);
        host.cart_unl.reset();
        host.cart_unl.multi.settle_scheduled = false;
        host.matrix = Matrix::default();
        if host.cart_unl.typ == UnlCartType::Multicart {
            let size = GBA_SIZE_ROM0.min(host.rom_file.len()).min(host.rom.len());
            if size != 0 {
                host.rom[..size].copy_from_slice(&host.rom_file[..size]);
            }
            host.rom_size = GBA_SIZE_ROM0;
        }

        // A 32 MiB+ image with the Matrix marker initialises the page map (`GBAReset`).
        if host.rom_file.len() > GBA_SIZE_ROM0 && host.rom_file.get(0xAC) == Some(&b'M') {
            host.matrix.reset(Some(&host.rom_file), &mut host.rom);
        }

        // A multiboot image is staged in EWRAM.
        if host.rom.is_empty() && !host.wram.is_empty() {
            // `GBAIsMB`/`GBALoadMB` already copied the image; nothing to do here.
        }

        let _ = BASE_RESET;

        self.drain_waitstates();
        // `GBAMemoryReset` ends with `GBAMemoryClearAGBPrint`, which drops the active region.
        self.memory.clear_agb_print();
        self.memory.host_mut().active_region = -1;
        let (rom_size, rom_mask) = (self.host().rom_size, self.host().rom_mask);
        self.memory.set_rom_geometry(rom_size, rom_mask);
    }

    fn drain_waitstates(&mut self) {
        if let Some(value) = self.host_mut().pending_waitstates.take() {
            self.memory.adjust_waitstates(value);
        }
        if let Some(value) = self.host_mut().pending_ewram_waitstates.take() {
            self.memory.adjust_ewram_waitstates(value);
        }
    }

    /// `GBASkipBIOS`.
    pub fn skip_bios(&mut self) {
        let host = self.host_mut();
        if host.cpu.state.regs.gprs[arm_core::ARM_PC] as u32 != BASE_RESET + WORD_SIZE_ARM {
            return;
        }
        let pc = if !host.rom.is_empty() {
            GBA_BASE_ROM0
        } else if host.wram[0x30] != 0 {
            GBA_BASE_EWRAM + 0xC0
        } else {
            GBA_BASE_EWRAM
        };
        host.cpu.state.regs.gprs[arm_core::ARM_PC] = pc as i32;
        let vcount = 0x7E;
        host.io.io_mut()[GBA_REG_VCOUNT] = vcount;
        host.io.set_vcount(vcount);
        host.io.io_mut()[GBA_REG_POSTFLG] = 1;
        // `GBASkipBIOS` ends with `ARMWritePC`, which fetches the first two words from the new
        // region (and latches the old BIOS prefetch word when the region changes).
        self.write_pc_through_bus();
    }

    /// `mTimingInterrupt`.
    pub fn interrupt_timing(&mut self) {
        self.host_mut().irq_pending = None;
    }

    /// `ARMRunLoop` or the deterministic event step.
    pub fn run_loop(&mut self) {
        self.drain_waitstates();
        if let Some(mut executor) = self.executor.take() {
            executor.run_loop(self);
            self.executor = Some(executor);
        } else {
            self.advance(4);
        }
    }

    /// `ARMRun`.
    pub fn step(&mut self) {
        self.drain_waitstates();
        if let Some(mut executor) = self.executor.take() {
            executor.step(self);
            self.executor = Some(executor);
        } else {
            self.advance(4);
        }
    }

    /// `_GBACoreRunFrame`.
    pub fn run_frame(&mut self) {
        let frame = self.frame_counter();
        let start = self.current_time();
        while self.frame_counter() == frame
            && self.current_time().wrapping_sub(start)
                < crate::VIDEO_TOTAL_LENGTH + crate::VIDEO_HORIZONTAL_LENGTH
        {
            self.run_loop();
        }
    }

    /// Advances the whole machine clock by `cycles`, dispatching the due unit events.
    pub fn advance(&mut self, cycles: i32) {
        if cycles <= 0 {
            return;
        }
        let mut dma_event = None;
        let mut multicart_settle = false;
        {
            let host = self.host_mut();
            host.clock.advance(cycles);

            // Video events (priority 8).
            host.with_video(|video, host| {
                video.tick(host, cycles);
            });

            // Timers (priority 0x20..0x23).
            host.with_timers(|timers, host| {
                timers.tick(host, cycles);
            });

            // Audio events (priority 0x10/0x18).
            let now = host.current_time();
            let mut due = [false; 2];
            for (index, _event) in [AudioEvent::Frame, AudioEvent::Sample]
                .into_iter()
                .enumerate()
            {
                if let Some(when) = host.audio_events[index]
                    && now.wrapping_sub(when) >= 0
                {
                    due[index] = true;
                }
            }
            if due[0] {
                host.audio_events[0] = None;
                host.with_audio(|audio, host| audio.on_frame_event(host, 0));
            }
            if due[1] {
                host.audio_events[1] = None;
                host.with_audio(|audio, host| audio.on_sample_event(host, 0));
            }

            // Unlicensed multicart settling (priority 0x71).
            if host.cart_unl.settle_due(now) {
                multicart_settle = true;
            }

            // DMA (priority 0x80). The transfer needs the bus itself, so it runs after the
            // host borrow ends; the remaining events keep their order around it.
            if let Some(when) = host.dma_event_at
                && now.wrapping_sub(when) >= 0
            {
                host.dma_event_at = None;
                dma_event = Some(now.wrapping_sub(when) as u32);
            }
        }
        if multicart_settle {
            self.dispatch_multicart_settle();
        }
        if let Some(late) = dma_event {
            self.dispatch_dma_event(late);
        }

        let host = self.host_mut();
        let now = host.current_time();

        // The serial driver's own event (priority 0x80). The lockstep coordinator reschedules
        // it on every event, so it has to be pumped before the transfer-complete event.
        if let Some(when) = host.sio_driver_event_at
            && now.wrapping_sub(when) >= 0
        {
            host.sio_driver_event_at = None;
            let late = now.wrapping_sub(when) as u32;
            host.with_sio(|sio, _| sio.run_driver_event(late));
        }

        // SIO (priority 0x40).
        if !host.early_exit
            && let Some(when) = host.sio_event_at
            && now.wrapping_sub(when) >= 0
        {
            host.sio_event_at = None;
            let late = now.wrapping_sub(when) as u32;
            host.with_sio(|sio, host| sio.finish(host, late));
        }

        // IRQ delay (priority 0).
        if let Some(when) = host.irq_pending
            && now.wrapping_sub(when) >= 0
        {
            host.irq_pending = None;
            let ime = host.io.io()[GBA_REG_IME] != 0;
            let if_ = host.io.io()[GBA_REG_IF];
            if ime && if_ != 0 {
                for bit in 0..16 {
                    if if_ & (1 << bit) != 0 {
                        host.video_events.push(FrameEvent::Irq {
                            irq: bit as u8,
                            at: now,
                        });
                    }
                }
            }
        }

        // `GBAProcessEvents` clears the early-exit latch at the end of the pump.
        host.early_exit = false;
    }

    /// `_dmaEvent`: services the scheduled transfer through the memory bus.
    ///
    /// The DMA unit is taken out of [`SystemHost::units`] for the duration of [`Dma::event`] so
    /// [`DmaBus`] can hold the bus mutably. Control-register writes that the transfer itself
    /// lands on the DMA registers are queued by [`SystemHost::try_with_dma`] and replayed here
    /// on the same unit, matching `GBADMAWrite*` reaching `gba->memory.dma` in C.
    fn dispatch_dma_event(&mut self, cycles_late: u32) {
        let mut dma = self.memory.host_mut().take_dma();
        dma.event(&mut DmaBus::new(&mut self.memory), cycles_late);

        let pending = core::mem::take(&mut self.memory.host_mut().pending_dma_writes);
        if !pending.is_empty() {
            let mut bus = DmaBus::new(&mut self.memory);
            for write in pending {
                match write {
                    PendingDmaWrite::Source(channel, value) => {
                        dma.write_sad(channel, value);
                    }
                    PendingDmaWrite::Destination(channel, value) => {
                        dma.write_dad(channel, value);
                    }
                    PendingDmaWrite::Control(channel, value) => {
                        let _ = dma.write_cnt_hi(&mut bus, channel, value);
                    }
                }
            }
        }
        self.memory.host_mut().put_dma(dma);
    }

    /// `GBASkipBIOS` decision from `_GBACoreReset`.
    pub fn reset_with_bios_skip(&mut self, force_skip: bool) {
        self.reset();
        if force_skip {
            self.skip_bios();
        }
        self.interrupt_timing();
    }

    /// `GBALoadROM`.
    pub fn load_rom(&mut self, file: &mut dyn File) -> bool {
        let size = file.size();
        if size == 0 {
            return false;
        }
        file.seek(0, crate::vfs::Seek::Start);

        let mut bytes = vec![0u8; size];
        let read = file.read(&mut bytes);
        bytes.truncate(read);

        // `GBAUnloadROM` drops the active region before the new cartridge is mapped.
        self.memory.clear_agb_print();
        self.host_mut().active_region = -1;
        let host = self.host_mut();
        host.unload_rom();
        // `GBALoadROM` ends with `GBAHardwareInit`.
        host.cart_hw.clear();
        host.pristine_size = read;
        host.is_pristine = true;
        host.rom_crc32 = 0;

        let mut rom;
        let mut rom_file = Vec::new();
        let mut rom_size = read;
        let mut pristine_size = read;
        if read > GBA_SIZE_ROM0 {
            let ident = bytes.get(0xAC).copied().unwrap_or(0);
            rom = bytes[..GBA_SIZE_ROM0].to_vec();
            if ident == b'M' {
                host.is_pristine = false;
                rom_size = 0x0100_0000;
            } else {
                rom_size = GBA_SIZE_ROM0;
            }
            pristine_size = GBA_SIZE_ROM0;
            // The matrix and bootleg multicart paths read the full cartridge file, not the
            // 32 MiB window (`gba->romVf`).
            rom_file = bytes;
        } else if read == 0x0010_0000 {
            host.is_pristine = false;
            rom = vec![0u8; GBA_SIZE_ROM0];
            rom_size = 0x0040_0000;
            rom[..read].copy_from_slice(&bytes);
            for mirror in 1..4 {
                rom[mirror * 0x10_0000..(mirror + 1) * 0x10_0000]
                    .copy_from_slice(&bytes[..0x10_0000]);
            }
            // 1 MiB images are mirrored in memory but the file stays 1 MiB.
            rom_file = bytes;
        } else {
            rom = bytes;
        }
        if rom.is_empty() {
            return false;
        }
        host.rom_file = rom_file;
        host.rom = rom;
        host.rom_size = rom_size;
        host.rom_mask = to_pow2(rom_size as u32) - 1;
        host.pristine_size = pristine_size;
        host.rom_crc32 = crc32(&host.rom[..pristine_size.min(host.rom.len())]);

        if popcount32(host.rom_size as u32) != 1 {
            // Bad dump or homebrew: emulate flash cart behavior with the full 32 MiB window.
            let mut padded = vec![0u8; GBA_SIZE_ROM0];
            padded[..host.rom.len()].copy_from_slice(&host.rom);
            host.rom = padded;
            host.rom_size = GBA_SIZE_ROM0;
            host.rom_mask = (GBA_SIZE_ROM0 as u32) - 1;
            host.is_pristine = false;
        }
        host.detect_unlicensed_cart();
        self.sync_rom_geometry();
        true
    }

    /// `GBALoadMB`.
    pub fn load_mb(&mut self, file: &mut dyn File) -> bool {
        let host = self.host_mut();
        host.wram.fill(0);
        file.seek(0, crate::vfs::Seek::Start);
        let read = file.read(&mut host.wram);
        host.rom_crc32 = crc32(&host.wram[..read]);
        true
    }

    /// `GBALoadBIOS`.
    ///
    /// The bus reads `memory.bios` through the host on every access, so replacing the image is
    /// all a BIOS change needs: a CPU already fetching from the BIOS keeps reading `host.bios`.
    pub fn load_bios(&mut self, file: &mut dyn File) -> bool {
        if file.size() != GBA_SIZE_BIOS {
            return false;
        }
        file.seek(0, crate::vfs::Seek::Start);
        let mut bios = vec![0u8; GBA_SIZE_BIOS];
        if file.read(&mut bios) != GBA_SIZE_BIOS {
            return false;
        }
        let host = self.host_mut();
        host.bios = bios;
        host.bios_loaded = true;
        host.bios_checksum = gba_bios_checksum(&host.bios);
        host.io.set_has_bios_file(true);
        true
    }

    /// `GBAUnloadROM`.
    pub fn unload_rom(&mut self) {
        self.host_mut().unload_rom();
        self.memory.clear_agb_print();
        self.host_mut().active_region = -1;
        self.sync_rom_geometry();
    }

    /// `GBAYankROM`: hides the cartridge window, remembers its size and raises the GAME PAK IRQ.
    ///
    /// `GBAReset` restores `romSize`/`romMask` from `yankedRomSize`; a new cartridge clears it
    /// in [`Self::load_rom`] via `GBAUnloadROM`.
    pub fn yank_rom(&mut self) {
        {
            let host = self.host_mut();
            host.yanked_rom_size = host.rom_size;
            host.rom_size = 0;
            host.rom_mask = 0;
            host.raise_irq(GBA_IRQ_GAMEPAK, 0);
        }
        self.sync_rom_geometry();
    }

    /// `GBAGetGameInfo`.
    #[must_use]
    pub fn game_info(&self) -> GameInfo {
        self.host().game_info()
    }

    /// `video.frameskip`.
    #[must_use]
    pub fn frameskip(&self) -> i32 {
        self.host().frameskip()
    }

    /// The current timing clock used by the state serializer.
    #[must_use]
    pub fn clock(&self) -> Clock {
        self.host().clock
    }
}

impl GbaSystem {
    /// `GBACartEReaderQueueCard`: hand a raw e-Reader card image to the next scan.
    pub fn queue_ereader_card(&mut self, data: &[u8]) -> bool {
        self.host_mut().queue_ereader_card(data)
    }

    /// Snapshots the e-Reader device (`Ereader::save_state`).
    ///
    /// `struct GBACartEReader` is not part of `struct GBASerializedState` in the C original
    /// (`// TODO: Serialize these`), so this is a separate host-side snapshot rather than a
    /// change to the C-compatible savestate.
    pub fn save_ereader_state(&self, out: &mut [u8]) -> bool {
        self.host().ereader.save_state(out)
    }

    /// Restores an e-Reader snapshot (`Ereader::load_state`).
    pub fn load_ereader_state(&mut self, data: &[u8]) -> bool {
        self.host_mut().ereader.load_state(data)
    }

    /// `GBASavedataSize`.
    #[must_use]
    pub fn savedata_size(&self) -> usize {
        self.host().savedata_size()
    }

    /// The current save hardware type.
    #[must_use]
    pub fn savedata_type(&self) -> SavedataType {
        self.host().savedata_type()
    }

    /// `GBASavedataMask`.
    pub fn mask_savedata(&mut self, data: &[u8], writeback: bool) {
        self.host_mut().mask_savedata(data, writeback);
    }

    /// `GBASavedataUnmask`.
    pub fn unmask_savedata(&mut self) {
        self.host_mut().unmask_savedata();
    }

    /// `GBASavedataLoad`.
    pub fn load_savedata(&mut self, data: &[u8]) -> bool {
        self.host_mut().load_savedata(data)
    }

    /// `GBASavedataClone`.
    pub fn clone_savedata(&mut self, out: &mut dyn File) -> bool {
        self.host_mut().clone_savedata(out)
    }

    /// `cpu->memory.load8`.
    pub fn bus_read8(&mut self, address: u32) -> u32 {
        self.memory.load8(address, None)
    }

    /// `cpu->memory.load16`.
    pub fn bus_read16(&mut self, address: u32) -> u32 {
        self.memory.load16(address, None)
    }

    /// `cpu->memory.load32`.
    pub fn bus_read32(&mut self, address: u32) -> u32 {
        self.memory.load32(address, None)
    }

    /// `cpu->memory.store8`.
    pub fn bus_write8(&mut self, address: u32, value: u8) {
        self.memory.store8(address, value, None);
    }

    /// `cpu->memory.store16`.
    pub fn bus_write16(&mut self, address: u32, value: u16) {
        self.memory.store16(address, value, None);
    }

    /// `cpu->memory.store32`.
    pub fn bus_write32(&mut self, address: u32, value: u32) {
        self.memory.store32(address, value, None);
    }

    /// `GBAView8`.
    #[must_use]
    pub fn view8(&mut self, address: u32) -> u8 {
        self.memory.view8(address)
    }

    /// `GBAView16`.
    #[must_use]
    pub fn view16(&mut self, address: u32) -> u16 {
        self.memory.view16(address)
    }

    /// `GBAView32`.
    #[must_use]
    pub fn view32(&mut self, address: u32) -> u32 {
        self.memory.view32(address)
    }

    /// `GBAPatch8`.
    pub fn patch8(&mut self, address: u32, value: u8) {
        let _ = self.memory.patch8(address, value);
    }

    /// `GBAPatch16`.
    pub fn patch16(&mut self, address: u32, value: u16) {
        let _ = self.memory.patch16(address, value);
    }

    /// `GBAPatch32`.
    pub fn patch32(&mut self, address: u32, value: u32) {
        let _ = self.memory.patch32(address, value);
    }
}

/// The [`Dma`] host for transfers: every load and store is the memory bus the CPU uses.
///
/// `dma.c` calls `cpu->memory.load16`/`store32`, i.e. `GBALoad*`/`GBAStore*` with open-bus,
/// waitstate, ROM-window, patch and save semantics. This host gives the DMA unit the same path
/// by borrowing [`Memory<SystemHost>`] for the duration of [`Dma::event`]; the scheduling-only
/// callbacks (`GBADMAWriteCNT_HI`, `GBADMAUpdate`, hblank/vblank hooks) keep using
/// [`SystemHost`]'s [`gba_dma::Gba`] implementation, which never transfers.
struct DmaBus<'a> {
    memory: &'a mut Memory<SystemHost>,
}

impl<'a> DmaBus<'a> {
    const fn new(memory: &'a mut Memory<SystemHost>) -> Self {
        Self { memory }
    }
}

impl gba_dma::Gba for DmaBus<'_> {
    fn io_read(&self, index: usize) -> u16 {
        self.memory.host().io.io()[index]
    }
    fn io_write(&mut self, index: usize, value: u16) {
        self.memory.host_mut().io.io_mut()[index] = value;
    }
    fn load16(&mut self, address: u32) -> u32 {
        self.memory.load16(address, None)
    }
    fn load32(&mut self, address: u32) -> u32 {
        self.memory.load32(address, None)
    }
    fn store16(&mut self, address: u32, value: u16) {
        self.memory.store16(address, value, None);
    }
    fn store32(&mut self, address: u32, value: u32) {
        self.memory.store32(address, value, None);
    }
    fn bus(&self) -> u32 {
        self.memory.host().bus
    }
    fn set_bus(&mut self, value: u32) {
        self.memory.host_mut().bus = value;
    }
    fn current_time(&self) -> i32 {
        self.memory.host().current_time()
    }
    fn schedule_dma_event(&mut self, delay: i32) {
        let now = self.memory.host().current_time();
        self.memory.host_mut().dma_event_at = Some(now.wrapping_add(delay));
    }
    fn deschedule_dma_event(&mut self) {
        self.memory.host_mut().dma_event_at = None;
    }
    fn configure_dma_event(&mut self, _priority: u32) {}
    fn cpu_pc(&self) -> u32 {
        self.memory.host().cpu.state.regs.gprs[arm_core::ARM_PC] as u32
    }
    fn dma_pc(&self) -> u32 {
        self.memory.host().dma_pc
    }
    fn set_dma_pc(&mut self, pc: u32) {
        self.memory.host_mut().dma_pc = pc;
    }
    fn set_cpu_blocked(&mut self, blocked: bool) {
        self.memory.host_mut().cpu_blocked = blocked;
    }
    fn set_performing_dma(&mut self, value: i32) {
        self.memory.host_mut().performing_dma = value;
    }
    fn set_dma_access(&mut self, active: bool) {
        self.memory.host_mut().access_source = if active {
            MemoryAccessSource::Dma
        } else {
            MemoryAccessSource::Program
        };
    }
    fn raise_irq(&mut self, irq: u32, cycles_late: u32) {
        self.memory.host_mut().raise_irq(irq as u8, cycles_late);
    }
    fn vcount(&self) -> u16 {
        self.memory.host().vcount() as u16
    }
    fn waitstates_seq32(&self, region: usize) -> i32 {
        self.memory.waitstates_seq32(region)
    }
    fn waitstates_seq16(&self, region: usize) -> i32 {
        self.memory.waitstates_seq16(region)
    }
    fn waitstates_nonseq32(&self, region: usize) -> i32 {
        self.memory.waitstates_nonseq32(region)
    }
    fn waitstates_nonseq16(&self, region: usize) -> i32 {
        self.memory.waitstates_nonseq16(region)
    }
    fn savedata_kind(&self) -> SavedataKind {
        dma_savedata_kind(self.memory.host().savedata_type())
    }
    fn init_eeprom(&mut self) {
        self.memory.host_mut().init_eeprom();
    }
    fn read_eeprom(&mut self) -> u16 {
        self.memory
            .host_mut()
            .with_savedata(|savedata, host| savedata.read_eeprom(host))
    }
    fn write_eeprom(&mut self, value: u16, size: u32) {
        self.memory
            .host_mut()
            .with_savedata(|savedata, host| savedata.write_eeprom(host, value, size));
    }
}

fn dma_savedata_kind(savedata_type: SavedataType) -> SavedataKind {
    match savedata_type {
        SavedataType::Sram => SavedataKind::Sram,
        SavedataType::Sram512 => SavedataKind::Sram512,
        SavedataType::Flash512 => SavedataKind::Flash512,
        SavedataType::Flash1m => SavedataKind::Flash1m,
        SavedataType::Eeprom => SavedataKind::Eeprom,
        SavedataType::Eeprom512 => SavedataKind::Eeprom512,
        SavedataType::AutoDetect => SavedataKind::Detect,
        SavedataType::ForceNone => SavedataKind::None,
    }
}

impl Default for GbaSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemHost {
    fn unload_rom(&mut self) {
        self.rom.clear();
        self.rom_file.clear();
        self.rom_size = 0;
        self.rom_mask = 0;
        self.pristine_size = 0;
        self.yanked_rom_size = 0;
        self.is_pristine = false;
        self.rom_crc32 = 0;
        self.cart_unl = UnlCart::default();
        self.matrix = Matrix::default();
    }

    fn detect_unlicensed_cart(&mut self) {
        if self.rom.is_empty() {
            return;
        }
        // `gba->romVf->size()`: the file length, not the 32 MiB window.
        let file_size = if self.rom_file.is_empty() {
            self.pristine_size
        } else {
            self.rom_file.len()
        };
        let multicart = self
            .cart_unl
            .detect(&self.rom, self.rom_size, file_size, self.rom_crc32);
        if multicart {
            // `GBAUnlCartDetect` makes the cartridge file the ROM backing store and leaves
            // `romSize` alone; `GBASavedataInitSRAM` supplies the save medium.
            self.is_pristine = false;
            self.init_sram();
            let size = self.rom_size.min(self.rom.len()).min(self.rom_file.len());
            if size != 0 {
                self.rom[..size].copy_from_slice(&self.rom_file[..size]);
            }
        }
    }
}

impl MemoryHost for SystemHost {
    fn bios(&self) -> &[u8] {
        &self.bios
    }
    fn wram(&self) -> &[u8] {
        &self.wram
    }
    fn wram_mut(&mut self) -> &mut [u8] {
        &mut self.wram
    }
    fn iwram(&self) -> &[u8] {
        &self.iwram
    }
    fn iwram_mut(&mut self) -> &mut [u8] {
        &mut self.iwram
    }
    fn palette(&self) -> &[u8] {
        &self.pram
    }
    fn palette_mut(&mut self) -> &mut [u8] {
        &mut self.pram
    }
    fn vram(&self) -> &[u8] {
        &self.vram
    }
    fn vram_mut(&mut self) -> &mut [u8] {
        &mut self.vram
    }
    fn oam(&self) -> &[u8] {
        &self.oam
    }
    fn oam_mut(&mut self) -> &mut [u8] {
        &mut self.oam
    }
    fn rom(&self) -> &[u8] {
        &self.rom
    }
    fn rom_mut(&mut self) -> &mut [u8] {
        &mut self.rom
    }

    fn io_read(&mut self, address: u32) -> u16 {
        Io::read(self, address)
    }
    fn io_write(&mut self, address: u32, value: u16) {
        Io::write(self, address, value);
    }
    fn io_write8(&mut self, address: u32, value: u8) {
        Io::write8(self, address, value);
    }
    fn io_write32(&mut self, address: u32, value: u32) {
        Io::write32(self, address, value);
    }
    fn io_peek(&self, address: u32) -> u16 {
        self.io.io()[((address as usize) & 0x3FE) >> 1]
    }

    fn display_mode(&self) -> u8 {
        (self.io.io()[GBA_REG_DISPCNT] & 0x7) as u8
    }
    fn video_stall_mask(&self) -> u32 {
        self.units
            .borrow()
            .video
            .as_ref()
            .map_or(0, |video| video.stall_mask())
    }
    fn video_event_until(&self) -> i32 {
        let units = self.units.borrow();
        units
            .video
            .as_ref()
            .map_or(i32::MAX, |video| video.next_event_time(self))
    }
    fn write_vram(&mut self, address: u32) {
        // The bus notifies once per stored halfword: 8/16-bit stores report the aligned
        // halfword, while a 32-bit store reports `offset` and `offset + 2`. Copy the whole
        // halfword so the renderer mirror sees every byte the store wrote.
        let offset = address as usize & (GBA_SIZE_VRAM_BACKING - 2);
        let bytes = u16::from_le_bytes([self.vram[offset], self.vram[offset + 1]]).to_le_bytes();
        self.renderer_updates.record_vram(offset as u32, bytes[0]);
        self.renderer_updates
            .record_vram(offset as u32 + 1, bytes[1]);
    }
    fn write_palette(&mut self, address: u32, value: u16) {
        self.renderer_updates
            .record_palette(address & (GBA_SIZE_PALETTE_RAM as u32 - 2), value);
    }
    fn write_oam(&mut self, index: u32) {
        let offset = ((index as usize) << 1) & (GBA_SIZE_OAM - 1);
        let value = u16::from_le_bytes([self.oam[offset], self.oam[offset + 1]]);
        self.renderer_updates.record_oam(index, value);
    }

    fn pc(&self) -> u32 {
        self.cpu.state.regs.gprs[arm_core::ARM_PC] as u32
    }
    fn set_pc(&mut self, value: u32) {
        self.cpu.state.regs.gprs[arm_core::ARM_PC] = value as i32;
    }
    fn gpr(&self, index: usize) -> u32 {
        self.cpu.state.regs.gprs[index] as u32
    }
    fn set_gpr(&mut self, index: usize, value: u32) {
        self.cpu.state.regs.gprs[index] = value as i32;
    }
    fn execution_mode(&self) -> gba_memory::ExecutionMode {
        match self.cpu.state.execution_mode {
            ExecutionMode::Arm => gba_memory::ExecutionMode::Arm,
            ExecutionMode::Thumb => gba_memory::ExecutionMode::Thumb,
        }
    }
    fn prefetch(&self, index: usize) -> u32 {
        self.cpu.state.prefetch[index]
    }
    fn active_seq_cycles16(&self) -> i32 {
        self.active_cycles[1]
    }
    fn active_nonseq_cycles16(&self) -> i32 {
        self.active_cycles[3]
    }
    fn set_active_cycles(&mut self, seq32: i32, seq16: i32, nonseq32: i32, nonseq16: i32) {
        self.active_cycles = [seq32, seq16, nonseq32, nonseq16];
    }
    fn set_active_mask(&mut self, mask: u32) {
        self.active_mask = mask;
    }
    fn set_access_source(&mut self, source: MemoryAccessSource) {
        self.access_source = source;
    }
    fn performing_dma(&self) -> i32 {
        self.performing_dma
    }
    fn bus(&self) -> u32 {
        self.bus
    }
    fn dma_pc(&self) -> u32 {
        self.dma_pc
    }

    fn savedata_type(&self) -> MemorySavedataType {
        memory_savedata_type(self.savedata_type())
    }
    fn savedata_init_sram(&mut self) {
        self.init_sram();
    }
    fn savedata_init_flash(&mut self) {
        self.init_flash();
    }
    fn savedata_init_eeprom(&mut self) {
        self.init_eeprom();
    }
    fn savedata_read_eeprom(&mut self) -> u16 {
        self.with_savedata(|savedata, host| savedata.read_eeprom(host))
    }
    fn savedata_write_eeprom(&mut self, value: u16, write_size: u32) {
        self.with_savedata(|savedata, host| savedata.write_eeprom(host, value, write_size));
    }
    fn savedata_read_flash(&mut self, address: u16) -> u8 {
        self.with_savedata(|savedata, host| savedata.read_flash(host, address))
    }
    fn savedata_write_flash(&mut self, address: u16, value: u8) {
        self.with_savedata(|savedata, host| savedata.write_flash(host, address, value));
    }
    fn savedata_read_data(&self, offset: u32) -> u8 {
        self.save.get(offset as usize).copied().unwrap_or(0)
    }
    fn savedata_write_data(&mut self, offset: u32, value: u8) {
        let offset = offset as usize;
        if offset < self.save.len() {
            self.save[offset] = value;
        }
    }
    fn savedata_mark_dirty(&mut self) {
        self.with_savedata(|savedata, _| savedata.mark_dirty());
    }

    fn has_gpio(&self) -> bool {
        self.cart_hw.devices & HW_GPIO != 0
    }
    fn has_ereader(&self) -> bool {
        self.cart_hw.devices & HW_EREADER != 0
    }
    fn ereader_read(&mut self, address: u32) -> u16 {
        self.ereader.read(address)
    }
    fn ereader_read_flash(&mut self, address: u32) -> u8 {
        self.ereader.read_flash(address)
    }
    fn ereader_write(&mut self, address: u32, value: u16) {
        self.ereader.write(address, value);
    }
    fn ereader_write_flash(&mut self, address: u32, value: u8) {
        self.ereader.write_flash(address, value);
        while let Some((irq, cycles_late)) = self.ereader.pop_irq() {
            SystemHost::raise_irq(self, irq, cycles_late);
        }
    }
    fn gpio_write(&mut self, address: u32, value: u16) {
        let now = self.current_time();
        let vba_bug_compat = self.vba_bug_compat;
        let rotation = self.rotation.as_deref_mut();
        let luminance = self.luminance.as_deref_mut();
        let rumble = self.rumble_sink.as_deref_mut();
        let last_rumble = &mut self.last_rumble;
        let mut host = CartRuntime {
            vba_bug_compat,
            now,
            rotation,
            luminance,
            rumble,
            last_rumble,
        };
        let base = if self.cart_unl.typ == UnlCartType::Multicart || self.rom.len() < 0xCA {
            None
        } else {
            Some(&mut self.rom[0xC4..0xCA])
        };
        self.cart_hw.gpio_write(address, value, &mut host, base);
    }
    fn has_tilt(&self) -> bool {
        self.cart_hw.devices & HW_TILT != 0
    }
    fn tilt_read(&mut self, address: u32) -> u8 {
        self.cart_hw.tilt_read(address)
    }
    fn tilt_write(&mut self, address: u32, value: u8) {
        let now = self.current_time();
        let vba_bug_compat = self.vba_bug_compat;
        let rotation = self.rotation.as_deref_mut();
        let luminance = self.luminance.as_deref_mut();
        let rumble = self.rumble_sink.as_deref_mut();
        let last_rumble = &mut self.last_rumble;
        let mut host = CartRuntime {
            vba_bug_compat,
            now,
            rotation,
            luminance,
            rumble,
            last_rumble,
        };
        self.cart_hw.tilt_write(address, value, &mut host);
    }

    fn matrix_size(&self) -> u32 {
        self.matrix.size
    }
    fn matrix_write(&mut self, address: u32, value: u32) {
        let source = if self.rom_file.is_empty() {
            None
        } else {
            Some(self.rom_file.as_slice())
        };
        self.matrix.write(address, value, source, &mut self.rom);
    }
    fn matrix_write16(&mut self, address: u32, value: u16) {
        let source = if self.rom_file.is_empty() {
            None
        } else {
            Some(self.rom_file.as_slice())
        };
        self.matrix.write16(address, value, source, &mut self.rom);
    }
    fn unl_type(&self) -> gba_memory::UnlType {
        memory_unl_type(self.cart_unl.typ)
    }
    fn unl_write_rom(&mut self, address: u32, value: u16) {
        self.cart_unl.write_rom(address, value);
    }
    fn unl_write_sram(&mut self, address: u32, value: u8) {
        if self.save.len() < gba_cart_hardware::GBA_SIZE_SRAM {
            self.save.resize(gba_cart_hardware::GBA_SIZE_SRAM, 0);
        }
        let now = self.current_time();
        self.cart_unl
            .write_sram(address & 0xFFFF, value, &mut self.save, now);
    }
    fn vfame_pattern(&self, address: u32, bits: u32) -> u32 {
        gba_cart_hardware::vfame_pattern_value(address, bits)
    }
}

/// The cartridge host handed to [`gba_cart_hardware`] while a GPIO register is written.
struct CartRuntime<'a> {
    vba_bug_compat: bool,
    now: i32,
    rotation: Option<&'a mut (dyn RotationSource + 'static)>,
    luminance: Option<&'a mut (dyn LuminanceSource + 'static)>,
    rumble: Option<&'a mut (dyn Rumble + 'static)>,
    last_rumble: &'a mut i32,
}

impl CartHost for CartRuntime<'_> {
    fn vba_bug_compat(&self) -> bool {
        self.vba_bug_compat
    }
    fn unix_time(&mut self) -> i64 {
        unix_now()
    }
    fn current_time(&self) -> i32 {
        self.now
    }
    fn has_rumble(&self) -> bool {
        self.rumble.is_some()
    }
    fn set_rumble(&mut self, enable: bool, now: i32) {
        let since_last = now.wrapping_sub(*self.last_rumble);
        *self.last_rumble = now;
        if let Some(rumble) = self.rumble.as_mut() {
            rumble.set_rumble(enable, since_last as u32);
        }
    }
    fn gyro_z(&mut self) -> Option<i32> {
        let rotation = self.rotation.as_mut()?;
        rotation.sample();
        Some(rotation.read_gyro_z())
    }
    fn tilt(&mut self) -> Option<(i32, i32)> {
        let rotation = self.rotation.as_mut()?;
        rotation.sample();
        Some((rotation.read_tilt_x(), rotation.read_tilt_y()))
    }
    fn luminance(&mut self) -> Option<u8> {
        Some(match self.luminance.as_mut() {
            Some(source) => {
                source.sample();
                source.read_luminance()
            }
            None => GBA_DEFAULT_LUMINANCE,
        })
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

fn memory_savedata_type(savedata_type: SavedataType) -> MemorySavedataType {
    match savedata_type {
        SavedataType::AutoDetect => MemorySavedataType::AutoDetect,
        SavedataType::ForceNone => MemorySavedataType::ForceNone,
        SavedataType::Sram => MemorySavedataType::Sram,
        SavedataType::Flash512 => MemorySavedataType::Flash512,
        SavedataType::Flash1m => MemorySavedataType::Flash1M,
        SavedataType::Eeprom => MemorySavedataType::Eeprom,
        SavedataType::Eeprom512 => MemorySavedataType::Eeprom512,
        SavedataType::Sram512 => MemorySavedataType::Sram512,
    }
}

fn memory_unl_type(unl_type: UnlCartType) -> gba_memory::UnlType {
    match unl_type {
        UnlCartType::None => gba_memory::UnlType::None,
        UnlCartType::Vfame => gba_memory::UnlType::Vfame,
        UnlCartType::Multicart => gba_memory::UnlType::Multicart,
    }
}

fn overrides_unl_type(unl_type: UnlCartType) -> gba_overrides::UnlCartType {
    match unl_type {
        UnlCartType::None => gba_overrides::UnlCartType::None,
        UnlCartType::Vfame => gba_overrides::UnlCartType::Vfame,
        UnlCartType::Multicart => gba_overrides::UnlCartType::Multicart,
    }
}

impl IoHost for SystemHost {
    fn read_io(&self, index: usize) -> u16 {
        self.io.io()[index]
    }
    fn write_io(&mut self, index: usize, value: u16) {
        self.io.io_mut()[index] = value;
    }
    fn video_write_register(&mut self, address: u16, value: u16) -> u16 {
        self.with_video(|video, host| {
            video.write_register(host, address, value);
            <Self as IoHost>::read_io(host, ((address as usize) & 0x3FE) >> 1)
        })
    }
    fn write_dispstat(&mut self, value: u16) -> u16 {
        self.with_video(|video, host| video.write_dispstat(host, value))
    }
    fn audio_enabled(&self) -> bool {
        self.io.io()[GBA_REG_SOUNDCNT_X] & 0x80 != 0
    }
    fn audio_sample(&mut self) {
        let now = self.current_time();
        self.with_audio(|audio, _| audio.sample(now));
    }
    fn audio_write_sound1cnt_lo(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound1cnt_lo(host, value));
    }
    fn audio_write_sound1cnt_hi(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound1cnt_hi(host, value));
    }
    fn audio_write_sound1cnt_x(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound1cnt_x(host, value));
    }
    fn audio_write_sound2cnt_lo(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound2cnt_lo(host, value));
    }
    fn audio_write_sound2cnt_hi(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound2cnt_hi(host, value));
    }
    fn audio_write_sound3cnt_lo(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound3cnt_lo(host, value));
    }
    fn audio_write_sound3cnt_hi(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound3cnt_hi(host, value));
    }
    fn audio_write_sound3cnt_x(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound3cnt_x(host, value));
    }
    fn audio_write_sound4cnt_lo(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound4cnt_lo(host, value));
    }
    fn audio_write_sound4cnt_hi(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_sound4cnt_hi(host, value));
    }
    fn audio_write_soundcnt_lo(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_soundcnt_lo(host, value));
    }
    fn audio_write_soundcnt_hi(&mut self, value: u16) {
        self.with_audio(|audio, _| audio.write_soundcnt_hi(value));
    }
    fn audio_write_soundcnt_x(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_soundcnt_x(host, value));
    }
    fn audio_write_soundbias(&mut self, value: u16) {
        self.with_audio(|audio, host| audio.write_soundbias(host, value));
    }
    fn audio_write_wave_ram(&mut self, bank: usize, value: u32) {
        self.with_audio(|audio, host| audio.write_wave_ram(host, bank, value));
    }
    fn audio_read_wave_ram(&mut self, bank: usize) -> u32 {
        self.with_audio(|audio, host| audio.read_wave_ram(host, bank))
    }
    fn audio_write_fifo(&mut self, address: u32, value: u32) -> u32 {
        self.with_audio(|audio, _| audio.write_fifo(address, value))
    }
    fn audio_write_nr11(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr11(host, value));
    }
    fn audio_write_nr12(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr12(host, value));
    }
    fn audio_write_nr13(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr13(host, value));
    }
    fn audio_write_nr14(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr14(host, value));
    }
    fn audio_write_nr21(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr21(host, value));
    }
    fn audio_write_nr22(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr22(host, value));
    }
    fn audio_write_nr23(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr23(host, value));
    }
    fn audio_write_nr24(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr24(host, value));
    }
    fn audio_write_nr31(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr31(host, value));
    }
    fn audio_write_nr33(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr33(host, value));
    }
    fn audio_write_nr34(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr34(host, value));
    }
    fn audio_write_nr41(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr41(host, value));
    }
    fn audio_write_nr42(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr42(host, value));
    }
    fn audio_write_nr43(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr43(host, value));
    }
    fn audio_write_nr44(&mut self, value: u8) {
        self.with_audio(|audio, host| audio.psg.write_nr44(host, value));
    }
    fn audio_set_ch3_volume(&mut self, value: u8) {
        self.with_audio(|audio, _| audio.psg.ch3.volume = i32::from(value));
    }
    fn dma_write_sad(&mut self, dma: usize, value: u32) -> u32 {
        if let Some(source) = self.try_with_dma(|unit, _| unit.write_sad(dma, value)) {
            source
        } else {
            self.pending_dma_writes
                .push(PendingDmaWrite::Source(dma, value));
            // Mirrors `write_sad`'s masks until the write is replayed.
            value & if dma == 0 { 0x07FF_FFFE } else { 0x0FFF_FFFE }
        }
    }
    fn dma_write_dad(&mut self, dma: usize, value: u32) -> u32 {
        if let Some(dest) = self.try_with_dma(|unit, _| unit.write_dad(dma, value)) {
            dest
        } else {
            self.pending_dma_writes
                .push(PendingDmaWrite::Destination(dma, value));
            value & if dma == 3 { 0x0FFF_FFFE } else { 0x07FF_FFFE }
        }
    }
    fn dma_write_cnt_hi(&mut self, dma: usize, value: u16) -> u16 {
        if let Some(control) = self.try_with_dma(|unit, host| unit.write_cnt_hi(host, dma, value)) {
            control
        } else {
            self.pending_dma_writes
                .push(PendingDmaWrite::Control(dma, value));
            // Mirrors `write_cnt_hi`'s control masks until the write is replayed.
            value & if dma < 3 { 0xF7E0 } else { 0xFFE0 }
        }
    }
    fn timer_write_tmcnt_lo(&mut self, timer: usize, value: u16) {
        self.with_timers(|timers, _| timers.write_tmcnt_lo(timer, value));
    }
    fn timer_write_tmcnt_hi(&mut self, timer: usize, value: u16) {
        self.with_timers(|timers, host| timers.write_tmcnt_hi(host, timer, value));
    }
    fn timer_update_register(&mut self, timer: usize, cycles: i32) {
        self.with_timers(|timers, host| {
            let _ = timers.read_tmcnt_lo(host, timer);
            let _ = cycles;
        });
    }
    fn sio_write_rcnt(&mut self, value: u16) {
        self.with_sio(|sio, _| sio.write_rcnt(value));
    }
    fn sio_write_siocnt(&mut self, value: u16) {
        self.with_sio(|sio, host| sio.write_siocnt(host, value));
    }
    fn sio_write_register(&mut self, address: u16, value: u16) -> u16 {
        let register = sio_register(address);
        match register {
            Some(register) => self.with_sio(|sio, host| sio.write_register(host, register, value)),
            None => value,
        }
    }
    fn sio_read_siocnt(&self) -> u16 {
        self.units
            .borrow()
            .sio
            .as_ref()
            .map_or(0, gba_sio::Sio::siocnt)
    }
    fn sio_read_rcnt(&self) -> u16 {
        self.units
            .borrow()
            .sio
            .as_ref()
            .map_or(0, gba_sio::Sio::rcnt)
    }
    fn read_keys(&mut self) {
        // `GBAIORead` only refreshes `gba->keysActive` from the key callback; `gba->keysLast`
        // belongs to `GBATestKeypadIRQ` and the `KEYCNT` merge. The port has no key callback
        // here (keys arrive through `GbaCore::set_keys`), so a `KEYINPUT` read leaves it alone.
    }
    fn keys_active(&self) -> u16 {
        self.keys_active
    }
    fn allow_opposing_directions(&self) -> bool {
        self.allow_opposing_directions
    }
    fn keys_last(&self) -> u16 {
        self.keys_last
    }
    fn set_keys_last(&mut self, value: u16) {
        self.keys_last = value;
    }
    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        SystemHost::raise_irq(self, irq, cycles_late);
    }
    fn test_irq(&mut self, cycles_late: u32) {
        SystemHost::test_irq(self, cycles_late);
    }
    fn in_bios(&self) -> bool {
        self.active_region == GBA_REGION_BIOS
    }
    fn clear_halt_pending(&mut self) {
        self.halt_pending = false;
    }
    fn halt(&mut self) {
        SystemHost::halt(self);
    }
    fn stop(&mut self) {
        SystemHost::stop(self);
    }
    fn adjust_waitstates(&mut self, value: u16) {
        self.pending_waitstates = Some(value);
    }
    fn adjust_ewram_waitstates(&mut self, value: u16) {
        self.pending_ewram_waitstates = Some(value);
    }
    fn debug(&mut self, value: u16) {
        self.debug = true;
        self.bios_stall = u32::from(value);
    }
    fn debug_enabled(&self) -> bool {
        self.debug
    }
    fn set_debug_enabled(&mut self, enabled: bool) {
        self.debug = enabled;
    }
    fn write_debug_string16(&mut self, offset: usize, value: u16) {
        let bytes = value.to_le_bytes();
        for (index, byte) in bytes.into_iter().enumerate() {
            if let Some(slot) = self.debug_string.get_mut(offset + index) {
                *slot = byte;
            }
        }
    }
    fn write_debug_string32(&mut self, offset: usize, value: u32) {
        let bytes = value.to_le_bytes();
        for (index, byte) in bytes.into_iter().enumerate() {
            if let Some(slot) = self.debug_string.get_mut(offset + index) {
                *slot = byte;
            }
        }
    }
    fn write_debug_string8(&mut self, offset: usize, value: u8) {
        if let Some(slot) = self.debug_string.get_mut(offset) {
            *slot = value;
        }
    }
    fn load_bad(&mut self) -> u16 {
        self.cpu.state.prefetch[1] as u16
    }
    fn has_bios_file(&self) -> bool {
        self.bios_loaded
    }
}

fn sio_register(address: u16) -> Option<SioRegister> {
    match address {
        0x120 => Some(SioRegister::Siomulti0),
        0x122 => Some(SioRegister::Siomulti1),
        0x124 => Some(SioRegister::Siomulti2),
        0x126 => Some(SioRegister::Siomulti3),
        0x12A => Some(SioRegister::SiomltSend),
        0x140 => Some(SioRegister::Joycnt),
        0x150 => Some(SioRegister::JoyRecvLo),
        0x152 => Some(SioRegister::JoyRecvHi),
        0x154 => Some(SioRegister::JoyTransLo),
        0x156 => Some(SioRegister::JoyTransHi),
        0x158 => Some(SioRegister::Joystat),
        _ => None,
    }
}

impl VideoHost for SystemHost {
    fn read_io(&self, address: u16) -> u16 {
        self.io.io()[((address as usize) & 0x3FE) >> 1]
    }
    fn write_io(&mut self, address: u16, value: u16) {
        self.io.io_mut()[((address as usize) & 0x3FE) >> 1] = value;
    }
    fn read_vram(&self, address: u32) -> u8 {
        self.vram[(address as usize) & (GBA_SIZE_VRAM_BACKING - 1)]
    }
    fn write_vram(&mut self, address: u32, value: u8) {
        let index = address as usize & (GBA_SIZE_VRAM_BACKING - 1);
        self.vram[index] = value;
        self.renderer_updates.record_vram(address, value);
    }
    fn read_pram(&self, address: u32) -> u8 {
        self.pram[(address as usize) & (GBA_SIZE_PALETTE_RAM - 1)]
    }
    fn write_pram(&mut self, address: u32, value: u8) {
        let address = address & (GBA_SIZE_PALETTE_RAM as u32 - 1);
        self.pram[address as usize] = value;
        let pair = address as usize & !1;
        let value = u16::from_le_bytes([self.pram[pair], self.pram[pair + 1]]);
        self.renderer_updates.record_palette(pair as u32, value);
    }
    fn read_oam(&self, address: u32) -> u8 {
        self.oam[(address as usize) & (GBA_SIZE_OAM - 1)]
    }
    fn write_oam(&mut self, address: u32, value: u8) {
        let address = address & (GBA_SIZE_OAM as u32 - 1);
        self.oam[address as usize] = value;
        let pair = address as usize & !1;
        let value = u16::from_le_bytes([self.oam[pair], self.oam[pair + 1]]);
        self.renderer_updates.record_oam((pair >> 1) as u32, value);
    }
    fn full_bios(&self) -> bool {
        self.bios_loaded
    }
    fn cycle_delta(&self) -> i32 {
        self.clock.relative_cycles
    }
    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        SystemHost::raise_irq(self, irq, cycles_late);
    }
    fn dma_hblank(&mut self, cycles_late: i32) {
        self.with_dma(|dma, host| dma.run_hblank(host, cycles_late));
    }
    fn dma_vblank(&mut self, cycles_late: i32) {
        self.with_dma(|dma, host| dma.run_vblank(host, cycles_late));
    }
    fn dma_display_start(&mut self, cycles_late: i32) {
        self.with_dma(|dma, host| dma.run_display_start(host, cycles_late));
    }
    fn frame_started(&mut self) {
        self.video_events.push(FrameEvent::FrameStarted);
    }
    fn frame_ended(&mut self) {
        // `GBAFrameEnded`: the rumble integrator closes its period once per frame.
        if self.rumble_sink.is_some() {
            self.last_rumble = self.current_time();
            if let Some(rumble) = self.rumble_sink.as_mut() {
                rumble.integrate(crate::VIDEO_TOTAL_LENGTH as u32);
            }
        }
        self.video_events.push(FrameEvent::FrameEnded);
    }
    fn post_frame(&mut self) {
        self.video_events.push(FrameEvent::PostFrame);
    }
    fn interrupt(&mut self) {
        self.video_events.push(FrameEvent::Interrupt);
    }
}

impl AudioHost for SystemHost {
    fn current_time(&self) -> i32 {
        self.current_time()
    }
    fn schedule(&mut self, event: AudioEvent, cycles: i32) {
        let index = audio_event_index(event);
        self.audio_events[index] = Some(self.current_time().wrapping_add(cycles));
    }
    fn deschedule(&mut self, event: AudioEvent) {
        self.audio_events[audio_event_index(event)] = None;
    }
    fn until(&self, event: AudioEvent) -> i32 {
        match self.audio_events[audio_event_index(event)] {
            None => i32::MAX,
            Some(when) => when.wrapping_sub(self.current_time()),
        }
    }
    fn read_io16(&self, index: usize) -> u16 {
        self.io.io()[index]
    }
    fn write_io16(&mut self, index: usize, value: u16) {
        self.io.io_mut()[index] = value;
    }
    fn dma_fifo(&self, channel: i32) -> Option<gba_audio::DmaFifo> {
        let units = self.units.borrow();
        let unit = units.dma.as_ref()?;
        let channel = unit.channels.get(channel as usize)?;
        Some(gba_audio::DmaFifo {
            reg: channel.reg,
            dest: channel.dest,
            source_offset: channel.source_offset,
            dest_offset: channel.dest_offset,
            when: channel.when as u32,
            next_count: channel.next_count,
        })
    }
    fn set_dma_fifo(&mut self, channel: i32, fifo: gba_audio::DmaFifo) {
        self.with_dma(|unit, _| {
            if let Some(channel) = unit.channels.get_mut(channel as usize) {
                channel.reg = fifo.reg;
                channel.dest = fifo.dest;
                channel.source_offset = fifo.source_offset;
                channel.dest_offset = fifo.dest_offset;
                channel.when = fifo.when as i32;
                channel.next_count = fifo.next_count;
            }
        });
    }
    fn recalculate_dma_cycles(&mut self) {
        self.with_dma(|dma, host| dma.recalculate_cycles(host));
    }
    fn dma_update(&mut self) {
        self.with_dma(|dma, host| dma.update(host));
    }
    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.audio_buffer.extend_from_slice(samples);
    }
    fn clear_audio_buffer(&mut self) {
        self.audio_buffer.clear();
    }
    fn audio_buffer_available(&self) -> usize {
        self.audio_buffer.len()
    }
    fn post_audio_frame(&mut self, _left: i16, _right: i16) {}
    fn post_audio_buffer(&mut self, _available: usize) {}
    fn audio_rate_changed(&mut self, _rate: u32) {}
    fn produce_audio(&mut self) -> bool {
        true
    }
    fn interrupt(&mut self) {
        self.video_events.push(FrameEvent::Interrupt);
    }
}

fn audio_event_index(event: AudioEvent) -> usize {
    match event {
        AudioEvent::Frame => 0,
        AudioEvent::Sample => 1,
    }
}

impl TimerHost for SystemHost {
    fn read_register(&self, register: TimerRegister) -> u16 {
        self.io.io()[timer_register_index(register)]
    }
    fn write_register(&mut self, register: TimerRegister, value: u16) {
        self.io.io_mut()[timer_register_index(register)] = value;
    }
    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        SystemHost::raise_irq(self, irq, cycles_late);
    }
    fn cycle_delta(&self) -> i32 {
        self.clock.relative_cycles
    }
}

#[must_use]
fn timer_register_index(register: TimerRegister) -> usize {
    let timer = register.timer();
    match register {
        TimerRegister::Counter(_) => (0x100 + timer * 4) >> 1,
        TimerRegister::Control(_) => (0x102 + timer * 4) >> 1,
    }
}

impl SioHost for SystemHost {
    fn read_register(&self, register: SioRegister) -> u16 {
        self.io.io()[register.index()]
    }
    fn write_register(&mut self, register: SioRegister, value: u16) {
        self.io.io_mut()[register.index()] = value;
    }
    fn schedule_transfer(&mut self, cycles: i32) {
        self.sio_event_at = Some(self.current_time().wrapping_add(cycles));
        if let Some(link) = &self.sio_link {
            link.set_complete_event(self.sio_event_at);
        }
    }
    fn deschedule_transfer(&mut self) {
        self.sio_event_at = None;
        if let Some(link) = &self.sio_link {
            link.set_complete_event(None);
        }
    }
    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        SystemHost::raise_irq(self, irq, cycles_late);
    }
}

impl SaveHost for SystemHost {
    fn save_len(&self) -> usize {
        self.save.len()
    }
    fn read_save(&self, offset: usize) -> u8 {
        self.save.get(offset).copied().unwrap_or(0)
    }
    fn write_save(&mut self, offset: usize, value: u8) {
        if offset < self.save.len() {
            self.save[offset] = value;
        }
    }
    fn fill_save(&mut self, offset: usize, len: usize, value: u8) {
        let end = (offset + len).min(self.save.len());
        if offset < end {
            self.save[offset..end].fill(value);
        }
    }
    fn resize_save(&mut self, size: usize) {
        self.save.resize(size, 0);
    }
    fn save_sync(&mut self, offset: usize, len: usize) -> bool {
        offset + len <= self.save.len()
    }
    fn save_writeable(&self) -> bool {
        self.save_writeable
    }
    fn current_time(&self) -> i32 {
        self.current_time()
    }
    fn dust_scheduled(&self) -> bool {
        self.dust_at.is_some()
    }
    fn schedule_dust(&mut self, delay: i32) {
        self.dust_at = Some(self.current_time().wrapping_add(delay));
    }
    fn deschedule_dust(&mut self) {
        self.dust_at = None;
    }
    fn dust_when(&self) -> i32 {
        self.dust_at.unwrap_or(0)
    }
    fn memory_blocks_changed(&mut self) {}
    fn savedata_synced(&mut self) {
        // `GBASavedataRTCWrite`: append/refresh the RTC snapshot past the save data.
        if self.cart_hw.devices & HW_RTC == 0 || !self.save_writeable {
            return;
        }
        let offset = self.save.len() & !0xFF;
        let buffer = self.cart_hw.rtc.save_buffer();
        let end = offset + buffer.len();
        if end > self.save.len() {
            self.save.resize(end, 0);
        }
        self.save[offset..end].copy_from_slice(&buffer);
    }
}

impl gba_dma::Gba for SystemHost {
    fn io_read(&self, index: usize) -> u16 {
        self.io.io()[index]
    }
    fn io_write(&mut self, index: usize, value: u16) {
        self.io.io_mut()[index] = value;
    }
    fn load16(&mut self, _address: u32) -> u32 {
        unreachable!("DMA transfers run through DmaBus, not SystemHost")
    }
    fn load32(&mut self, _address: u32) -> u32 {
        unreachable!("DMA transfers run through DmaBus, not SystemHost")
    }
    fn store16(&mut self, _address: u32, _value: u16) {
        unreachable!("DMA transfers run through DmaBus, not SystemHost")
    }
    fn store32(&mut self, _address: u32, _value: u32) {
        unreachable!("DMA transfers run through DmaBus, not SystemHost")
    }
    fn bus(&self) -> u32 {
        self.bus
    }
    fn set_bus(&mut self, value: u32) {
        self.bus = value;
    }
    fn current_time(&self) -> i32 {
        self.current_time()
    }
    fn schedule_dma_event(&mut self, delay: i32) {
        self.dma_event_at = Some(self.current_time().wrapping_add(delay));
    }
    fn deschedule_dma_event(&mut self) {
        self.dma_event_at = None;
    }
    fn configure_dma_event(&mut self, _priority: u32) {}
    fn cpu_pc(&self) -> u32 {
        self.cpu.state.regs.gprs[arm_core::ARM_PC] as u32
    }
    fn dma_pc(&self) -> u32 {
        self.dma_pc
    }
    fn set_dma_pc(&mut self, pc: u32) {
        self.dma_pc = pc;
    }
    fn set_cpu_blocked(&mut self, blocked: bool) {
        self.cpu_blocked = blocked;
    }
    fn set_performing_dma(&mut self, value: i32) {
        self.performing_dma = value;
    }
    fn set_dma_access(&mut self, active: bool) {
        self.access_source = if active {
            MemoryAccessSource::Dma
        } else {
            MemoryAccessSource::Program
        };
    }
    fn raise_irq(&mut self, irq: u32, cycles_late: u32) {
        SystemHost::raise_irq(self, irq as u8, cycles_late);
    }
    fn vcount(&self) -> u16 {
        self.units
            .borrow()
            .video
            .as_ref()
            .map_or(0, |video| video.vcount() as u16)
    }
    fn waitstates_seq32(&self, region: usize) -> i32 {
        self.active_cycles[0] + i32::from(region as u8)
    }
    fn waitstates_seq16(&self, region: usize) -> i32 {
        self.active_cycles[1] + i32::from(region as u8)
    }
    fn waitstates_nonseq32(&self, region: usize) -> i32 {
        self.active_cycles[2] + i32::from(region as u8)
    }
    fn waitstates_nonseq16(&self, region: usize) -> i32 {
        self.active_cycles[3] + i32::from(region as u8)
    }
    fn savedata_kind(&self) -> SavedataKind {
        dma_savedata_kind(self.savedata_type())
    }
    fn init_eeprom(&mut self) {
        SystemHost::init_eeprom(self);
    }
    fn read_eeprom(&mut self) -> u16 {
        self.with_savedata(|savedata, host| savedata.read_eeprom(host))
    }
    fn write_eeprom(&mut self, value: u16, size: u32) {
        self.with_savedata(|savedata, host| savedata.write_eeprom(host, value, size));
    }
}

impl gba_overrides::Gba for SystemHost {
    fn clear_hardware(&mut self) {
        self.cart_hw.clear();
    }
    fn hardware_devices(&self) -> u32 {
        self.cart_hw.devices
    }
    fn set_hardware_devices(&mut self, devices: u32) {
        self.cart_hw.devices = devices;
    }
    fn init_rtc(&mut self) {
        self.cart_hw.init_rtc();
    }
    fn rtc_read(&mut self) {
        // `GBASavedataRTCRead`: the 16-byte RTC snapshot sits at `size & ~0xFF`.
        if !self.save_present {
            return;
        }
        let offset = self.savedata_size() & !0xFF;
        let Some(buffer) = self
            .save
            .get(offset..offset + gba_cart_hardware::RTC_SAVE_BUFFER_SIZE)
        else {
            return;
        };
        self.cart_hw.rtc.read_save_buffer(buffer);
    }
    fn init_gyro(&mut self) {
        self.cart_hw.init_gyro();
    }
    fn init_rumble(&mut self) {
        self.cart_hw.init_rumble();
    }
    fn init_light(&mut self) {
        self.cart_hw.init_light();
    }
    fn init_tilt(&mut self) {
        self.cart_hw.init_tilt();
    }
    fn init_ereader(&mut self) {
        let mut devices = self.cart_hw.devices;
        self.ereader.init(&mut self.save, &mut devices);
        self.cart_hw.devices = devices;
    }
    fn force_savedata(&mut self, save_type: gba_overrides::SaveType) {
        let savedata_type = match save_type {
            gba_overrides::SaveType::AutoDetect => SavedataType::AutoDetect,
            gba_overrides::SaveType::ForceNone => SavedataType::ForceNone,
            gba_overrides::SaveType::Sram => SavedataType::Sram,
            gba_overrides::SaveType::Sram512 => SavedataType::Sram512,
            gba_overrides::SaveType::Flash512 => SavedataType::Flash512,
            gba_overrides::SaveType::Flash1m => SavedataType::Flash1m,
            gba_overrides::SaveType::Eeprom => SavedataType::Eeprom,
            gba_overrides::SaveType::Eeprom512 => SavedataType::Eeprom512,
        };
        self.force_savedata(savedata_type);
    }
    fn set_vba_bug_compat(&mut self, value: bool) {
        self.vba_bug_compat = value;
    }
    fn set_idle_loop(&mut self, value: u32) {
        self.idle_loop = value;
    }
    fn idle_optimization(&self) -> i32 {
        self.idle_optimization
    }
    fn set_idle_optimization(&mut self, value: i32) {
        self.idle_optimization = value;
    }
    fn rom_crc32(&self) -> u32 {
        self.rom_crc32
    }
    fn unl_cart_type(&self) -> gba_overrides::UnlCartType {
        overrides_unl_type(self.cart_unl.typ)
    }
    fn rom(&self) -> Option<&[u8]> {
        if self.rom.is_empty() {
            None
        } else {
            Some(&self.rom)
        }
    }
}

/// `GBAIsROM`.
#[must_use]
pub fn is_rom(file: &mut dyn File) -> bool {
    let mut signature = [0u8; 4];
    if file.seek(3, crate::vfs::Seek::Start) as i64 != 3 {
        return false;
    }
    if file.read(&mut signature) != 4 || signature[0] != 0xEA {
        return false;
    }
    let mut signature2 = [0u8; 1];
    file.seek(0xB2, crate::vfs::Seek::Start);
    if file.read(&mut signature2) != 1 || signature2[0] != 0x96 {
        let mut buffer = [0u8; 0x9C];
        file.seek(0x4, crate::vfs::Seek::Start);
        if file.read(&mut buffer) != buffer.len() {
            return false;
        }
        if buffer.iter().any(|&byte| byte != 0) {
            return false;
        }
    }
    !is_bios(file)
}

/// `GBAIsBIOS`.
#[must_use]
pub fn is_bios(file: &mut dyn File) -> bool {
    file.seek(0, crate::vfs::Seek::Start);
    let mut table = [0u8; 28];
    if file.read(&mut table) != table.len() {
        return false;
    }
    for index in 0..7 {
        if table[4 * index + 3] != 0xEA || table[4 * index + 2] != 0 {
            return false;
        }
    }
    true
}

/// `GBAIsMB`.
#[must_use]
pub fn is_mb(file: &mut dyn File) -> bool {
    if !is_rom(file) {
        return false;
    }
    if file.size() > GBA_SIZE_EWRAM {
        return false;
    }
    if file.seek(0xC0, crate::vfs::Seek::Start) != 0xC0 {
        return false;
    }
    let mut signature = [0u8; 4];
    if file.read(&mut signature) != 4 {
        return false;
    }
    let opcode = u32::from_le_bytes(signature);
    let info = arm_decoder::decode_arm(opcode);
    if info.branch_type == arm_decoder::branch::BRANCH {
        let immediate = info.op1.immediate();
        if immediate <= 0 || immediate == 28 {
            return false;
        } else if immediate != 24 {
            return true;
        }
    }
    let mut pc = 0xC0u32;
    let mut wram_addrs = 0;
    let mut wram_loads = 0;
    let mut rom_addrs = 0;
    let mut rom_loads = 0;
    for _ in 0..128 {
        if file.read(&mut signature) != 4 {
            break;
        }
        pc += 4;
        let opcode = u32::from_le_bytes(signature);
        if (opcode & !0x1FFFF) == GBA_BASE_EWRAM {
            wram_addrs += 1;
        }
        if (opcode & !0x1FFFF) == GBA_BASE_ROM0 {
            rom_addrs += 1;
        }
        let info = arm_decoder::decode_arm(opcode);
        if info.mnemonic != arm_decoder::Mnemonic::Ldr {
            continue;
        }
        if info.operand_format & arm_decoder::OPERAND_MEMORY_1 != 0
            && info.memory.base_reg == arm_decoder::ARM_PC
            && info.memory.format & arm_decoder::MEMORY_IMMEDIATE_OFFSET != 0
        {
            let mut immediate = info.memory.offset.immediate();
            if info.memory.format & arm_decoder::MEMORY_OFFSET_SUBTRACT != 0 {
                immediate = immediate.wrapping_neg();
            }
            let address = immediate.wrapping_add((pc + 8) as i32) as u32;
            if file.seek(address as i64, crate::vfs::Seek::Start) != address as usize {
                break;
            }
            if file.read(&mut signature) != 4 {
                break;
            }
            file.seek(pc as i64, crate::vfs::Seek::Start);
            let loaded = u32::from_le_bytes(signature);
            if (loaded & !0x1FFFF) == GBA_BASE_EWRAM {
                wram_loads += 1;
            }
            if (loaded & !0x1FFFF) == GBA_BASE_ROM0 {
                rom_loads += 1;
            }
        }
    }
    if rom_loads + rom_addrs >= 2 {
        return false;
    }
    wram_loads + wram_addrs != 0
}

#[allow(dead_code)]
const _: u32 = GBA_BASE_IWRAM
    | GBA_BASE_IO
    | GBA_BASE_PALETTE_RAM
    | GBA_BASE_VRAM
    | GBA_BASE_OAM
    | GBA_BASE_ROM1
    | GBA_BASE_ROM2
    | GBA_BASE_SRAM;
