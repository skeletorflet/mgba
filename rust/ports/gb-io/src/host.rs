//! The machine seam used by [`Io`](crate::Io).
//!
//! `io.c` reaches into `struct GB` for two kinds of state: `memory.io` (the 128-byte register
//! page) plus `memory.ie`, which [`IoHost::read_io`]/[`IoHost::write_io`]/[`IoHost::read_ie`]/
//! [`IoHost::write_ie`] expose, and the side effects of the units each register arm calls. Every
//! unit call site has its own hook with the signature of the C entry point, so a host can forward
//! it to the ported unit crate:
//!
//! | Hook | C entry point | Ported unit |
//! | --- | --- | --- |
//! | [`IoHost::sio_write_sb`], [`IoHost::sio_write_sc`] | `GBSIOWriteSB`, `GBSIOWriteSC` | `gb-peripherals` |
//! | [`IoHost::timer_div_reset`] and friends | `GBTimerDivReset`, `GBTimerUpdateTAC`, `mTimingUntil` | `gb-peripherals` |
//! | `audio_*` | `GBAudioWriteNR*`, `GBAudioRun` | `gb-audio` |
//! | `video_*` | `GBVideoWrite*`, `GBVideoProcessDots`, the renderer | `gb-video` |
//! | `memory_*`, [`IoHost::unmap_bios`] | `GBMemoryDMA`, `GBMemoryWriteHDMA5`, ... | `gb-memory` |
//! | [`IoHost::invoke_keys_read`], [`IoHost::key_source`] | `mCALLBACKS_INVOKE(gb, keysRead)` | `gb-peripherals`/core |
//! | [`IoHost::update_irqs`] | `GBUpdateIRQs` | core IRQ dispatch |
//!
//! The SGB packet assembler registers (`sgbBit`, `sgbPacket`, `sgbControllers`, ...) live in
//! `struct GB`, so they are hooks as well. [`RegisterHost`] is a plain register-storage fallback
//! for the out-of-scope units: it keeps the I/O page, model, key source, SGB state and the video
//! palette bytes, and stubs the unit dispatch.

use crate::registers::{
    self, GB_REG_BCPD, GB_REG_BCPS, GB_REG_BGP, GB_REG_OBP0, GB_REG_OBP1, GB_REG_OCPD, GB_REG_OCPS,
    GB_REG_STAT, IO_SIZE,
};

/// The machine behind the I/O block.
///
/// Every method with a default implementation is a unit hook the plain fallback host does not
/// implement; a host using the ported unit crates overrides them.
pub trait IoHost {
    /// Reads `memory.io[register]` (`register < IO_SIZE`).
    fn read_io(&self, register: u8) -> u8;
    /// Writes `memory.io[register]` (`register < IO_SIZE`).
    fn write_io(&mut self, register: u8, value: u8);

    /// Reads `memory.ie`.
    fn read_ie(&self) -> u8;
    /// Writes `memory.ie`.
    fn write_ie(&mut self, value: u8);

    /// `gb->model`.
    fn model(&self) -> u32;
    /// Writes `gb->model` (the `BANK` register can demote a CGB to DMG).
    fn set_model(&mut self, _model: u32) {}

    /// `gb->doubleSpeed` (0 or 1).
    fn double_speed(&self) -> u32;

    /// `GBUpdateIRQs`.
    fn update_irqs(&mut self) {}

    /* ---- serial ---- */

    /// `GBSIOWriteSB(&gb->sio, value)`.
    fn sio_write_sb(&mut self, _value: u8) {}
    /// `GBSIOWriteSC(&gb->sio, value)`.
    fn sio_write_sc(&mut self, _value: u8) {}

    /* ---- timer ---- */

    /// `GBTimerDivReset(&gb->timer)`.
    fn timer_div_reset(&mut self) {}
    /// `GBTimerUpdateTAC(&gb->timer, value)`; returns the value stored in the I/O page.
    fn timer_update_tac(&mut self, value: u8) -> u8 {
        value
    }
    /// `mTimingUntil(&gb->timing, &gb->timer.irq)`, including a descheduled event's deadline.
    fn timer_until_irq(&self) -> i32 {
        i32::MAX
    }
    /// `mTimingDeschedule(&gb->timing, &gb->timer.irq)`.
    fn timer_deschedule_irq(&mut self) {}

    /* ---- audio ---- */

    /// `gb->audio.enable`.
    fn audio_enabled(&self) -> bool {
        self.read_io(registers::GB_REG_NR52) & 0x80 != 0
    }
    /// `gb->audio.style`.
    fn audio_style(&self) -> u32 {
        registers::GB_AUDIO_DMG
    }
    /// `mTimingCurrentTime(gb->audio.timing)`.
    fn audio_current_time(&self) -> i32 {
        0
    }
    /// `GBAudioRun(&gb->audio, timestamp, channels)`.
    fn audio_run(&mut self, _timestamp: i32, _channels: u32) {}

    fn audio_write_nr10(&mut self, _value: u8) {}
    fn audio_write_nr11(&mut self, _value: u8) {}
    fn audio_write_nr12(&mut self, _value: u8) {}
    fn audio_write_nr13(&mut self, _value: u8) {}
    fn audio_write_nr14(&mut self, _value: u8) {}
    fn audio_write_nr21(&mut self, _value: u8) {}
    fn audio_write_nr22(&mut self, _value: u8) {}
    fn audio_write_nr23(&mut self, _value: u8) {}
    fn audio_write_nr24(&mut self, _value: u8) {}
    fn audio_write_nr30(&mut self, _value: u8) {}
    fn audio_write_nr31(&mut self, _value: u8) {}
    fn audio_write_nr32(&mut self, _value: u8) {}
    fn audio_write_nr33(&mut self, _value: u8) {}
    fn audio_write_nr34(&mut self, _value: u8) {}
    fn audio_write_nr41(&mut self, _value: u8) {}
    fn audio_write_nr42(&mut self, _value: u8) {}
    fn audio_write_nr43(&mut self, _value: u8) {}
    fn audio_write_nr44(&mut self, _value: u8) {}
    fn audio_write_nr50(&mut self, _value: u8) {}
    fn audio_write_nr51(&mut self, _value: u8) {}
    fn audio_write_nr52(&mut self, _value: u8) {}

    /// `gb->audio.playingCh3`.
    fn audio_playing_ch3(&self) -> bool {
        false
    }
    /// `gb->audio.ch3.readable`.
    fn audio_ch3_readable(&self) -> bool {
        false
    }
    /// `gb->audio.ch3.window`.
    fn audio_ch3_window(&self) -> i32 {
        0
    }
    /// `gb->audio.ch3.wavedata8[index]`.
    fn audio_ch3_wave_byte(&self, _index: usize) -> u8 {
        0
    }
    /// Writes `gb->audio.ch3.wavedata8[index]`.
    fn audio_ch3_set_wave_byte(&mut self, _index: usize, _value: u8) {}

    /// `gb->audio.ch1.sample`.
    fn audio_ch1_sample(&self) -> i8 {
        0
    }
    /// `gb->audio.ch2.sample`.
    fn audio_ch2_sample(&self) -> i8 {
        0
    }
    /// `gb->audio.ch3.sample`.
    fn audio_ch3_sample(&self) -> i8 {
        0
    }
    /// `gb->audio.ch4.sample`.
    fn audio_ch4_sample(&self) -> i8 {
        0
    }

    /* ---- video ---- */

    /// `GBVideoProcessDots(&gb->video, cyclesLate)`.
    fn video_process_dots(&mut self, _cycles_late: u32) {}
    /// `renderer->writeVideoRegister(renderer, address, value)`; returns the stored value.
    fn video_write_register(&mut self, _address: u8, value: u8) -> u8 {
        value
    }
    /// `GBVideoWriteLCDC(&gb->video, value)`.
    fn video_write_lcdc(&mut self, _value: u8) {}
    /// `GBVideoWriteLYC(&gb->video, value)`.
    fn video_write_lyc(&mut self, _value: u8) {}
    /// `GBVideoWritePalette(&gb->video, address, value)`.
    fn video_write_palette(&mut self, _address: u8, _value: u8) {}
    /// `GBVideoWriteSTAT(&gb->video, value)`.
    fn video_write_stat(&mut self, _value: u8) {}
    /// `gb->video.stat`.
    fn video_stat(&self) -> u8 {
        self.read_io(GB_REG_STAT)
    }
    /// `GBVideoWriteSGBPacket(&gb->video, data)`.
    fn video_write_sgb_packet(&mut self, _data: &[u8; 16]) {}
    /// `GBVideoDisableCGB(&gb->video)`.
    fn video_disable_cgb(&mut self) {}
    /// `GBVideoSwitchBank(&gb->video, value)`.
    fn video_switch_bank(&mut self, _value: u8) {}

    /// `gb->video.bcpIndex`.
    fn video_bcp_index(&self) -> i32 {
        0
    }
    /// Writes `gb->video.bcpIndex`.
    fn video_set_bcp_index(&mut self, _index: i32) {}
    /// `gb->video.bcpIncrement`.
    fn video_bcp_increment(&self) -> bool {
        false
    }
    /// Writes `gb->video.bcpIncrement`.
    fn video_set_bcp_increment(&mut self, _increment: bool) {}
    /// `gb->video.ocpIndex`.
    fn video_ocp_index(&self) -> i32 {
        0
    }
    /// Writes `gb->video.ocpIndex`.
    fn video_set_ocp_index(&mut self, _index: i32) {}
    /// `gb->video.ocpIncrement`.
    fn video_ocp_increment(&self) -> bool {
        false
    }
    /// Writes `gb->video.ocpIncrement`.
    fn video_set_ocp_increment(&mut self, _increment: bool) {}
    /// `gb->video.palette[index]`.
    fn video_palette_word(&self, _index: usize) -> u16 {
        0
    }
    /// Writes `gb->video.stat` from a savestate.
    fn video_set_stat(&mut self, _value: u8) {}

    /* ---- memory ---- */

    /// `GBMemoryDMA(gb, base)`.
    fn memory_dma(&mut self, _base: u16) {}
    /// `GBMemoryWriteHDMA5(gb, value)`; returns the value stored in the I/O page.
    fn memory_write_hdma5(&mut self, value: u8) -> u8 {
        value
    }
    /// `GBMemorySwitchWramBank(&gb->memory, bank)`.
    fn memory_switch_wram_bank(&mut self, _bank: i32) {}
    /// `GBUnmapBIOS(gb)`.
    fn unmap_bios(&mut self) {}

    /* ---- keypad ---- */

    /// `*gb->keySource`.
    fn key_source(&self) -> u8 {
        0xFF
    }
    /// `gb->allowOpposingDirections`.
    fn allow_opposing_directions(&self) -> bool {
        true
    }
    /// `mCALLBACKS_INVOKE(gb, keysRead)`.
    fn invoke_keys_read(&mut self) {}

    /* ---- SGB ---- */

    /// `gb->sgbCurrentController`.
    fn sgb_current_controller(&self) -> u8 {
        0
    }
    /// Writes `gb->sgbCurrentController`.
    fn set_sgb_current_controller(&mut self, _value: u8) {}
    /// `gb->sgbControllers`.
    fn sgb_controllers(&self) -> u8 {
        0
    }
    /// Writes `gb->sgbControllers`.
    fn set_sgb_controllers(&mut self, _value: u8) {}
    /// `gb->sgbBit`.
    fn sgb_bit(&self) -> i32 {
        0
    }
    /// Writes `gb->sgbBit`.
    fn set_sgb_bit(&mut self, _bit: i32) {}
    /// `gb->currentSgbBits`.
    fn sgb_current_bits(&self) -> u8 {
        0
    }
    /// Writes `gb->currentSgbBits`.
    fn set_sgb_current_bits(&mut self, _bits: u8) {}
    /// `gb->sgbIncrement`.
    fn sgb_increment(&self) -> bool {
        false
    }
    /// Writes `gb->sgbIncrement`.
    fn set_sgb_increment(&mut self, _increment: bool) {}
    /// `gb->sgbPacket[index]`.
    fn sgb_packet_byte(&self, _index: usize) -> u8 {
        0
    }
    /// Writes `gb->sgbPacket[index]`.
    fn set_sgb_packet_byte(&mut self, _index: usize, _value: u8) {}
    /// `memset(gb->sgbPacket, 0, sizeof(gb->sgbPacket))`.
    fn clear_sgb_packet(&mut self) {}

    /* ---- savestate restore ---- */

    /// Writes `gb->audio.enable`.
    fn audio_set_enable(&mut self, _enable: bool) {}
    /// Writes `gb->audio.playingChN`; `channel` is 0-3.
    fn audio_set_playing_ch(&mut self, _channel: usize, _playing: bool) {}
    /// `gb->audio.chN.control.frequency` for the two square channels; `channel` is 0 or 1.
    fn audio_square_frequency(&self, _channel: usize) -> i32 {
        0
    }
    /// Writes `gb->audio.chN.control.frequency`.
    fn audio_set_square_frequency(&mut self, _channel: usize, _value: i32) {}
    /// `gb->audio.chN.control.stop` for the two square channels.
    fn audio_square_stop(&self, _channel: usize) -> bool {
        false
    }
    /// Writes `gb->audio.chN.control.stop`.
    fn audio_set_square_stop(&mut self, _channel: usize, _stop: bool) {}
    /// `gb->audio.ch3.rate`.
    fn audio_wave_rate(&self) -> i32 {
        0
    }
    /// Writes `gb->audio.ch3.rate`.
    fn audio_set_wave_rate(&mut self, _rate: i32) {}
    /// `gb->audio.ch3.stop`.
    fn audio_wave_stop(&self) -> bool {
        false
    }
    /// Writes `gb->audio.ch3.stop`.
    fn audio_set_wave_stop(&mut self, _stop: bool) {}
    /// `gb->audio.ch4.stop`.
    fn audio_noise_stop(&self) -> bool {
        false
    }
    /// Writes `gb->audio.ch4.stop`.
    fn audio_set_noise_stop(&mut self, _stop: bool) {}
}

/// A plain register-storage host.
///
/// It keeps the I/O page, `IE`, the model and double-speed latch, the key source, the SGB packet
/// assembler and a minimal video palette, and implements no unit side effects. It exists so the
/// register block can be used without a full machine, and doubles as the crate's example of the
/// seam.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterHost {
    io: [u8; IO_SIZE],
    ie: u8,
    model: u32,
    style: u32,
    double_speed: u32,
    key_source: u8,
    allow_opposing_directions: bool,

    sgb_bit: i32,
    current_sgb_bits: u8,
    sgb_increment: bool,
    sgb_packet: [u8; 16],
    sgb_controllers: u8,
    sgb_current_controller: u8,

    video_stat: u8,
    bcp_index: i32,
    bcp_increment: bool,
    ocp_index: i32,
    ocp_increment: bool,
    palette: [u16; 64],
    dmg_palette: [u16; 12],
    video_mode: i32,
}

impl RegisterHost {
    /// Creates a fallback host for `model` and audio `style` with an empty I/O page.
    #[must_use]
    pub fn new(model: u32, style: u32) -> Self {
        let dmg_palette = [
            0x7FFF, 0x56B5, 0x294A, 0x0000, 0x7FFF, 0x56B5, 0x294A, 0x0000, 0x7FFF, 0x56B5, 0x294A,
            0x0000,
        ];
        Self {
            io: [0; IO_SIZE],
            ie: 0,
            model,
            style,
            double_speed: 0,
            key_source: 0xFF,
            allow_opposing_directions: true,
            sgb_bit: 0,
            current_sgb_bits: 0,
            sgb_increment: false,
            sgb_packet: [0; 16],
            sgb_controllers: 0,
            sgb_current_controller: 0,
            video_stat: 0,
            bcp_index: 0,
            bcp_increment: false,
            ocp_index: 0,
            ocp_increment: false,
            palette: [0; 64],
            dmg_palette,
            video_mode: 0,
        }
    }

    /// The I/O page.
    #[must_use]
    pub fn io(&self) -> &[u8; IO_SIZE] {
        &self.io
    }

    /// The key source byte (`*gb->keySource`).
    pub fn set_key_source(&mut self, keys: u8) {
        self.key_source = keys;
    }

    /// Sets `gb->doubleSpeed`.
    pub fn set_double_speed(&mut self, double_speed: u32) {
        self.double_speed = double_speed;
    }

    /// Sets `gb->allowOpposingDirections`.
    pub fn set_allow_opposing_directions(&mut self, allow: bool) {
        self.allow_opposing_directions = allow;
    }

    /// Sets the video mode used to gate CGB palette writes.
    pub fn set_video_mode(&mut self, mode: i32) {
        self.video_mode = mode;
    }

    /// Sets the SGB controller count (`gb->sgbControllers`).
    pub fn set_sgb_controllers(&mut self, controllers: u8) {
        self.sgb_controllers = controllers;
    }

    /// Seeds `gb->sgbCurrentController`, `gb->sgbBit` and `gb->currentSgbBits`.
    pub fn set_sgb_state(&mut self, controller: u8, bit: i32, bits: u8) {
        self.sgb_current_controller = controller;
        self.sgb_bit = bit;
        self.current_sgb_bits = bits;
    }
}

impl IoHost for RegisterHost {
    fn read_io(&self, register: u8) -> u8 {
        self.io[usize::from(register)]
    }

    fn write_io(&mut self, register: u8, value: u8) {
        self.io[usize::from(register)] = value;
    }

    fn read_ie(&self) -> u8 {
        self.ie
    }

    fn write_ie(&mut self, value: u8) {
        self.ie = value;
    }

    fn model(&self) -> u32 {
        self.model
    }

    fn set_model(&mut self, model: u32) {
        self.model = model;
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn audio_style(&self) -> u32 {
        self.style
    }

    fn video_write_register(&mut self, _address: u8, value: u8) -> u8 {
        value
    }

    fn video_write_palette(&mut self, address: u8, value: u8) {
        if self.model < registers::GB_MODEL_SGB {
            match address {
                GB_REG_BGP => {
                    for (i, entry) in self.palette.iter_mut().take(4).enumerate() {
                        *entry = self.dmg_palette[(usize::from(value) >> (i * 2)) & 3];
                    }
                }
                GB_REG_OBP0 => {
                    for i in 0..4 {
                        self.palette[8 * 4 + i] =
                            self.dmg_palette[((usize::from(value) >> (i * 2)) & 3) | 4];
                    }
                }
                GB_REG_OBP1 => {
                    for i in 0..4 {
                        self.palette[9 * 4 + i] =
                            self.dmg_palette[((usize::from(value) >> (i * 2)) & 3) | 8];
                    }
                }
                _ => {}
            }
        } else if self.model >= registers::GB_MODEL_CGB {
            match address {
                GB_REG_BCPD => {
                    let index = usize::try_from(self.bcp_index >> 1).unwrap_or(0) & 0x3F;
                    self.write_palette_byte(index, value, self.bcp_index);
                    if self.bcp_increment {
                        self.bcp_index = (self.bcp_index + 1) & 0x3F;
                        self.io[usize::from(GB_REG_BCPS)] =
                            (self.io[usize::from(GB_REG_BCPS)] & 0x80) | self.bcp_index as u8;
                    }
                    self.io[usize::from(GB_REG_BCPD)] =
                        (self.palette[index] >> (8 * (self.bcp_index & 1))) as u8;
                }
                GB_REG_OCPD => {
                    let index = 8 * 4 + (usize::try_from(self.ocp_index >> 1).unwrap_or(0) & 0x3F);
                    self.write_palette_byte(index, value, self.ocp_index);
                    if self.ocp_increment {
                        self.ocp_index = (self.ocp_index + 1) & 0x3F;
                        self.io[usize::from(GB_REG_OCPS)] =
                            (self.io[usize::from(GB_REG_OCPS)] & 0x80) | self.ocp_index as u8;
                    }
                    self.io[usize::from(GB_REG_OCPD)] =
                        (self.palette[index] >> (8 * (self.ocp_index & 1))) as u8;
                }
                _ => {}
            }
        }
    }

    fn video_write_stat(&mut self, value: u8) {
        // `GBVideoWriteSTAT` keeps the mode bits and replaces the selection bits.
        self.video_stat = (self.video_stat & 0x7) | (value & 0x78);
    }

    fn video_stat(&self) -> u8 {
        self.video_stat
    }

    fn video_bcp_index(&self) -> i32 {
        self.bcp_index
    }

    fn video_set_bcp_index(&mut self, index: i32) {
        self.bcp_index = index;
    }

    fn video_bcp_increment(&self) -> bool {
        self.bcp_increment
    }

    fn video_set_bcp_increment(&mut self, increment: bool) {
        self.bcp_increment = increment;
    }

    fn video_ocp_index(&self) -> i32 {
        self.ocp_index
    }

    fn video_set_ocp_index(&mut self, index: i32) {
        self.ocp_index = index;
    }

    fn video_ocp_increment(&self) -> bool {
        self.ocp_increment
    }

    fn video_set_ocp_increment(&mut self, increment: bool) {
        self.ocp_increment = increment;
    }

    fn video_palette_word(&self, index: usize) -> u16 {
        self.palette[index]
    }

    fn video_set_stat(&mut self, value: u8) {
        self.video_stat = value;
    }

    fn key_source(&self) -> u8 {
        self.key_source
    }

    fn allow_opposing_directions(&self) -> bool {
        self.allow_opposing_directions
    }

    fn sgb_current_controller(&self) -> u8 {
        self.sgb_current_controller
    }

    fn set_sgb_current_controller(&mut self, value: u8) {
        self.sgb_current_controller = value;
    }

    fn sgb_controllers(&self) -> u8 {
        self.sgb_controllers
    }

    fn set_sgb_controllers(&mut self, value: u8) {
        self.sgb_controllers = value;
    }

    fn sgb_bit(&self) -> i32 {
        self.sgb_bit
    }

    fn set_sgb_bit(&mut self, bit: i32) {
        self.sgb_bit = bit;
    }

    fn sgb_current_bits(&self) -> u8 {
        self.current_sgb_bits
    }

    fn set_sgb_current_bits(&mut self, bits: u8) {
        self.current_sgb_bits = bits;
    }

    fn sgb_increment(&self) -> bool {
        self.sgb_increment
    }

    fn set_sgb_increment(&mut self, increment: bool) {
        self.sgb_increment = increment;
    }

    fn sgb_packet_byte(&self, index: usize) -> u8 {
        self.sgb_packet[index]
    }

    fn set_sgb_packet_byte(&mut self, index: usize, value: u8) {
        self.sgb_packet[index] = value;
    }

    fn clear_sgb_packet(&mut self) {
        self.sgb_packet = [0; 16];
    }

    fn audio_set_enable(&mut self, enable: bool) {
        if enable {
            self.io[usize::from(registers::GB_REG_NR52)] |= 0x80;
        } else {
            self.io[usize::from(registers::GB_REG_NR52)] &= 0x7F;
        }
    }
}

impl RegisterHost {
    fn write_palette_byte(&mut self, index: usize, value: u8, palette_index: i32) {
        if self.video_mode == 3 {
            return;
        }
        if palette_index & 1 != 0 {
            self.palette[index] = (self.palette[index] & 0x00FF) | (u16::from(value) << 8);
        } else {
            self.palette[index] = (self.palette[index] & 0xFF00) | u16::from(value);
        }
    }
}

impl Default for RegisterHost {
    fn default() -> Self {
        Self::new(registers::GB_MODEL_DMG, registers::GB_AUDIO_DMG)
    }
}
