//! Licensed mappers, MBC7's EEPROM state machine and the RTC latch.

use crate::{
    GB_SIZE_CART_BANK0, GB_SIZE_EXTERNAL_RAM_HALFBANK, GBMBC7_STATE_DO, GBMBC7_STATE_EEPROM_ERAL,
    GBMBC7_STATE_EEPROM_ERASE, GBMBC7_STATE_EEPROM_EWDS, GBMBC7_STATE_EEPROM_EWEN,
    GBMBC7_STATE_EEPROM_READ, GBMBC7_STATE_EEPROM_WRAL, GBMBC7_STATE_EEPROM_WRITE,
    GBMBC7_STATE_IDLE, GBMBC7_STATE_READ_COMMAND, Mbc, MbcHost, MbcState, MbcType, sram_at,
    sram_bank_at, sram_bank_set, sram_set, unix_now,
};

/// `struct GBMBC1State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mbc1State {
    pub mode: i32,
    pub multicart_stride: i32,
    pub bank_lo: u8,
    pub bank_hi: u8,
}

/// `struct GBMBC6State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mbc6State {
    pub flash_bank0: bool,
    pub flash_bank1: bool,
}

/// `struct GBMBC7State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mbc7State {
    pub state: u8,
    pub sr: u16,
    pub address: u8,
    pub writable: bool,
    pub sr_bits: i32,
    pub access: u8,
    pub latch: u8,
    pub eeprom: u8,
}

/// `struct GBMMM01State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mmm01State {
    pub locked: bool,
    pub current_bank0: i32,
}

/// `struct GBM161State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct M161State {
    pub locked: bool,
    pub bank: u8,
}

/// `_GBMBCLatchRTC`.
pub(crate) fn latch_rtc<H: MbcHost>(
    host: &mut H,
    rtc_regs: &mut [u8; 5],
    rtc_last_latch: &mut i64,
) {
    let mut t = host.rtc_unix_time().unwrap_or_else(unix_now);
    let current_latch = t;
    t -= *rtc_last_latch;
    *rtc_last_latch = current_latch;

    let mut diff = rtc_regs[0] as i64 + t % 60;
    if diff < 0 {
        diff += 60;
        t -= 60;
    }
    rtc_regs[0] = (diff % 60) as u8;
    t /= 60;
    t += diff / 60;

    diff = rtc_regs[1] as i64 + t % 60;
    if diff < 0 {
        diff += 60;
        t -= 60;
    }
    rtc_regs[1] = (diff % 60) as u8;
    t /= 60;
    t += diff / 60;

    diff = rtc_regs[2] as i64 + t % 24;
    if diff < 0 {
        diff += 24;
        t -= 24;
    }
    rtc_regs[2] = (diff % 24) as u8;
    t /= 24;
    t += diff / 24;

    diff = rtc_regs[3] as i64 + (((rtc_regs[4] & 1) as i64) << 8) + (t & 0x1FF);
    rtc_regs[3] = diff as u8;
    rtc_regs[4] &= 0xFE;
    rtc_regs[4] |= ((diff >> 8) & 1) as u8;
    if diff & 0x200 != 0 {
        rtc_regs[4] |= 0x80;
    }
}

fn field_is_cs(value: u8) -> bool {
    value & 0x80 != 0
}

fn field_is_clk(value: u8) -> bool {
    value & 0x40 != 0
}

fn field_get_di(value: u8) -> u8 {
    (value >> 1) & 1
}

fn field_get_do(value: u8) -> u8 {
    value & 1
}

fn field_set_do(value: u8, bit: u8) -> u8 {
    (value & !1) | (bit & 1)
}

fn field_fill_do(value: u8) -> u8 {
    value | 1
}

fn field_clear_do(value: u8) -> u8 {
    value & !1
}

impl Mbc {
    pub(crate) fn mbc1_update<H: MbcHost>(&mut self, host: &mut H) {
        let state = *self.ensure_mbc1();
        let stride = state.multicart_stride;
        let mut bank = state.bank_lo as i32;
        bank &= 1i32.wrapping_shl(stride as u32).wrapping_sub(1);
        bank |= (state.bank_hi as i32).wrapping_shl(stride as u32);
        if state.mode != 0 {
            self.switch_bank0(host, (state.bank_hi as i32).wrapping_shl(stride as u32));
            self.switch_sram_bank(host, (state.bank_hi & 3) as i32);
        } else {
            self.switch_bank0(host, 0);
            self.switch_sram_bank(host, 0);
        }
        let state = self.ensure_mbc1();
        if state.bank_lo & 0x1F == 0 {
            state.bank_lo = state.bank_lo.wrapping_add(1);
            bank += 1;
        }
        self.switch_bank(host, bank);
    }

    pub(crate) fn mbc1_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let bank = value & 0x1F;
        match address >> 13 {
            0x0 => match value & 0xF {
                0 => self.sram_access = false,
                0xA => {
                    self.sram_access = true;
                    let current = self.sram_current_bank;
                    self.switch_sram_bank(host, current);
                }
                _ => {}
            },
            0x1 => {
                self.ensure_mbc1().bank_lo = bank;
                self.mbc1_update(host);
            }
            0x2 => {
                self.ensure_mbc1().bank_hi = bank & 3;
                self.mbc1_update(host);
            }
            0x3 => {
                self.ensure_mbc1().mode = (value & 1) as i32;
                self.mbc1_update(host);
            }
            _ => {}
        }
    }

    pub(crate) fn mbc2_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let shift = ((address & 1) * 4) as u32;
        let bank = value & 0xF;
        match (address & 0xC100) >> 8 {
            0x0 => match value & 0x0F {
                0 => self.sram_access = false,
                0xA => self.sram_access = true,
                _ => {}
            },
            0x1 => {
                let mut bank = bank as i32;
                if bank == 0 {
                    bank += 1;
                }
                self.switch_bank(host, bank);
            }
            0x80..=0x83 => {
                if !self.sram_access {
                    return;
                }
                let address = address & 0x1FF;
                let index = (address >> 1) as usize;
                let mask = 0xF0u8 >> shift;
                let mut byte = sram_bank_at(host, self.sram_bank_offset, index) & mask;
                byte |= (value & 0xF) << shift;
                sram_bank_set(host, self.sram_bank_offset, index, byte);
            }
            _ => {}
        }
    }

    pub(crate) fn mbc2_read<H: MbcHost>(&self, host: &H, address: u16) -> u8 {
        if !self.sram_access {
            return 0xFF;
        }
        let address = address & 0x1FF;
        let shift = ((address & 1) * 4) as u32;
        (sram_bank_at(host, self.sram_bank_offset, (address >> 1) as usize) >> shift) | 0xF0
    }

    pub(crate) fn mbc3_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        match address >> 13 {
            0x0 => {
                if value & 0xF == 0xA {
                    self.sram_access = true;
                    let current = self.sram_current_bank;
                    self.switch_sram_bank(host, current);
                } else {
                    self.sram_access = false;
                }
            }
            0x1 => {
                let mut bank = value as i32;
                if host.rom().len() < GB_SIZE_CART_BANK0 * 0x80 {
                    bank &= 0x7F;
                }
                if bank == 0 {
                    bank += 1;
                }
                self.switch_bank(host, bank);
            }
            0x2 => {
                let bank = value & 0xF;
                if bank < 8 {
                    self.switch_sram_bank(host, value as i32);
                    self.rtc_access = false;
                } else if bank <= 0xC {
                    self.active_rtc_reg = (bank - 8) as i32;
                    self.rtc_access = true;
                }
            }
            0x3 => {
                if self.rtc_latched && value == 0 {
                    self.rtc_latched = false;
                } else if !self.rtc_latched && value == 1 {
                    let mut regs = self.rtc_regs;
                    let mut last = self.rtc_last_latch;
                    latch_rtc(host, &mut regs, &mut last);
                    self.rtc_regs = regs;
                    self.rtc_last_latch = last;
                    self.rtc_latched = true;
                }
            }
            _ => {}
        }
    }

    pub(crate) fn mbc5_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let mut value = value;
        match address >> 12 {
            0x0 | 0x1 => match value {
                0 => self.sram_access = false,
                0xA => {
                    self.sram_access = true;
                    let current = self.sram_current_bank;
                    self.switch_sram_bank(host, current);
                }
                _ => {}
            },
            0x2 => {
                let bank = (self.current_bank & 0x100) | value as i32;
                self.switch_bank(host, bank);
            }
            0x3 => {
                let bank = (self.current_bank & 0xFF) | (((value & 1) as i32) << 8);
                self.switch_bank(host, bank);
            }
            0x4 | 0x5 => {
                if self.mbc_type == MbcType::Mbc5Rumble && host.has_rumble() {
                    let current_time = host.current_time();
                    host.set_rumble(
                        (value >> 3) & 1 != 0,
                        current_time.wrapping_sub(self.last_rumble) as u32,
                    );
                    self.last_rumble = current_time;
                    value &= !8;
                }
                self.switch_sram_bank(host, (value & 0xF) as i32);
            }
            _ => {}
        }
    }

    pub(crate) fn mbc6_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let bank = value as i32;
        match address >> 10 {
            0x0 => match value {
                0 => self.sram_access = false,
                0xA => self.sram_access = true,
                _ => {}
            },
            0x1 => self.switch_sram_half_bank(host, 0, bank),
            0x2 => self.switch_sram_half_bank(host, 1, bank),
            0x3 | 0x4 => {}
            0x8 | 0x9 => self.switch_half_bank(host, 0, bank),
            0xA | 0xB => self.mbc6_map_chip(host, 0, value),
            0xC | 0xD => self.switch_half_bank(host, 1, bank),
            0xE | 0xF => self.mbc6_map_chip(host, 1, value),
            0x28..=0x2B if self.sram_access => {
                sram_bank_set(
                    host,
                    self.sram_bank_offset,
                    (address as usize) & (GB_SIZE_EXTERNAL_RAM_HALFBANK - 1),
                    value,
                );
            }
            0x28..=0x2B => {}
            0x2C..=0x2F if self.sram_access => {
                sram_bank_set(
                    host,
                    self.sram_bank1_offset,
                    (address as usize) & (GB_SIZE_EXTERNAL_RAM_HALFBANK - 1),
                    value,
                );
            }
            0x2C..=0x2F => {}
            _ => {}
        }
    }

    fn mbc6_map_chip<H: MbcHost>(&mut self, host: &mut H, half: u8, value: u8) {
        if half == 0 {
            let current = self.current_bank;
            {
                let state = self.ensure_mbc6();
                state.flash_bank0 = value & 0x08 != 0;
            }
            self.switch_half_bank(host, half, current);
        } else {
            let current = self.current_bank1;
            {
                let state = self.ensure_mbc6();
                state.flash_bank1 = value & 0x08 != 0;
            }
            self.switch_half_bank(host, half, current);
        }
    }

    pub(crate) fn mbc6_read<H: MbcHost>(&self, host: &H, address: u16) -> u8 {
        if !self.sram_access {
            return 0xFF;
        }
        match address >> 12 {
            0xA => sram_bank_at(
                host,
                self.sram_bank_offset,
                (address as usize) & (GB_SIZE_EXTERNAL_RAM_HALFBANK - 1),
            ),
            0xB => sram_bank_at(
                host,
                self.sram_bank1_offset,
                (address as usize) & (GB_SIZE_EXTERNAL_RAM_HALFBANK - 1),
            ),
            _ => 0xFF,
        }
    }

    pub(crate) fn mbc7_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        match address >> 13 {
            0x0 => match value {
                0xA => {
                    let state = self.ensure_mbc7();
                    state.access |= 1;
                }
                _ => {
                    let state = self.ensure_mbc7();
                    state.access = 0;
                }
            },
            0x1 => {
                let bank = (value & 0x7F) as i32;
                self.switch_bank(host, bank);
            }
            0x2 => {
                let state = self.ensure_mbc7();
                if value == 0x40 {
                    state.access |= 2;
                } else {
                    state.access &= !2;
                }
            }
            0x5 => {
                self.mbc7_write_eeprom(host, address, value);
            }
            _ => {}
        }
    }

    fn mbc7_write_eeprom<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let state = match &mut self.state {
            MbcState::Mbc7(s) => s,
            _ => return,
        };
        if state.access != 3 {
            return;
        }
        let mut value = value;
        match address & 0xF0 {
            0x00 => {
                state.latch = (value & 0x55 == 0x55) as u8;
                return;
            }
            0x10 => {
                state.latch |= value & 0xAA;
                if state.latch == 0xAB && host.has_rotation() {
                    host.sample_rotation();
                }
                state.latch = 0;
                return;
            }
            0x80 => {}
            _ => return,
        }

        let old = state.eeprom;
        value = field_fill_do(value);
        if !field_is_cs(old) && field_is_cs(value) {
            state.state = GBMBC7_STATE_IDLE;
        }
        if !field_is_clk(old) && field_is_clk(value) {
            if state.state == GBMBC7_STATE_READ_COMMAND
                || state.state == GBMBC7_STATE_EEPROM_WRITE
                || state.state == GBMBC7_STATE_EEPROM_WRAL
            {
                state.sr <<= 1;
                state.sr |= field_get_di(value) as u16;
                state.sr_bits += 1;
            }
            match state.state {
                GBMBC7_STATE_IDLE => {
                    if field_get_di(value) != 0 {
                        state.state = GBMBC7_STATE_READ_COMMAND;
                        state.sr_bits = 0;
                        state.sr = 0;
                    }
                }
                GBMBC7_STATE_READ_COMMAND => {
                    if state.sr_bits == 10 {
                        state.state = 0x10 | (state.sr >> 6) as u8;
                        if state.state & 0xC != 0 {
                            state.state &= !0x3;
                        }
                        state.sr_bits = 0;
                        state.address = (state.sr & 0x7F) as u8;
                    }
                }
                GBMBC7_STATE_DO => {
                    value = field_set_do(value, (state.sr >> 15) as u8);
                    state.sr <<= 1;
                    state.sr_bits -= 1;
                    if state.sr_bits == 0 {
                        state.state = GBMBC7_STATE_IDLE;
                    }
                }
                _ => {}
            }
            match state.state {
                GBMBC7_STATE_EEPROM_EWEN => {
                    state.writable = true;
                    state.state = GBMBC7_STATE_IDLE;
                }
                GBMBC7_STATE_EEPROM_EWDS => {
                    state.writable = false;
                    state.state = GBMBC7_STATE_IDLE;
                }
                GBMBC7_STATE_EEPROM_WRITE => {
                    if state.sr_bits == 16 {
                        if state.writable {
                            let index = state.address as usize * 2;
                            sram_set(host, 0, index, (state.sr >> 8) as u8);
                            sram_set(host, 0, index + 1, state.sr as u8);
                        }
                        state.state = GBMBC7_STATE_IDLE;
                    }
                }
                GBMBC7_STATE_EEPROM_ERASE => {
                    if state.writable {
                        let index = state.address as usize * 2;
                        sram_set(host, 0, index, 0xFF);
                        sram_set(host, 0, index + 1, 0xFF);
                    }
                    state.state = GBMBC7_STATE_IDLE;
                }
                GBMBC7_STATE_EEPROM_READ => {
                    state.sr_bits = 16;
                    let index = state.address as usize * 2;
                    state.sr = (sram_at(host, 0, index) as u16) << 8;
                    state.sr |= sram_at(host, 0, index + 1) as u16;
                    state.state = GBMBC7_STATE_DO;
                    value = field_clear_do(value);
                }
                GBMBC7_STATE_EEPROM_WRAL => {
                    if state.sr_bits == 16 {
                        if state.writable {
                            for i in 0..128usize {
                                sram_set(host, 0, i * 2, (state.sr >> 8) as u8);
                                sram_set(host, 0, i * 2 + 1, state.sr as u8);
                            }
                        }
                        state.state = GBMBC7_STATE_IDLE;
                    }
                }
                GBMBC7_STATE_EEPROM_ERAL => {
                    if state.writable {
                        for i in 0..128usize {
                            sram_set(host, 0, i * 2, 0xFF);
                            sram_set(host, 0, i * 2 + 1, 0xFF);
                        }
                    }
                    state.state = GBMBC7_STATE_IDLE;
                }
                _ => {}
            }
        } else if field_is_cs(value) && field_is_clk(old) && !field_is_clk(value) {
            value = field_set_do(value, field_get_do(old));
        }
        state.eeprom = value;
    }

    pub(crate) fn mbc7_read<H: MbcHost>(&mut self, host: &mut H, address: u16) -> u8 {
        let (access, eeprom) = match &self.state {
            MbcState::Mbc7(s) => (s.access, s.eeprom),
            _ => return 0xFF,
        };
        if access != 3 {
            return 0xFF;
        }
        match address & 0xF0 {
            0x20 => {
                if let Some(value) = host.rotation_tilt_x() {
                    let mut x = -value;
                    x >>= 21;
                    x += 0x81D0;
                    return x as u8;
                }
                0xFF
            }
            0x30 => {
                if let Some(value) = host.rotation_tilt_x() {
                    let mut x = -value;
                    x >>= 21;
                    x += 0x81D0;
                    return (x >> 8) as u8;
                }
                7
            }
            0x40 => {
                if let Some(value) = host.rotation_tilt_y() {
                    let mut y = -value;
                    y >>= 21;
                    y += 0x81D0;
                    return y as u8;
                }
                0xFF
            }
            0x50 => {
                if let Some(value) = host.rotation_tilt_y() {
                    let mut y = -value;
                    y >>= 21;
                    y += 0x81D0;
                    return (y >> 8) as u8;
                }
                7
            }
            0x60 => 0,
            0x80 => eeprom,
            _ => 0xFF,
        }
    }

    pub(crate) fn mmm01_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        if !self.ensure_mmm01().locked {
            match address >> 13 {
                0x0 => {
                    self.ensure_mmm01().locked = true;
                    let bank = self.ensure_mmm01().current_bank0;
                    self.switch_bank0(host, bank);
                }
                0x1 => {
                    let state = self.ensure_mmm01();
                    state.current_bank0 &= !0x7F;
                    state.current_bank0 |= (value & 0x7F) as i32;
                }
                0x2 => {
                    let state = self.ensure_mmm01();
                    state.current_bank0 &= !0x180;
                    state.current_bank0 |= ((value & 0x30) as i32) << 3;
                }
                _ => {}
            }
            return;
        }
        match address >> 13 {
            0x0 => match value {
                0xA => {
                    self.sram_access = true;
                    let current = self.sram_current_bank;
                    self.switch_sram_bank(host, current);
                }
                _ => self.sram_access = false,
            },
            0x1 => {
                let bank = value as i32 + self.ensure_mmm01().current_bank0;
                self.switch_bank(host, bank);
            }
            0x2 => self.switch_sram_bank(host, value as i32),
            _ => {}
        }
    }

    pub(crate) fn huc1_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let bank = (value & 0x3F) as i32;
        match address >> 13 {
            0x0 => match value {
                0xE => self.sram_access = false,
                _ => {
                    self.sram_access = true;
                    let current = self.sram_current_bank;
                    self.switch_sram_bank(host, current);
                }
            },
            0x1 => self.switch_bank(host, bank),
            0x2 => self.switch_sram_bank(host, value as i32),
            _ => {}
        }
    }

    pub(crate) fn m161_write<H: MbcHost>(&mut self, host: &mut H, _address: u16, value: u8) {
        let state = self.ensure_m161();
        if state.locked {
            return;
        }
        let bank = (value & 0x7) as i32;
        state.bank = bank as u8;
        state.locked = true;
        self.switch_bank0(host, bank * 2);
        self.switch_bank(host, bank * 2 + 1);
    }
}

impl Mbc {
    /// `GBMBCRTCRead`: restores the MBC3 latched registers from a save-file footer.
    pub fn rtc_save_read(&mut self, data: &[u8]) {
        if data.len() < 44 {
            return;
        }
        for (i, reg) in self.rtc_regs.iter_mut().enumerate() {
            let start = 20 + i * 4;
            *reg = u32::from_le_bytes([
                data[start],
                data[start + 1],
                data[start + 2],
                data[start + 3],
            ]) as u8;
        }
        if data.len() >= 48 {
            let mut unix = [0u8; 8];
            unix.copy_from_slice(&data[40..48]);
            self.rtc_last_latch = u64::from_le_bytes(unix) as i64;
        }
    }

    /// `GBMBCRTCWrite`: serialises the MBC3 RTC into a save-file footer.
    pub fn rtc_save_write<H: MbcHost>(&mut self, host: &mut H, out: &mut [u8]) {
        if out.len() < 48 {
            return;
        }
        let mut regs = self.rtc_regs;
        let mut last = self.rtc_last_latch;
        latch_rtc(host, &mut regs, &mut last);
        for i in 0..5 {
            out[i * 4..i * 4 + 4].copy_from_slice(&(regs[i] as u32).to_le_bytes());
            out[20 + i * 4..24 + i * 4].copy_from_slice(&(self.rtc_regs[i] as u32).to_le_bytes());
        }
        // The C code stores `gb->memory.rtcLastLatch` (not the latched copy).
        out[40..48].copy_from_slice(&(self.rtc_last_latch as u64).to_le_bytes());
    }
}
