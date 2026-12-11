#![forbid(unsafe_code)]
//! Rust port of mGBA's GB I/O register block, from `src/gb/io.c`.
//!
//! [`Io`] implements the four entry points the rest of the machine uses: [`Io::init`],
//! [`Io::reset`], [`Io::write`] and [`Io::read`], plus [`Io::test_keypad_irq`] and the
//! savestate copy in [`Io::serialize`]/[`Io::deserialize`]. Every mask, model gate, double-speed
//! adjustment and early return of the C original is reproduced, including:
//!
//! - The DMG/CGB `BANK` demotion, `KEY1` bit merge and `SVBK` masking.
//! - The audio-enable gate, with the DMG-only writes while the PSG is off and the `NR52`
//!   channel-status merge.
//! - Wave RAM's banked view while channel 3 plays, and the CGB-only PCM reads.
//! - The `TIMA`/`TMA` reload window keyed off the timer IRQ deadline and double speed.
//! - The joypad matrix, the opposing-direction filter, the keypad IRQ edge and the SGB packet
//!   bit assembler.
//! - The CGB palette index/increment registers and the `STAT` write-back.
//!
//! The `struct GB*` parameter is replaced by [`IoHost`]. Its unit hooks match the C entry points
//! called by `io.c`, so a host can forward them to the existing `gb-audio`, `gb-video`,
//! `gb-peripherals` and `gb-memory` ports; [`RegisterHost`] is a plain register fallback for
//! those units.
//!
//! Not ported: the `mLOG` diagnostics (logging is excluded from the port pattern). The savestate
//! entry points are included because they are driven entirely by the I/O page and the unit
//! restore hooks.

mod host;
mod registers;

pub use host::{IoHost, RegisterHost};
pub use registers::*;

/// The GB I/O register block.
///
/// The type is stateless; all storage lives in the [`IoHost`] (`memory.io`, `memory.ie` and the
/// machine state).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Io;

/// The I/O slice of `struct GBSerializedState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SerializedIo {
    /// `state->io`, the whole `GB_SIZE_IO` page.
    pub io: [u8; IO_SIZE],
    /// `state->ie`.
    pub ie: u8,
}

impl Default for SerializedIo {
    fn default() -> Self {
        Self {
            io: [0; IO_SIZE],
            ie: 0,
        }
    }
}

fn clear_io(host: &mut impl IoHost) {
    for register in 0..IO_SIZE as u8 {
        host.write_io(register, 0);
    }
}

impl Io {
    /// `GBIOInit`.
    pub fn init(host: &mut impl IoHost) {
        clear_io(host);
    }

    /// `GBIOReset`.
    pub fn reset(host: &mut impl IoHost) {
        clear_io(host);

        Self::write(host, GB_REG_TIMA, 0);
        Self::write(host, GB_REG_TMA, 0);
        Self::write(host, GB_REG_TAC, 0);
        Self::write(host, GB_REG_IF, 1);
        Self::write(host, GB_REG_LCDC, 0x00);
        Self::write(host, GB_REG_SCY, 0x00);
        Self::write(host, GB_REG_SCX, 0x00);
        Self::write(host, GB_REG_LYC, 0x00);
        host.write_io(GB_REG_DMA, 0xFF);
        Self::write(host, GB_REG_BGP, 0xFC);
        if host.model() < GB_MODEL_CGB {
            Self::write(host, GB_REG_OBP0, 0xFF);
            Self::write(host, GB_REG_OBP1, 0xFF);
        }
        Self::write(host, GB_REG_WY, 0x00);
        Self::write(host, GB_REG_WX, 0x00);
        host.write_io(GB_REG_BANK, 0xFF);
        if host.model() & GB_MODEL_CGB != 0 {
            Self::write(host, GB_REG_KEY0, 0);
            Self::write(host, GB_REG_JOYP, 0xFF);
            Self::write(host, GB_REG_VBK, 0);
            Self::write(host, GB_REG_BCPS, 0x80);
            Self::write(host, GB_REG_OCPS, 0);
            Self::write(host, GB_REG_SVBK, 1);
            Self::write(host, GB_REG_HDMA1, 0xFF);
            Self::write(host, GB_REG_HDMA2, 0xFF);
            Self::write(host, GB_REG_HDMA3, 0xFF);
            Self::write(host, GB_REG_HDMA4, 0xFF);
            host.write_io(GB_REG_HDMA5, 0xFF);
        } else {
            for register in GB_REG_KEY0..=GB_REG_PCM34 {
                host.write_io(register, 0xFF);
            }
        }

        if host.model() & GB_MODEL_SGB != 0 {
            Self::write(host, GB_REG_JOYP, 0xFF);
        }
        Self::write(host, GB_REG_IE, 0x00);
    }

    /// `GBIOWrite`.
    pub fn write(host: &mut impl IoHost, address: u8, value: u8) {
        let mut value = value;
        match address {
            GB_REG_SB => host.sio_write_sb(value),
            GB_REG_SC => host.sio_write_sc(value),
            GB_REG_DIV => {
                host.timer_div_reset();
                return;
            }
            GB_REG_NR10 => {
                if host.audio_enabled() {
                    host.audio_write_nr10(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR11 => {
                if host.audio_enabled() {
                    host.audio_write_nr11(value);
                } else {
                    if host.audio_style() == GB_AUDIO_DMG {
                        host.audio_write_nr11(value & register_mask(GB_REG_NR11));
                    }
                    value = 0;
                }
            }
            GB_REG_NR12 => {
                if host.audio_enabled() {
                    host.audio_write_nr12(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR13 => {
                if host.audio_enabled() {
                    host.audio_write_nr13(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR14 => {
                if host.audio_enabled() {
                    host.audio_write_nr14(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR21 => {
                if host.audio_enabled() {
                    host.audio_write_nr21(value);
                } else {
                    if host.audio_style() == GB_AUDIO_DMG {
                        host.audio_write_nr21(value & register_mask(GB_REG_NR21));
                    }
                    value = 0;
                }
            }
            GB_REG_NR22 => {
                if host.audio_enabled() {
                    host.audio_write_nr22(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR23 => {
                if host.audio_enabled() {
                    host.audio_write_nr23(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR24 => {
                if host.audio_enabled() {
                    host.audio_write_nr24(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR30 => {
                if host.audio_enabled() {
                    host.audio_write_nr30(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR31 => {
                if host.audio_enabled() || host.audio_style() == GB_AUDIO_DMG {
                    host.audio_write_nr31(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR32 => {
                if host.audio_enabled() {
                    host.audio_write_nr32(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR33 => {
                if host.audio_enabled() {
                    host.audio_write_nr33(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR34 => {
                if host.audio_enabled() {
                    host.audio_write_nr34(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR41 => {
                if host.audio_enabled() || host.audio_style() == GB_AUDIO_DMG {
                    host.audio_write_nr41(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR42 => {
                if host.audio_enabled() {
                    host.audio_write_nr42(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR43 => {
                if host.audio_enabled() {
                    host.audio_write_nr43(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR44 => {
                if host.audio_enabled() {
                    host.audio_write_nr44(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR50 => {
                if host.audio_enabled() {
                    host.audio_write_nr50(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR51 => {
                if host.audio_enabled() {
                    host.audio_write_nr51(value);
                } else {
                    value = 0;
                }
            }
            GB_REG_NR52 => {
                host.audio_write_nr52(value);
                value &= 0x80;
                value |= host.read_io(GB_REG_NR52) & 0x0F;
            }
            GB_REG_WAVE_0..=GB_REG_WAVE_F => {
                let timestamp = host.audio_current_time();
                host.audio_run(timestamp, 0x4);
                let index = usize::from(address - GB_REG_WAVE_0);
                if !host.audio_playing_ch3() {
                    host.audio_ch3_set_wave_byte(index, value);
                } else if host.audio_ch3_readable() || host.audio_style() == GB_AUDIO_CGB {
                    let window = host.audio_ch3_window();
                    host.audio_ch3_set_wave_byte((window >> 1) as usize, value);
                }
            }
            GB_REG_JOYP => {
                host.write_io(GB_REG_JOYP, value | 0x0F);
                read_keys(host);
                if host.model() & GB_MODEL_SGB != 0 {
                    write_sgb_bits(host, (value >> 4) & 3);
                }
                return;
            }
            GB_REG_TIMA => {
                if value != 0 && host.timer_until_irq() > 2 - host.double_speed() as i32 {
                    host.timer_deschedule_irq();
                }
                if host.timer_until_irq() == host.double_speed() as i32 - 2 {
                    return;
                }
            }
            GB_REG_TMA => {
                if host.timer_until_irq() == host.double_speed() as i32 - 2 {
                    host.write_io(GB_REG_TIMA, value);
                }
            }
            GB_REG_TAC => value = host.timer_update_tac(value),
            GB_REG_IF => {
                host.write_io(GB_REG_IF, value | 0xE0);
                host.update_irqs();
                return;
            }
            GB_REG_LCDC => {
                // TODO: handle GBC differences
                host.video_process_dots(0);
                value = host.video_write_register(address, value);
                host.video_write_lcdc(value);
            }
            GB_REG_LYC => host.video_write_lyc(value),
            GB_REG_DMA => host.memory_dma(u16::from(value) << 8),
            GB_REG_SCY | GB_REG_SCX | GB_REG_WY | GB_REG_WX => {
                host.video_process_dots(0);
                value = host.video_write_register(address, value);
            }
            GB_REG_BGP | GB_REG_OBP0 | GB_REG_OBP1 => {
                host.video_process_dots(0);
                host.video_write_palette(address, value);
            }
            GB_REG_STAT => {
                host.video_write_stat(value);
                value = host.video_stat();
            }
            GB_REG_BANK => {
                if host.read_io(GB_REG_BANK) == 0xFF {
                    host.unmap_bios();
                    if host.model() >= GB_MODEL_CGB && host.read_io(GB_REG_KEY0) < 0x80 {
                        host.set_model(GB_MODEL_DMG);
                        host.video_disable_cgb();
                    }
                }
            }
            GB_REG_IE => {
                host.write_ie(value);
                host.update_irqs();
                return;
            }
            _ => {
                if host.model() >= GB_MODEL_CGB {
                    match address {
                        GB_REG_KEY0 => {}
                        GB_REG_KEY1 => {
                            value &= 0x1;
                            value |= host.read_io(address) & 0x80;
                        }
                        GB_REG_VBK => host.video_switch_bank(value),
                        GB_REG_HDMA1 | GB_REG_HDMA2 | GB_REG_HDMA3 | GB_REG_HDMA4 => {
                            // Handled transparently by the registers
                        }
                        GB_REG_HDMA5 => value = host.memory_write_hdma5(value),
                        GB_REG_BCPS => {
                            let index = value & 0x3F;
                            host.video_set_bcp_index(i32::from(index));
                            host.video_set_bcp_increment(value & 0x80 != 0);
                            let word = host.video_palette_word(usize::from(index >> 1));
                            host.write_io(GB_REG_BCPD, (word >> (8 * (index & 1))) as u8);
                        }
                        GB_REG_BCPD => {
                            host.video_write_palette(address, value);
                            return;
                        }
                        GB_REG_OCPS => {
                            let index = value & 0x3F;
                            host.video_set_ocp_index(i32::from(index));
                            host.video_set_ocp_increment(value & 0x80 != 0);
                            let word = host.video_palette_word(8 * 4 + usize::from(index >> 1));
                            host.write_io(GB_REG_OCPD, (word >> (8 * (index & 1))) as u8);
                        }
                        GB_REG_OCPD => {
                            host.video_write_palette(address, value);
                            return;
                        }
                        GB_REG_SVBK => {
                            host.memory_switch_wram_bank(i32::from(value));
                            value &= 7;
                        }
                        _ => return,
                    }
                } else {
                    return;
                }
            }
        }
        host.write_io(address, value);
    }

    /// `GBIORead`.
    #[must_use]
    pub fn read(host: &mut impl IoHost, address: u8) -> u8 {
        match address {
            GB_REG_JOYP => {
                host.invoke_keys_read();
                return read_keys_filtered(host);
            }
            GB_REG_IE => return host.read_ie(),
            GB_REG_WAVE_0..=GB_REG_WAVE_F => {
                if host.audio_playing_ch3() {
                    let timestamp = host.audio_current_time();
                    host.audio_run(timestamp, 0x4);
                    if host.audio_ch3_readable() || host.audio_style() == GB_AUDIO_CGB {
                        return host.audio_ch3_wave_byte((host.audio_ch3_window() >> 1) as usize);
                    }
                    return 0xFF;
                }
                return host.audio_ch3_wave_byte(usize::from(address - GB_REG_WAVE_0));
            }
            GB_REG_PCM12 => {
                if host.model() >= GB_MODEL_CGB && host.audio_enabled() {
                    let timestamp = host.audio_current_time();
                    host.audio_run(timestamp, 0x3);
                    return (i32::from(host.audio_ch1_sample())
                        | (i32::from(host.audio_ch2_sample()) << 4))
                        as u8;
                }
            }
            GB_REG_PCM34 => {
                if host.model() >= GB_MODEL_CGB && host.audio_enabled() {
                    let timestamp = host.audio_current_time();
                    host.audio_run(timestamp, 0xC);
                    return (i32::from(host.audio_ch3_sample())
                        | (i32::from(host.audio_ch4_sample()) << 4))
                        as u8;
                }
            }
            _ => {
                if is_unknown_read(address) {
                    return 0xFF;
                }
            }
        }
        host.read_io(address) | register_mask(address)
    }

    /// `GBTestKeypadIRQ`.
    pub fn test_keypad_irq(host: &mut impl IoHost) {
        read_keys(host);
    }

    /// `GBIOSerialize`.
    #[must_use]
    pub fn serialize(host: &impl IoHost) -> SerializedIo {
        let mut io = [0; IO_SIZE];
        for (register, slot) in io.iter_mut().enumerate() {
            *slot = host.read_io(register as u8);
        }
        SerializedIo {
            io,
            ie: host.read_ie(),
        }
    }

    /// `GBIODeserialize`.
    pub fn deserialize(host: &mut impl IoHost, state: &SerializedIo) {
        for (register, &value) in state.io.iter().enumerate() {
            host.write_io(register as u8, value);
        }
        host.write_ie(state.ie);

        let enable = state.io[usize::from(GB_REG_NR52)] & 0x80 != 0;
        host.audio_set_enable(enable);
        if enable {
            host.audio_set_playing_ch(0, false);
            Self::write(host, GB_REG_NR10, state.io[usize::from(GB_REG_NR10)]);
            Self::write(host, GB_REG_NR11, state.io[usize::from(GB_REG_NR11)]);
            Self::write(host, GB_REG_NR12, state.io[usize::from(GB_REG_NR12)]);
            Self::write(host, GB_REG_NR13, state.io[usize::from(GB_REG_NR13)]);
            let frequency = host.audio_square_frequency(0) & 0xFF;
            host.audio_set_square_frequency(
                0,
                frequency | (i32::from(state.io[usize::from(GB_REG_NR14)] & 0x7) << 8),
            );
            host.audio_set_square_stop(0, state.io[usize::from(GB_REG_NR14)] & 0x40 != 0);

            host.audio_set_playing_ch(1, false);
            Self::write(host, GB_REG_NR21, state.io[usize::from(GB_REG_NR21)]);
            Self::write(host, GB_REG_NR22, state.io[usize::from(GB_REG_NR22)]);
            Self::write(host, GB_REG_NR23, state.io[usize::from(GB_REG_NR23)]);
            let frequency = host.audio_square_frequency(1) & 0xFF;
            host.audio_set_square_frequency(
                1,
                frequency | (i32::from(state.io[usize::from(GB_REG_NR24)] & 0x7) << 8),
            );
            host.audio_set_square_stop(1, state.io[usize::from(GB_REG_NR24)] & 0x40 != 0);

            host.audio_set_playing_ch(2, false);
            Self::write(host, GB_REG_NR30, state.io[usize::from(GB_REG_NR30)]);
            Self::write(host, GB_REG_NR31, state.io[usize::from(GB_REG_NR31)]);
            Self::write(host, GB_REG_NR32, state.io[usize::from(GB_REG_NR32)]);
            Self::write(host, GB_REG_NR33, state.io[usize::from(GB_REG_NR33)]);
            let rate = host.audio_wave_rate() & 0xFF;
            host.audio_set_wave_rate(
                rate | (i32::from(state.io[usize::from(GB_REG_NR34)] & 0x7) << 8),
            );
            host.audio_set_wave_stop(state.io[usize::from(GB_REG_NR34)] & 0x40 != 0);

            host.audio_set_playing_ch(3, false);
            Self::write(host, GB_REG_NR41, state.io[usize::from(GB_REG_NR41)]);
            Self::write(host, GB_REG_NR42, state.io[usize::from(GB_REG_NR42)]);
            Self::write(host, GB_REG_NR43, state.io[usize::from(GB_REG_NR43)]);
            host.audio_set_noise_stop(state.io[usize::from(GB_REG_NR44)] & 0x40 != 0);

            Self::write(host, GB_REG_NR50, state.io[usize::from(GB_REG_NR50)]);
            Self::write(host, GB_REG_NR51, state.io[usize::from(GB_REG_NR51)]);
        }

        for register in [GB_REG_LCDC, GB_REG_SCY, GB_REG_SCX, GB_REG_WY, GB_REG_WX] {
            host.video_write_register(register, state.io[usize::from(register)]);
        }
        if host.model() == GB_MODEL_SGB {
            for register in [GB_REG_BGP, GB_REG_OBP0, GB_REG_OBP1] {
                host.video_write_register(register, state.io[usize::from(register)]);
            }
        }
        host.video_set_stat(state.io[usize::from(GB_REG_STAT)]);
    }
}

/// Addresses `GBIORead` recognizes but that are not one of its early-return arms: every register
/// through `WX`, the CGB block it documents as transparent, and the CGB-only `PCM` reads.
fn is_unknown_read(address: u8) -> bool {
    !matches!(
        address,
        GB_REG_SB
            | GB_REG_SC
            | GB_REG_IF
            | GB_REG_NR10
            | GB_REG_NR11
            | GB_REG_NR12
            | GB_REG_NR14
            | GB_REG_NR21
            | GB_REG_NR22
            | GB_REG_NR24
            | GB_REG_NR30
            | GB_REG_NR32
            | GB_REG_NR34
            | GB_REG_NR41
            | GB_REG_NR42
            | GB_REG_NR43
            | GB_REG_NR44
            | GB_REG_NR50
            | GB_REG_NR51
            | GB_REG_NR52
            | GB_REG_DIV
            | GB_REG_TIMA
            | GB_REG_TMA
            | GB_REG_TAC
            | GB_REG_STAT
            | GB_REG_LCDC
            | GB_REG_SCY
            | GB_REG_SCX
            | GB_REG_LY
            | GB_REG_LYC
            | GB_REG_DMA
            | GB_REG_BGP
            | GB_REG_OBP0
            | GB_REG_OBP1
            | GB_REG_WY
            | GB_REG_WX
            | GB_REG_KEY1
            | GB_REG_VBK
            | GB_REG_HDMA1
            | GB_REG_HDMA2
            | GB_REG_HDMA3
            | GB_REG_HDMA4
            | GB_REG_HDMA5
            | GB_REG_BCPS
            | GB_REG_BCPD
            | GB_REG_OCPS
            | GB_REG_OCPD
            | GB_REG_SVBK
            | GB_REG_PSWX
            | GB_REG_PSWY
            | GB_REG_UNK75
    )
}

/// `_readKeys`.
fn read_keys(host: &mut impl IoHost) -> u8 {
    let mut keys = host.key_source();
    if host.sgb_current_controller() != 0 {
        keys = 0;
    }
    let joyp = host.read_io(GB_REG_JOYP);
    match joyp & 0x30 {
        0x30 => keys = host.sgb_current_controller(),
        0x20 => keys >>= 4,
        0x10 => {}
        _ => keys |= keys >> 4,
    }
    let value = (0xCF | joyp) ^ (keys & 0xF);
    host.write_io(GB_REG_JOYP, value);
    if joyp & !value & 0xF != 0 {
        host.write_io(GB_REG_IF, host.read_io(GB_REG_IF) | (1 << GB_IRQ_KEYPAD));
        host.update_irqs();
    }
    value
}

/// `_readKeysFiltered`.
fn read_keys_filtered(host: &mut impl IoHost) -> u8 {
    let mut keys = read_keys(host);
    if !host.allow_opposing_directions() && (keys & 0x30) == 0x20 {
        let rl = keys & 0x03;
        let ud = keys & 0x0C;
        if rl == 0 {
            keys |= 0x03;
        }
        if ud == 0 {
            keys |= 0x0C;
        }
    }
    keys
}

/// `_writeSGBBits`.
fn write_sgb_bits(host: &mut impl IoHost, bits: u8) {
    if bits == 0 {
        host.set_sgb_bit(-1);
        host.clear_sgb_packet();
    }
    if bits == host.sgb_current_bits() {
        return;
    }
    if bits & 2 != 0 {
        if host.sgb_increment() {
            host.set_sgb_increment(false);
            let controller = (host.sgb_current_controller() + 1) & host.sgb_controllers();
            host.set_sgb_current_controller(controller);
        }
    } else if host.sgb_current_bits() & 2 != 0 {
        let increment = !host.sgb_increment();
        host.set_sgb_increment(increment);
    }
    host.set_sgb_current_bits(bits);
    if host.sgb_bit() == 128 && bits == 2 {
        let mut packet = [0; 16];
        for (index, slot) in packet.iter_mut().enumerate() {
            *slot = host.sgb_packet_byte(index);
        }
        host.video_write_sgb_packet(&packet);
        host.set_sgb_bit(host.sgb_bit() + 1);
    }
    if host.sgb_bit() >= 128 {
        return;
    }
    match bits {
        1 => {
            let bit = host.sgb_bit();
            if bit < 0 {
                return;
            }
            let index = (bit >> 3) as usize;
            let value = host.sgb_packet_byte(index) | (1 << (bit & 7));
            host.set_sgb_packet_byte(index, value);
        }
        3 => host.set_sgb_bit(host.sgb_bit() + 1),
        _ => {}
    }
}
