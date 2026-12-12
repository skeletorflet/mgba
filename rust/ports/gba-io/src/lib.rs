#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA I/O register block, from `src/gba/io.c`.
//!
//! [`Io`] implements the four entry points the rest of the machine uses: [`Io::write`],
//! [`Io::write8`], [`Io::write32`] and [`Io::read`], plus [`Io::init`] and
//! [`Io::is_read_constant`]. Every mask, read-only register and cross-register fall-through is
//! reproduced exactly, including:
//!
//! - The video fast path that sends every register below `SOUND1CNT_LO` except `DISPSTAT` and
//!   `VCOUNT` to the renderer and stores its returned value.
//! - The audio block that ignores writes below `SOUNDCNT_HI` while the audio hardware is off.
//! - The halfword-to-word promotion used by `WAVE_RAMn_LO`/`_HI`, `FIFO_A/B_*` and `DMAxSAD/DAD`.
//! - The byte lanes of `SOUND1CNT`-`SOUND4CNT`, whose PSG registers are written directly.
//! - `KEYINPUT`/`KEYCNT`, the keypad IRQ edge logic, `WAITCNT`, `EXWAITCNT_HI`, `IE`/`IF`/`IME`.
//! - `POSTFLG`/`HALTCNT` (HALT/STOP only from BIOS, bit 15 always stripped), `DEBUG_ENABLE`,
//!   `DEBUG_FLAGS` and the debug-string windows.
//!
//! The `struct GBA*` parameter is replaced by [`IoHost`]. Its unit hooks match the C entry
//! points called by `io.c`, so a host can forward them to the existing `gba-video`, `gba-audio`,
//! `gba-dma`, `gba-timer` and `gba-sio` ports. Unit dispatch that `io.c` leaves to `memory.c`
//! or `gba.c` (waitstates, IRQ scheduling, HALT/STOP, open bus) is hooked as well;
//! [`RegisterHost`] is a plain register fallback for those out-of-scope units.
//!
//! `io.c` has no savedata register: DMA's ROM2-exclusive EEPROM transfer is the only
//! savedata-adjacent path, and it is reached through [`IoHost::dma_write_sad`] and friends once
//! a transfer runs. The `gba-savedata` port owns that unit.
//!
//! Not ported, because they are not register semantics: the `mLOG` diagnostics (logging is
//! excluded from the port pattern), and `GBAIOSerialize`/`GBAIODeserialize`, which snapshot the
//! whole machine (`GBASerializedState`, DMA/timer/hardware state) rather than the I/O block.

mod host;
mod registers;

pub use host::{IoHost, RegisterHost};
pub use registers::*;

use registers::{index as word_index, is_read_constant as register_is_read_constant};

/// The GBA I/O register block.
///
/// The type is stateless; all storage lives in the [`IoHost`] (`memory.io` and machine state).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Io;

impl Io {
    /// `GBAIOInit`.
    pub fn init(host: &mut impl IoHost) {
        host.write_io(word_index(DISPCNT), 0x0080);
        host.write_io(word_index(RCNT), RCNT_INITIAL);
        host.write_io(word_index(KEYINPUT), 0x3FF);
        host.write_io(word_index(SOUNDBIAS), 0x200);
        host.write_io(word_index(BG2PA), 0x100);
        host.write_io(word_index(BG2PD), 0x100);
        host.write_io(word_index(BG3PA), 0x100);
        host.write_io(word_index(BG3PD), 0x100);
        host.write_io(word_index(INTERNAL_EXWAITCNT_LO), 0x20);
        host.write_io(word_index(INTERNAL_EXWAITCNT_HI), 0xD00);

        if !host.has_bios_file() {
            host.write_io(word_index(VCOUNT), 0x7E);
            host.write_io(word_index(POSTFLG), 1);
        }
    }

    /// `GBAIOIsReadConstant`.
    #[must_use]
    pub fn is_read_constant(address: u32) -> bool {
        register_is_read_constant(address)
    }

    /// `GBAIOWrite`.
    pub fn write(host: &mut impl IoHost, address: u32, value: u16) {
        if address < SOUND1CNT_LO && !(DISPSTAT..=VCOUNT).contains(&address) {
            let stored = host.video_write_register(address as u16, value);
            host.write_io(word_index(address), stored);
            return;
        }

        if (SOUND1CNT_LO..=SOUNDCNT_LO).contains(&address) && !host.audio_enabled() {
            // Ignore writes to most audio registers if the hardware is off.
            return;
        }

        let mut value = value;
        let mut address = address;
        match address {
            // Video
            DISPSTAT => value = host.write_dispstat(value),
            VCOUNT => return,

            // Audio
            SOUND1CNT_LO => {
                host.audio_write_sound1cnt_lo(value);
                value &= 0x007F;
            }
            SOUND1CNT_HI => {
                host.audio_write_sound1cnt_hi(value);
                value &= 0xFFC0;
            }
            SOUND1CNT_X => {
                host.audio_write_sound1cnt_x(value);
                value &= 0x4000;
            }
            SOUND2CNT_LO => {
                host.audio_write_sound2cnt_lo(value);
                value &= 0xFFC0;
            }
            SOUND2CNT_HI => {
                host.audio_write_sound2cnt_hi(value);
                value &= 0x4000;
            }
            SOUND3CNT_LO => {
                host.audio_write_sound3cnt_lo(value);
                value &= 0x00E0;
            }
            SOUND3CNT_HI => {
                host.audio_write_sound3cnt_hi(value);
                value &= 0xE000;
            }
            SOUND3CNT_X => {
                host.audio_write_sound3cnt_x(value);
                value &= 0x4000;
            }
            SOUND4CNT_LO => {
                host.audio_write_sound4cnt_lo(value);
                value &= 0xFF00;
            }
            SOUND4CNT_HI => {
                host.audio_write_sound4cnt_hi(value);
                value &= 0x40FF;
            }
            SOUNDCNT_LO => {
                host.audio_write_soundcnt_lo(value);
                value &= 0xFF77;
            }
            SOUNDCNT_HI => {
                host.audio_write_soundcnt_hi(value);
                value &= 0x770F;
            }
            SOUNDCNT_X => {
                host.audio_write_soundcnt_x(value);
                value &= 0x0080;
                value |= host.read_io(word_index(SOUNDCNT_X)) & 0xF;
            }
            SOUNDBIAS => {
                value &= 0xC3FE;
                host.audio_write_soundbias(value);
            }

            WAVE_RAM0_LO => {
                Self::write32(
                    host,
                    address,
                    (u32::from(host.read_io(word_index(address) + 1)) << 16) | u32::from(value),
                );
            }
            WAVE_RAM1_LO => {
                Self::write32(
                    host,
                    address,
                    (u32::from(host.read_io(word_index(address) + 1)) << 16) | u32::from(value),
                );
            }
            WAVE_RAM2_LO => {
                Self::write32(
                    host,
                    address,
                    (u32::from(host.read_io(word_index(address) + 1)) << 16) | u32::from(value),
                );
            }
            WAVE_RAM3_LO => {
                Self::write32(
                    host,
                    address,
                    (u32::from(host.read_io(word_index(address) + 1)) << 16) | u32::from(value),
                );
            }
            WAVE_RAM0_HI | WAVE_RAM1_HI | WAVE_RAM2_HI | WAVE_RAM3_HI => {
                Self::write32(
                    host,
                    address - 2,
                    u32::from(host.read_io(word_index(address) - 1)) | (u32::from(value) << 16),
                );
            }

            FIFO_A_LO | FIFO_B_LO => {
                Self::write32(
                    host,
                    address,
                    (u32::from(host.read_io(word_index(address) + 1)) << 16) | u32::from(value),
                );
                return;
            }
            FIFO_A_HI | FIFO_B_HI => {
                Self::write32(
                    host,
                    address - 2,
                    u32::from(host.read_io(word_index(address) - 1)) | (u32::from(value) << 16),
                );
                return;
            }

            // DMA
            DMA0SAD_LO | DMA0DAD_LO | DMA1SAD_LO | DMA1DAD_LO | DMA2SAD_LO | DMA2DAD_LO
            | DMA3SAD_LO | DMA3DAD_LO => {
                Self::write32(
                    host,
                    address,
                    (u32::from(host.read_io(word_index(address) + 1)) << 16) | u32::from(value),
                );
            }
            DMA0SAD_HI | DMA0DAD_HI | DMA1SAD_HI | DMA1DAD_HI | DMA2SAD_HI | DMA2DAD_HI
            | DMA3SAD_HI | DMA3DAD_HI => {
                Self::write32(
                    host,
                    address - 2,
                    u32::from(host.read_io(word_index(address) - 1)) | (u32::from(value) << 16),
                );
            }
            DMA0CNT_LO | DMA1CNT_LO | DMA2CNT_LO | DMA3CNT_LO => {
                // Handled inside of DMA routines
            }
            DMA0CNT_HI => value = host.dma_write_cnt_hi(0, value),
            DMA1CNT_HI => value = host.dma_write_cnt_hi(1, value),
            DMA2CNT_HI => value = host.dma_write_cnt_hi(2, value),
            DMA3CNT_HI => value = host.dma_write_cnt_hi(3, value),

            // Timers
            TM0CNT_LO => {
                host.timer_write_tmcnt_lo(0, value);
                return;
            }
            TM1CNT_LO => {
                host.timer_write_tmcnt_lo(1, value);
                return;
            }
            TM2CNT_LO => {
                host.timer_write_tmcnt_lo(2, value);
                return;
            }
            TM3CNT_LO => {
                host.timer_write_tmcnt_lo(3, value);
                return;
            }
            TM0CNT_HI => {
                value &= 0x00C7;
                host.timer_write_tmcnt_hi(0, value);
            }
            TM1CNT_HI => {
                value &= 0x00C7;
                host.timer_write_tmcnt_hi(1, value);
            }
            TM2CNT_HI => {
                value &= 0x00C7;
                host.timer_write_tmcnt_hi(2, value);
            }
            TM3CNT_HI => {
                value &= 0x00C7;
                host.timer_write_tmcnt_hi(3, value);
            }

            // SIO
            SIOCNT => {
                value &= 0x7FFF;
                host.sio_write_siocnt(value);
            }
            RCNT => {
                value &= 0xC1FF;
                host.sio_write_rcnt(value);
            }
            JOY_TRANS_LO | JOY_TRANS_HI => {
                let joystat = host.read_io(word_index(JOYSTAT)) | JOYSTAT_TRANS;
                host.write_io(word_index(JOYSTAT), joystat);
                value = host.sio_write_register(address as u16, value);
            }
            SIODATA32_LO | SIODATA32_HI | SIOMLT_SEND | JOYCNT | JOYSTAT | JOY_RECV_LO
            | JOY_RECV_HI => {
                value = host.sio_write_register(address as u16, value);
            }

            // Interrupts and misc
            KEYCNT => {
                value &= 0xC3FF;
                if host.keys_last() < 0x400 {
                    let merged = host.read_io(word_index(address)) | !value;
                    let keys_last = host.keys_last();
                    host.set_keys_last(keys_last & merged);
                }
                host.write_io(word_index(address), value);
                Self::test_keypad_irq(host);
                return;
            }
            WAITCNT => {
                value &= 0x5FFF;
                host.adjust_waitstates(value);
            }
            IE => {
                host.write_io(word_index(IE), value);
                host.test_irq(1);
                return;
            }
            IF => {
                value = host.read_io(word_index(IF)) & !value;
                host.write_io(word_index(IF), value);
                host.test_irq(1);
                return;
            }
            IME => {
                host.write_io(word_index(IME), value & 1);
                host.test_irq(1);
                return;
            }
            REG_MAX => {
                // Some bad interrupt libraries will write to this
            }
            POSTFLG => {
                if host.in_bios() {
                    if host.read_io(word_index(POSTFLG)) != 0 {
                        if value & 0x8000 != 0 {
                            host.stop();
                        } else {
                            host.halt();
                        }
                    }
                    value &= !0x8000;
                } else {
                    return;
                }
            }
            EXWAITCNT_HI => {
                // This register sits outside of the normal I/O block, so we need to stash it
                // somewhere unused.
                address = INTERNAL_EXWAITCNT_HI;
                value &= 0xFF00;
                host.adjust_ewram_waitstates(value);
            }
            DEBUG_ENABLE => {
                host.set_debug_enabled(value == 0xC0DE);
                return;
            }
            DEBUG_FLAGS if host.debug_enabled() => {
                host.debug(value);
                return;
            }
            _ => {
                if address >= DEBUG_STRING && address - DEBUG_STRING < 0x100 {
                    host.write_debug_string16((address - DEBUG_STRING) as usize, value);
                    return;
                }
                if address >= REG_MAX {
                    return;
                }
            }
        }
        host.write_io(word_index(address), value);
    }

    /// `GBAIOWrite8`.
    pub fn write8(host: &mut impl IoHost, address: u32, value: u8) {
        if address >= DEBUG_STRING && address - DEBUG_STRING < 0x100 {
            host.write_debug_string8((address - DEBUG_STRING) as usize, value);
            return;
        }
        if address > IO_SIZE {
            return;
        }

        match address {
            SOUND1CNT_HI => {
                host.audio_sample();
                host.audio_write_nr11(value);
                let stored =
                    (host.read_io(word_index(SOUND1CNT_HI)) & 0xFF00) | (u16::from(value) & 0xC0);
                host.write_io(word_index(SOUND1CNT_HI), stored);
            }
            SOUND1CNT_HI_1 => {
                host.audio_sample();
                host.audio_write_nr12(value);
                let stored =
                    (host.read_io(word_index(SOUND1CNT_HI)) & 0x00C0) | (u16::from(value) << 8);
                host.write_io(word_index(SOUND1CNT_HI), stored);
            }
            SOUND1CNT_X => {
                host.audio_sample();
                host.audio_write_nr13(value);
            }
            SOUND1CNT_X_1 => {
                host.audio_sample();
                host.audio_write_nr14(value);
                host.write_io(word_index(SOUND1CNT_X), (u16::from(value) & 0x40) << 8);
            }
            SOUND2CNT_LO => {
                host.audio_sample();
                host.audio_write_nr21(value);
                let stored =
                    (host.read_io(word_index(SOUND2CNT_LO)) & 0xFF00) | (u16::from(value) & 0xC0);
                host.write_io(word_index(SOUND2CNT_LO), stored);
            }
            SOUND2CNT_LO_1 => {
                host.audio_sample();
                host.audio_write_nr22(value);
                let stored =
                    (host.read_io(word_index(SOUND2CNT_LO)) & 0x00C0) | (u16::from(value) << 8);
                host.write_io(word_index(SOUND2CNT_LO), stored);
            }
            SOUND2CNT_HI => {
                host.audio_sample();
                host.audio_write_nr23(value);
            }
            SOUND2CNT_HI_1 => {
                host.audio_sample();
                host.audio_write_nr24(value);
                host.write_io(word_index(SOUND2CNT_HI), (u16::from(value) & 0x40) << 8);
            }
            SOUND3CNT_HI => {
                host.audio_sample();
                host.audio_write_nr31(value);
            }
            SOUND3CNT_HI_1 => {
                host.audio_sample();
                host.audio_set_ch3_volume(value);
                host.write_io(word_index(SOUND3CNT_HI), (u16::from(value) & 0xE0) << 8);
            }
            SOUND3CNT_X => {
                host.audio_sample();
                host.audio_write_nr33(value);
            }
            SOUND3CNT_X_1 => {
                host.audio_sample();
                host.audio_write_nr34(value);
                host.write_io(word_index(SOUND3CNT_X), (u16::from(value) & 0x40) << 8);
            }
            SOUND4CNT_LO => {
                host.audio_sample();
                host.audio_write_nr41(value);
            }
            SOUND4CNT_LO_1 => {
                host.audio_sample();
                host.audio_write_nr42(value);
                host.write_io(word_index(SOUND4CNT_LO), u16::from(value) << 8);
            }
            SOUND4CNT_HI => {
                host.audio_sample();
                host.audio_write_nr43(value);
                let stored = (host.read_io(word_index(SOUND4CNT_HI)) & 0x4000) | u16::from(value);
                host.write_io(word_index(SOUND4CNT_HI), stored);
            }
            SOUND4CNT_HI_1 => {
                host.audio_sample();
                host.audio_write_nr44(value);
                let stored = (host.read_io(word_index(SOUND4CNT_HI)) & 0x00FF)
                    | ((u16::from(value) & 0x40) << 8);
                host.write_io(word_index(SOUND4CNT_HI), stored);
            }
            _ => {
                let shift = 8 * (address & 1);
                let mut value16 = u16::from(value) << shift;
                value16 |=
                    host.read_io(((address & (IO_SIZE - 1)) >> 1) as usize) & !(0xFFu16 << shift);
                Self::write(host, address & 0xFFFF_FFFE, value16);
            }
        }
    }

    /// `GBAIOWrite32`.
    pub fn write32(host: &mut impl IoHost, address: u32, value: u32) {
        let mut value = value;
        match address {
            // Wave RAM can be written and read even if the audio hardware is disabled.
            WAVE_RAM0_LO => host.audio_write_wave_ram(0, value),
            WAVE_RAM1_LO => host.audio_write_wave_ram(1, value),
            WAVE_RAM2_LO => host.audio_write_wave_ram(2, value),
            WAVE_RAM3_LO => host.audio_write_wave_ram(3, value),
            FIFO_A_LO | FIFO_B_LO => value = host.audio_write_fifo(address, value),
            DMA0SAD_LO => value = host.dma_write_sad(0, value),
            DMA0DAD_LO => value = host.dma_write_dad(0, value),
            DMA1SAD_LO => value = host.dma_write_sad(1, value),
            DMA1DAD_LO => value = host.dma_write_dad(1, value),
            DMA2SAD_LO => value = host.dma_write_sad(2, value),
            DMA2DAD_LO => value = host.dma_write_dad(2, value),
            DMA3SAD_LO => value = host.dma_write_sad(3, value),
            DMA3DAD_LO => value = host.dma_write_dad(3, value),
            _ => {
                if address >= DEBUG_STRING && address - DEBUG_STRING < 0x100 {
                    host.write_debug_string32((address - DEBUG_STRING) as usize, value);
                    return;
                }
                Self::write(host, address, value as u16);
                Self::write(host, address | 2, (value >> 16) as u16);
                return;
            }
        }
        host.write_io(word_index(address), value as u16);
        host.write_io(word_index(address) + 1, (value >> 16) as u16);
    }

    /// `GBAIORead`.
    pub fn read(host: &mut impl IoHost, address: u32) -> u16 {
        let mut address = address;
        if !register_is_read_constant(address) {
            // Most IO reads need to disable idle removal.
            host.clear_halt_pending();
        }

        match address {
            // Reading this takes two cycles (1N+1I), so let's remove them preemptively.
            TM0CNT_LO => host.timer_update_register(0, 2),
            TM1CNT_LO => host.timer_update_register(1, 2),
            TM2CNT_LO => host.timer_update_register(2, 2),
            TM3CNT_LO => host.timer_update_register(3, 2),

            KEYINPUT => {
                host.read_keys();
                let allow_opposing = host.allow_opposing_directions();
                let mut input = host.keys_active();
                if !allow_opposing {
                    let rl = input & 0x030;
                    let ud = input & 0x0C0;
                    input &= 0x30F;
                    if rl != 0x030 {
                        input |= rl;
                    }
                    if ud != 0x0C0 {
                        input |= ud;
                    }
                }
                host.write_io(word_index(address), 0x3FF ^ input);
            }
            SIOCNT => return host.sio_read_siocnt(),
            RCNT => return host.sio_read_rcnt(),

            BG0HOFS | BG0VOFS | BG1HOFS | BG1VOFS | BG2HOFS | BG2VOFS | BG3HOFS | BG3VOFS
            | BG2PA | BG2PB | BG2PC | BG2PD | BG2X_LO | BG2X_HI | BG2Y_LO | BG2Y_HI | BG3PA
            | BG3PB | BG3PC | BG3PD | BG3X_LO | BG3X_HI | BG3Y_LO | BG3Y_HI | WIN0H | WIN1H
            | WIN0V | WIN1V | MOSAIC | BLDY | FIFO_A_LO | FIFO_A_HI | FIFO_B_LO | FIFO_B_HI
            | DMA0SAD_LO | DMA0SAD_HI | DMA0DAD_LO | DMA0DAD_HI | DMA1SAD_LO | DMA1SAD_HI
            | DMA1DAD_LO | DMA1DAD_HI | DMA2SAD_LO | DMA2SAD_HI | DMA2DAD_LO | DMA2DAD_HI
            | DMA3SAD_LO | DMA3SAD_HI | DMA3DAD_LO | DMA3DAD_HI => {
                // Write-only register
                return host.load_bad();
            }

            DMA0CNT_LO | DMA1CNT_LO | DMA2CNT_LO | DMA3CNT_LO | REG_MAX => {
                // Many, many things read from the DMA register; some bad interrupt libraries
                // read from MAX.
                return 0;
            }

            JOY_RECV_LO | JOY_RECV_HI => {
                let joystat = host.read_io(word_index(JOYSTAT)) & !JOYSTAT_RECV;
                host.write_io(word_index(JOYSTAT), joystat);
            }

            WAVE_RAM0_LO => return host.audio_read_wave_ram(0) as u16,
            WAVE_RAM0_HI => return (host.audio_read_wave_ram(0) >> 16) as u16,
            WAVE_RAM1_LO => return host.audio_read_wave_ram(1) as u16,
            WAVE_RAM1_HI => return (host.audio_read_wave_ram(1) >> 16) as u16,
            WAVE_RAM2_LO => return host.audio_read_wave_ram(2) as u16,
            WAVE_RAM2_HI => return (host.audio_read_wave_ram(2) >> 16) as u16,
            WAVE_RAM3_LO => return host.audio_read_wave_ram(3) as u16,
            WAVE_RAM3_HI => return (host.audio_read_wave_ram(3) >> 16) as u16,

            SOUND1CNT_LO | SOUND1CNT_HI | SOUND1CNT_X | SOUND2CNT_LO | SOUND2CNT_HI
            | SOUND3CNT_LO | SOUND3CNT_HI | SOUND3CNT_X | SOUND4CNT_LO | SOUND4CNT_HI
            | SOUNDCNT_LO => {
                if host.read_io(word_index(SOUNDCNT_X)) & 0x80 == 0 {
                    return 0;
                }
            }
            DISPCNT | STEREOCNT | DISPSTAT | VCOUNT | BG0CNT | BG1CNT | BG2CNT | BG3CNT | WININ
            | WINOUT | BLDCNT | BLDALPHA | SOUNDCNT_HI | SOUNDCNT_X | SOUNDBIAS | DMA0CNT_HI
            | DMA1CNT_HI | DMA2CNT_HI | DMA3CNT_HI | TM0CNT_HI | TM1CNT_HI | TM2CNT_HI
            | TM3CNT_HI | KEYCNT | SIOMULTI0 | SIOMULTI1 | SIOMULTI2 | SIOMULTI3 | SIOMLT_SEND
            | JOYCNT | JOY_TRANS_LO | JOY_TRANS_HI | JOYSTAT | IE | IF | WAITCNT | IME
            | POSTFLG => {
                // Handled transparently by registers
            }
            0x066 | 0x06A | 0x06E | 0x076 | 0x07A | 0x07E | 0x086 | 0x08A | 0x136 | 0x142
            | 0x15A | 0x206 | 0x302 => return 0,
            EXWAITCNT_LO | EXWAITCNT_HI => {
                address = address
                    .wrapping_add((INTERNAL_EXWAITCNT_LO as i32 - EXWAITCNT_LO as i32) as u32);
            }
            DEBUG_ENABLE if host.debug_enabled() => return 0x1DEA,
            _ => return host.load_bad(),
        }
        host.read_io(word_index(address))
    }
}

impl Io {
    /// `GBATestKeypadIRQ` from `gba.c`, called by the `KEYCNT` write and by
    /// `_GBACoreSetKeys`/`_GBACoreAddKeys`/`_GBACoreClearKeys`.
    pub fn test_keypad_irq(host: &mut impl IoHost) {
        let keys_last = host.keys_last();
        let keys_active = host.keys_active();
        let keycnt = host.read_io(word_index(KEYCNT));
        if keycnt & 0x4000 == 0 {
            return;
        }
        host.set_keys_last(keys_active);
        let is_and = keycnt & 0x8000 != 0;
        let keycnt = keycnt & 0x3FF;
        if is_and && keycnt == (keys_active & keycnt) {
            if keys_last == keys_active {
                return;
            }
            host.raise_irq(GBA_IRQ_KEYPAD, 0);
        } else if !is_and && (keys_active & keycnt) != 0 {
            host.raise_irq(GBA_IRQ_KEYPAD, 0);
        } else {
            host.set_keys_last(0x400);
        }
    }
}
