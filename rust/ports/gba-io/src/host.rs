//! The machine seam used by [`Io`](crate::Io).
//!
//! `io.c` reaches into `struct GBA` for two kinds of state: the `memory.io` register block,
//! which [`IoHost::read_io`]/[`IoHost::write_io`] expose at halfword indices, and the side
//! effects of the units the register arms call. Each unit call site has its own hook here with a
//! signature matching the C entry point, so a host can forward it to the ported unit crate:
//!
//! | Hook | C entry point | Ported unit |
//! | --- | --- | --- |
//! | [`IoHost::video_write_register`] | `renderer->writeVideoRegister` | `gba-video` |
//! | [`IoHost::write_dispstat`] | `GBAVideoWriteDISPSTAT` | `gba-video` |
//! | `audio_*` | `GBAAudioWrite*`, `GBAudioWriteNR*` | `gba-audio` |
//! | `dma_*` | `GBADMAWriteSAD`/`DAD`/`CNT_HI` | `gba-dma` |
//! | `timer_*` | `GBATimerWriteTMCNT_*`, `GBATimerUpdateRegister` | `gba-timer` |
//! | `sio_*` | `GBASIOWrite*` | `gba-sio` |
//!
//! The memory waitstate tables and the GBA core services (`GBATestIRQ`, `GBAHalt`,
//! `GBAStop`, `GBADebug`, `GBALoadBad`) belong to `memory.c`/`gba.c` rather than to the I/O
//! block, so they are hooks too. [`RegisterHost`] is a plain register-storage fallback for those
//! out-of-scope units: it keeps the I/O words, key state, waitstate writes and debug string, and
//! stubs the unit dispatch.
//!
//! `savedata` has no register of its own in `io.c`; the only savedata-adjacent path is DMA's
//! ROM2-exclusive EEPROM transfer, which belongs to `dma.c`/`savedata.c` and is reached through
//! the DMA hook. The `gba-savedata` port covers that unit separately.
//!
//! `GBAIOSerialize`/`GBAIODeserialize` are not part of this port: they copy the whole
//! `struct GBASerializedState` (video, audio, DMA, timers, hardware) and are savestate
//! orchestration rather than I/O register semantics.

use crate::registers;

/// The machine behind the I/O block.
///
/// Every method with a default implementation is a unit hook that the plain fallback host does
/// not implement. A host using the ported unit crates overrides them.
pub trait IoHost {
    /// Reads `memory.io[index]`.
    fn read_io(&self, index: usize) -> u16;
    /// Writes `memory.io[index]`.
    fn write_io(&mut self, index: usize, value: u16);

    /// `renderer->writeVideoRegister(renderer, address, value)`; returns the stored value.
    fn video_write_register(&mut self, _address: u16, value: u16) -> u16 {
        value
    }
    /// `GBAVideoWriteDISPSTAT`.
    fn write_dispstat(&mut self, value: u16) -> u16 {
        value
    }

    /// `gba->audio.enable`.
    fn audio_enabled(&self) -> bool;
    /// `GBAAudioSample(audio, mTimingCurrentTime())`.
    fn audio_sample(&mut self) {}

    fn audio_write_sound1cnt_lo(&mut self, _value: u16) {}
    fn audio_write_sound1cnt_hi(&mut self, _value: u16) {}
    fn audio_write_sound1cnt_x(&mut self, _value: u16) {}
    fn audio_write_sound2cnt_lo(&mut self, _value: u16) {}
    fn audio_write_sound2cnt_hi(&mut self, _value: u16) {}
    fn audio_write_sound3cnt_lo(&mut self, _value: u16) {}
    fn audio_write_sound3cnt_hi(&mut self, _value: u16) {}
    fn audio_write_sound3cnt_x(&mut self, _value: u16) {}
    fn audio_write_sound4cnt_lo(&mut self, _value: u16) {}
    fn audio_write_sound4cnt_hi(&mut self, _value: u16) {}
    fn audio_write_soundcnt_lo(&mut self, _value: u16) {}
    fn audio_write_soundcnt_hi(&mut self, _value: u16) {}
    fn audio_write_soundcnt_x(&mut self, _value: u16) {}
    fn audio_write_soundbias(&mut self, _value: u16) {}
    /// `GBAAudioWriteWaveRAM`; `bank` is 0-3 (the `WAVE_RAMn_LO` index).
    fn audio_write_wave_ram(&mut self, _bank: usize, _value: u32) {}
    /// `GBAAudioReadWaveRAM`.
    fn audio_read_wave_ram(&mut self, _bank: usize) -> u32 {
        0
    }
    /// `GBAAudioWriteFIFO`; returns the value stored in both I/O words.
    fn audio_write_fifo(&mut self, _address: u32, value: u32) -> u32 {
        value
    }

    /// The direct `GBAudioWriteNR*` calls from [`Io::write8`](crate::Io::write8).
    fn audio_write_nr11(&mut self, _value: u8) {}
    fn audio_write_nr12(&mut self, _value: u8) {}
    fn audio_write_nr13(&mut self, _value: u8) {}
    fn audio_write_nr14(&mut self, _value: u8) {}
    fn audio_write_nr21(&mut self, _value: u8) {}
    fn audio_write_nr22(&mut self, _value: u8) {}
    fn audio_write_nr23(&mut self, _value: u8) {}
    fn audio_write_nr24(&mut self, _value: u8) {}
    fn audio_write_nr31(&mut self, _value: u8) {}
    fn audio_write_nr33(&mut self, _value: u8) {}
    fn audio_write_nr34(&mut self, _value: u8) {}
    fn audio_write_nr41(&mut self, _value: u8) {}
    fn audio_write_nr42(&mut self, _value: u8) {}
    fn audio_write_nr43(&mut self, _value: u8) {}
    fn audio_write_nr44(&mut self, _value: u8) {}
    /// `psg.ch3.volume = GBAudioRegisterBankVolumeGetVolumeGBA(value)`.
    fn audio_set_ch3_volume(&mut self, _value: u8) {}

    /// `GBADMAWriteSAD`.
    fn dma_write_sad(&mut self, _dma: usize, value: u32) -> u32 {
        value
    }
    /// `GBADMAWriteDAD`.
    fn dma_write_dad(&mut self, _dma: usize, value: u32) -> u32 {
        value
    }
    /// `GBADMAWriteCNT_HI`.
    fn dma_write_cnt_hi(&mut self, _dma: usize, value: u16) -> u16 {
        value
    }

    /// `GBATimerWriteTMCNT_LO`.
    fn timer_write_tmcnt_lo(&mut self, _timer: usize, _value: u16) {}
    /// `GBATimerWriteTMCNT_HI`.
    fn timer_write_tmcnt_hi(&mut self, _timer: usize, _value: u16) {}
    /// `GBATimerUpdateRegister(gba, timer, cycles)`, used by `TMnCNT_L` reads with 2 cycles.
    fn timer_update_register(&mut self, _timer: usize, _cycles: i32) {}

    /// `GBASIOWriteSIOCNT`.
    fn sio_write_siocnt(&mut self, _value: u16) {}
    /// `GBASIOWriteRCNT`.
    fn sio_write_rcnt(&mut self, _value: u16) {}
    /// `GBASIOWriteRegister`; returns the value the I/O block stores.
    fn sio_write_register(&mut self, _address: u16, value: u16) -> u16 {
        value
    }
    /// `gba->sio.siocnt`.
    fn sio_read_siocnt(&self) -> u16 {
        self.read_io(registers::index(registers::SIOCNT))
    }
    /// `gba->sio.rcnt`.
    fn sio_read_rcnt(&self) -> u16 {
        self.read_io(registers::index(registers::RCNT))
    }

    /// Runs the `keysRead` core callbacks and the key callback, updating
    /// [`keys_active`](Self::keys_active) like the `KEYINPUT` arm.
    fn read_keys(&mut self) {}
    /// `gba->keysActive`.
    fn keys_active(&self) -> u16;
    /// `gba->allowOpposingDirections`, already combined with the callback's requirement.
    fn allow_opposing_directions(&self) -> bool;
    /// `gba->keysLast`.
    fn keys_last(&self) -> u16;
    /// Updates `gba->keysLast`.
    fn set_keys_last(&mut self, value: u16);

    /// `GBARaiseIRQ`; used by the keypad IRQ helper.
    fn raise_irq(&mut self, _irq: u8, _cycles_late: u32) {}
    /// `GBATestIRQ`.
    fn test_irq(&mut self, _cycles_late: u32) {}

    /// `gba->memory.activeRegion == GBA_REGION_BIOS`.
    fn in_bios(&self) -> bool;
    /// `gba->haltPending = false` on non-constant reads.
    fn clear_halt_pending(&mut self) {}
    /// `GBAHalt`.
    fn halt(&mut self) {}
    /// `GBAStop`.
    fn stop(&mut self) {}

    /// `GBAAdjustWaitstates`.
    fn adjust_waitstates(&mut self, _value: u16) {}
    /// `GBAAdjustEWRAMWaitstates`.
    fn adjust_ewram_waitstates(&mut self, _value: u16) {}

    /// `GBADebug`.
    fn debug(&mut self, _value: u16) {}
    /// `gba->debug`.
    fn debug_enabled(&self) -> bool;
    /// Updates `gba->debug`.
    fn set_debug_enabled(&mut self, _enabled: bool) {}

    /// `STORE_16LE` into `gba->debugString`.
    fn write_debug_string16(&mut self, _offset: usize, _value: u16) {}
    /// `STORE_32LE` into `gba->debugString`.
    fn write_debug_string32(&mut self, _offset: usize, _value: u32) {}
    /// Byte store into `gba->debugString`.
    fn write_debug_string8(&mut self, _offset: usize, _value: u8) {}

    /// `GBALoadBad`, truncated to the 16-bit read result.
    fn load_bad(&mut self) -> u16;

    /// Whether `gba->biosVf` is loaded; `GBAIOInit` applies BIOS defaults when it is not.
    fn has_bios_file(&self) -> bool;
}

/// A plain register-storage host.
///
/// This is the fallback for machines that have not wired the ported unit crates: the I/O block,
/// keypad state, waitstate writes, HALTCNT and debug string are real, while the unit hooks keep
/// their default no-ops. It is not a substitute for the differential tests, which drive the
/// ported units through the real hooks.
#[derive(Clone, Debug)]
pub struct RegisterHost {
    io: [u16; registers::IO_WORDS],
    vcount: u16,
    keys_active: u16,
    keys_last: u16,
    allow_opposing: bool,
    open_bus: u16,
    in_bios: bool,
    has_bios: bool,
    halt_pending: bool,
    halted: bool,
    stopped: bool,
    debug: bool,
    debug_string: [u8; 0x100],
    debug_flags: u16,
    waitstates: u16,
    ewram_waitstates: u16,
    last_irq: Option<(u8, u32)>,
    last_irq_test: u32,
}

impl Default for RegisterHost {
    fn default() -> Self {
        Self::new()
    }
}

impl RegisterHost {
    /// A zeroed host with `keysLast = 0x400`, like `GBAReset`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            io: [0; registers::IO_WORDS],
            vcount: 0,
            keys_active: 0,
            keys_last: 0x400,
            allow_opposing: false,
            open_bus: 0,
            in_bios: false,
            has_bios: false,
            halt_pending: false,
            halted: false,
            stopped: false,
            debug: false,
            debug_string: [0; 0x100],
            debug_flags: 0,
            waitstates: 0,
            ewram_waitstates: 0,
            last_irq: None,
            last_irq_test: 0,
        }
    }

    /// The I/O block.
    #[must_use]
    pub fn io(&self) -> &[u16; registers::IO_WORDS] {
        &self.io
    }
    /// The I/O block, mutably.
    pub fn io_mut(&mut self) -> &mut [u16; registers::IO_WORDS] {
        &mut self.io
    }
    /// The scanline used by [`write_dispstat`](Self::write_dispstat).
    pub fn set_vcount(&mut self, vcount: u16) {
        self.vcount = vcount;
    }
    /// Sets `gba->keysActive`.
    pub fn set_keys_active(&mut self, keys: u16) {
        self.keys_active = keys;
    }
    /// Sets `gba->allowOpposingDirections`.
    pub fn set_allow_opposing_directions(&mut self, allow: bool) {
        self.allow_opposing = allow;
    }
    /// Sets the open-bus value returned by [`IoHost::load_bad`].
    pub fn set_open_bus(&mut self, value: u16) {
        self.open_bus = value;
    }
    /// Sets `gba->memory.activeRegion == GBA_REGION_BIOS`.
    pub fn set_in_bios(&mut self, in_bios: bool) {
        self.in_bios = in_bios;
    }
    /// Sets whether a BIOS file is loaded.
    pub fn set_has_bios_file(&mut self, has_bios: bool) {
        self.has_bios = has_bios;
    }
    /// Whether HALTCNT halted the machine.
    #[must_use]
    pub fn halted(&self) -> bool {
        self.halted
    }
    /// Whether HALTCNT stopped the machine.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.stopped
    }
    /// The last value written to `DEBUG_FLAGS`.
    #[must_use]
    pub fn debug_flags(&self) -> u16 {
        self.debug_flags
    }
    /// The `debugString` buffer.
    #[must_use]
    pub fn debug_string(&self) -> &[u8; 0x100] {
        &self.debug_string
    }
    /// The last `WAITCNT` write.
    #[must_use]
    pub fn waitstates(&self) -> u16 {
        self.waitstates
    }
    /// The last `EXWAITCNT_HI` write.
    #[must_use]
    pub fn ewram_waitstates(&self) -> u16 {
        self.ewram_waitstates
    }
    /// The last IRQ raised through [`IoHost::raise_irq`].
    #[must_use]
    pub fn last_irq(&self) -> Option<(u8, u32)> {
        self.last_irq
    }
    /// The `cyclesLate` of the last [`IoHost::test_irq`].
    #[must_use]
    pub fn last_irq_test(&self) -> u32 {
        self.last_irq_test
    }
    /// Whether [`IoHost::clear_halt_pending`] has run.
    #[must_use]
    pub fn halt_pending(&self) -> bool {
        self.halt_pending
    }

    fn store_le16(&mut self, offset: usize, value: u16) {
        let bytes = value.to_le_bytes();
        if offset + 1 < self.debug_string.len() {
            self.debug_string[offset] = bytes[0];
            self.debug_string[offset + 1] = bytes[1];
        }
    }
    fn store_le32(&mut self, offset: usize, value: u32) {
        let bytes = value.to_le_bytes();
        if offset + 3 < self.debug_string.len() {
            self.debug_string[offset..offset + 4].copy_from_slice(&bytes);
        }
    }
}

impl IoHost for RegisterHost {
    fn read_io(&self, index: usize) -> u16 {
        self.io[index]
    }

    fn write_io(&mut self, index: usize, value: u16) {
        self.io[index] = value;
    }

    fn write_dispstat(&mut self, value: u16) -> u16 {
        // GBAVideoWriteDISPSTAT.
        let mut dispstat =
            (self.io[registers::index(registers::DISPSTAT)] & 0x7) | (value & 0xFFF8);
        if self.vcount == (dispstat >> 8) & 0xFF {
            if dispstat & 0x20 != 0 && dispstat & 0x4 == 0 {
                self.raise_irq(registers::GBA_IRQ_VCOUNTER, 0);
            }
            dispstat |= 0x4;
        } else {
            dispstat &= !0x4;
        }
        dispstat
    }

    fn audio_enabled(&self) -> bool {
        self.io[registers::index(registers::SOUNDCNT_X)] & 0x80 != 0
    }

    fn keys_active(&self) -> u16 {
        self.keys_active
    }

    fn allow_opposing_directions(&self) -> bool {
        self.allow_opposing
    }

    fn keys_last(&self) -> u16 {
        self.keys_last
    }

    fn set_keys_last(&mut self, value: u16) {
        self.keys_last = value;
    }

    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        self.last_irq = Some((irq, cycles_late));
    }

    fn test_irq(&mut self, cycles_late: u32) {
        self.last_irq_test = cycles_late;
    }

    fn in_bios(&self) -> bool {
        self.in_bios
    }

    fn clear_halt_pending(&mut self) {
        self.halt_pending = false;
    }

    fn halt(&mut self) {
        self.halted = true;
    }

    fn stop(&mut self) {
        self.stopped = true;
    }

    fn adjust_waitstates(&mut self, value: u16) {
        self.waitstates = value;
    }

    fn adjust_ewram_waitstates(&mut self, value: u16) {
        self.ewram_waitstates = value;
    }

    fn debug(&mut self, value: u16) {
        self.debug_flags = value;
    }

    fn debug_enabled(&self) -> bool {
        self.debug
    }

    fn set_debug_enabled(&mut self, enabled: bool) {
        self.debug = enabled;
    }

    fn write_debug_string16(&mut self, offset: usize, value: u16) {
        self.store_le16(offset, value);
    }

    fn write_debug_string32(&mut self, offset: usize, value: u32) {
        self.store_le32(offset, value);
    }

    fn write_debug_string8(&mut self, offset: usize, value: u8) {
        if offset < self.debug_string.len() {
            self.debug_string[offset] = value;
        }
    }

    fn load_bad(&mut self) -> u16 {
        self.open_bus
    }

    fn has_bios_file(&self) -> bool {
        self.has_bios
    }
}
