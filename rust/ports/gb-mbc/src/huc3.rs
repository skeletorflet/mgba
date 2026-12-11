//! HuC-3 mapper and its RTC.

use crate::{
    GB_SIZE_EXTERNAL_RAM, GBHUC3_CMD_LATCH, GBHUC3_CMD_RO, GBHUC3_CMD_SET_RTC, GBHUC3_CMD_TONE,
    GBHUC3_MODE_COMMIT, GBHUC3_MODE_IN, GBHUC3_MODE_OUT, GBHUC3_MODE_SRAM_RO, GBHUC3_MODE_SRAM_RW,
    GBHUC3_RTC_DAYS_HI, GBHUC3_RTC_DAYS_LO, GBHUC3_RTC_DAYS_MI, GBHUC3_RTC_MINUTES_HI,
    GBHUC3_RTC_MINUTES_LO, GBHUC3_RTC_MINUTES_MI, GBHUC3_SPEAKER_ENABLE, Mbc, MbcHost,
    sram_bank_at, unix_now,
};

/// `struct GBHuC3State`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HuC3State {
    pub index: u8,
    pub value: u8,
    pub mode: u8,
    pub registers: [u8; 256],
}

impl Default for HuC3State {
    fn default() -> Self {
        Self {
            index: 0,
            value: 0,
            mode: 0,
            registers: [0; 256],
        }
    }
}

fn latch_huc3_rtc<H: MbcHost>(host: &mut H, registers: &mut [u8; 256], rtc_last_latch: &mut i64) {
    let mut t = host.rtc_unix_time().unwrap_or_else(unix_now);
    t -= *rtc_last_latch;
    t /= 60;

    if t == 0 {
        return;
    }
    *rtc_last_latch += t * 60;

    let mut minutes = ((registers[GBHUC3_RTC_MINUTES_HI] as i64) << 8)
        | ((registers[GBHUC3_RTC_MINUTES_MI] as i64) << 4)
        | registers[GBHUC3_RTC_MINUTES_LO] as i64;
    minutes += t % 1440;
    t /= 1440;
    if minutes >= 1440 {
        minutes -= 1440;
        t += 1;
    } else if minutes < 0 {
        minutes += 1440;
        t -= 1;
    }
    registers[GBHUC3_RTC_MINUTES_LO] = (minutes & 0xF) as u8;
    registers[GBHUC3_RTC_MINUTES_MI] = ((minutes >> 4) & 0xF) as u8;
    registers[GBHUC3_RTC_MINUTES_HI] = ((minutes >> 8) & 0xF) as u8;

    let mut days = registers[GBHUC3_RTC_DAYS_LO] as i32;
    days |= (registers[GBHUC3_RTC_DAYS_MI] as i32) << 4;
    days |= (registers[GBHUC3_RTC_DAYS_HI] as i32) << 8;
    days = days.wrapping_add(t as i32);

    registers[GBHUC3_RTC_DAYS_LO] = (days & 0xF) as u8;
    registers[GBHUC3_RTC_DAYS_MI] = ((days >> 4) & 0xF) as u8;
    registers[GBHUC3_RTC_DAYS_HI] = ((days >> 8) & 0xF) as u8;
}

fn huc3_commit<H: MbcHost>(host: &mut H, state: &mut HuC3State, rtc_last_latch: &mut i64) {
    match state.value & 0x70 {
        0x10 => {
            if state.index & 0xF8 == 0x10 {
                latch_huc3_rtc(host, &mut state.registers, rtc_last_latch);
            }
            state.value &= 0xF0;
            state.value |= state.registers[state.index as usize] & 0xF;
            if state.value & 0x10 != 0 {
                state.index = state.index.wrapping_add(1);
            }
        }
        0x30 => {
            state.registers[state.index as usize] = state.value & 0xF;
            if state.value & 0x10 != 0 {
                state.index = state.index.wrapping_add(1);
            }
        }
        0x40 => {
            state.index &= 0xF0;
            state.index |= state.value & 0xF;
        }
        0x50 => {
            state.index &= 0x0F;
            state.index |= (state.value & 0xF) << 4;
        }
        0x60 => {
            match state.value & 0xF {
                GBHUC3_CMD_LATCH => {
                    latch_huc3_rtc(host, &mut state.registers, rtc_last_latch);
                    let minutes: [u8; 6] = state.registers
                        [GBHUC3_RTC_MINUTES_LO..GBHUC3_RTC_MINUTES_LO + 6]
                        .try_into()
                        .unwrap();
                    state.registers[..6].copy_from_slice(&minutes);
                }
                GBHUC3_CMD_SET_RTC => {
                    let saved: [u8; 6] = state.registers[..6].try_into().unwrap();
                    state.registers[GBHUC3_RTC_MINUTES_LO..GBHUC3_RTC_MINUTES_LO + 6]
                        .copy_from_slice(&saved);
                }
                GBHUC3_CMD_RO => {}
                GBHUC3_CMD_TONE if state.registers[GBHUC3_SPEAKER_ENABLE] == 1 => host.alarm(),
                GBHUC3_CMD_TONE => {}
                _ => {}
            }
            state.value = 0xE1;
        }
        _ => {}
    }
}

impl Mbc {
    pub(crate) fn huc3_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let bank = (value & 0x7F) as i32;
        match address >> 13 {
            0x0 => {
                match value {
                    0xA => {
                        self.sram_access = true;
                        let current = self.sram_current_bank;
                        self.switch_sram_bank(host, current);
                    }
                    _ => self.sram_access = false,
                }
                self.ensure_huc3().mode = value;
            }
            0x1 => self.switch_bank(host, bank),
            0x2 => self.switch_sram_bank(host, bank),
            0x5 => {
                let mode = self.ensure_huc3().mode;
                match mode {
                    GBHUC3_MODE_IN => {
                        self.ensure_huc3().value = 0x80 | value;
                    }
                    GBHUC3_MODE_COMMIT => {
                        let mut last = self.rtc_last_latch;
                        {
                            let state = self.ensure_huc3();
                            huc3_commit(host, state, &mut last);
                        }
                        self.rtc_last_latch = last;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    pub(crate) fn huc3_read<H: MbcHost>(&self, host: &H, address: u16) -> u8 {
        let state = match &self.state {
            crate::MbcState::HuC3(s) => s,
            _ => return 0xFF,
        };
        match state.mode {
            GBHUC3_MODE_SRAM_RO | GBHUC3_MODE_SRAM_RW => sram_bank_at(
                host,
                self.sram_bank_offset,
                (address as usize) & (GB_SIZE_EXTERNAL_RAM - 1),
            ),
            GBHUC3_MODE_IN | GBHUC3_MODE_OUT => 0x80 | state.value,
            _ => 0xFF,
        }
    }

    /// `GBMBCHuC3Read`: restores the HuC-3 registers from a save-file footer.
    pub fn huc3_save_read(&mut self, data: &[u8]) {
        if data.len() < 0x88 {
            return;
        }
        let state = self.ensure_huc3();
        for (i, byte) in data[..0x80].iter().enumerate() {
            state.registers[i * 2] = *byte & 0xF;
            state.registers[i * 2 + 1] = *byte >> 4;
        }
        let mut unix = [0u8; 8];
        unix.copy_from_slice(&data[0x80..0x88]);
        self.rtc_last_latch = u64::from_le_bytes(unix) as i64;
    }

    /// `GBMBCHuC3Write`: serialises the HuC-3 registers into a save-file footer.
    pub fn huc3_save_write(&self, out: &mut [u8]) {
        if out.len() < 0x88 {
            return;
        }
        if let crate::MbcState::HuC3(state) = &self.state {
            for (i, byte) in out[..0x80].iter_mut().enumerate() {
                *byte = (state.registers[i * 2] & 0xF) | (state.registers[i * 2 + 1] << 4);
            }
        }
        out[0x80..0x88].copy_from_slice(&(self.rtc_last_latch as u64).to_le_bytes());
    }
}
