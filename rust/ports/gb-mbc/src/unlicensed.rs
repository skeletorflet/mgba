//! Unlicensed mappers.

use crate::{
    GB_SACHEN_LOCKED_CGB, GB_SACHEN_LOCKED_DMG, GB_SACHEN_UNLOCKED, GB_SIZE_CART_BANK0,
    GB_SIZE_EXTERNAL_RAM, Mbc, MbcHost, MbcState, MbcType, bank_at_opt, sram_bank_at,
    sram_bank_set,
};

/// `struct GBNTOldState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NtOldState {
    pub swapped: bool,
    pub base_bank: u8,
    pub bank_count: u8,
    pub rumble: bool,
}

/// `struct GBNTNewState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NtNewState {
    pub split_mode: bool,
}

/// `struct GBPKJDState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PkjdState {
    pub reg: [u8; 2],
}

/// `struct GBBBDState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BbdState {
    pub data_swap_mode: i32,
    pub bank_swap_mode: i32,
}

/// `struct GBSachenState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SachenState {
    pub locked: i32,
    pub transition: i32,
    pub mask: u8,
    pub unmasked_bank: u8,
    pub base_bank: u8,
}

/// `struct GBSintaxState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SintaxState {
    pub mode: u8,
    pub xor_values: [u8; 4],
    pub bank_no: u8,
    pub rom_bank_xor: u8,
}

const NT_OLD1_REORDER: [u8; 8] = [0, 2, 1, 4, 3, 5, 6, 7];
const NT_OLD2_REORDER: [u8; 8] = [1, 2, 0, 3, 4, 5, 6, 7];

const BBD_DATA_REORDERING: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 5, 1, 3, 4, 2, 6, 7],
    [0, 4, 2, 3, 1, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 5, 3, 4, 2, 6, 7],
];

const BBD_BANK_REORDERING: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [3, 4, 2, 0, 1, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [1, 2, 3, 4, 0, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
];

const HITEK_DATA_REORDERING: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 6, 5, 3, 4, 1, 2, 7],
    [0, 5, 6, 3, 4, 2, 1, 7],
    [0, 6, 2, 3, 4, 5, 1, 7],
    [0, 6, 1, 3, 4, 5, 2, 7],
    [0, 1, 6, 3, 4, 5, 2, 7],
    [0, 2, 6, 3, 4, 1, 5, 7],
    [0, 6, 2, 3, 4, 1, 5, 7],
];

const HITEK_BANK_REORDERING: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [3, 2, 1, 0, 4, 5, 6, 7],
    [2, 1, 0, 3, 4, 5, 6, 7],
    [1, 0, 3, 2, 4, 5, 6, 7],
    [0, 3, 2, 1, 4, 5, 6, 7],
    [2, 3, 0, 1, 4, 5, 6, 7],
    [3, 0, 1, 2, 4, 5, 6, 7],
    [2, 0, 3, 1, 4, 5, 6, 7],
];

const GGB81_DATA_REORDERING: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 2, 1, 3, 4, 6, 5, 7],
    [0, 6, 5, 3, 4, 2, 1, 7],
    [0, 5, 1, 3, 4, 2, 6, 7],
    [0, 5, 2, 3, 4, 1, 6, 7],
    [0, 2, 6, 3, 4, 5, 1, 7],
    [0, 1, 6, 3, 4, 2, 5, 7],
    [0, 2, 5, 3, 4, 6, 1, 7],
];

const SINTAX_REORDERING: [[u8; 8]; 16] = [
    [2, 1, 4, 3, 6, 5, 0, 7],
    [3, 2, 5, 4, 7, 6, 1, 0],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [4, 5, 2, 3, 0, 1, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [6, 7, 4, 5, 1, 3, 0, 2],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [7, 6, 1, 0, 3, 2, 5, 4],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [5, 4, 7, 6, 1, 0, 3, 2],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [2, 3, 4, 5, 6, 7, 0, 1],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
];

fn reorder_bits(input: u8, reorder: &[u8; 8]) -> u8 {
    let mut newbyte = 0u8;
    for (i, &oldbit) in reorder.iter().enumerate() {
        newbyte += ((input >> oldbit) & 1) << i;
    }
    newbyte
}

fn unscramble_sachen(address: u16) -> u16 {
    let mut unscrambled = address & 0xFFAC;
    unscrambled |= (address & 0x40) >> 6;
    unscrambled |= (address & 0x10) >> 3;
    unscrambled |= (address & 0x02) << 3;
    unscrambled |= (address & 0x01) << 6;
    unscrambled
}

impl Mbc {
    pub(crate) fn wisdom_tree_write<H: MbcHost>(&mut self, host: &mut H, address: u16, _value: u8) {
        let bank = (address & 0x3F) as i32;
        if address >> 14 == 0 {
            self.switch_bank0(host, bank * 2);
            self.switch_bank(host, bank * 2 + 1);
        }
    }

    pub(crate) fn pkjd_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        match address >> 13 {
            0x2 => {
                if value < 8 {
                    self.direct_sram_access = true;
                    self.active_rtc_reg = 0;
                } else if (0xD..=0xF).contains(&value) {
                    self.direct_sram_access = false;
                    self.rtc_access = false;
                    self.active_rtc_reg = (value - 8) as i32;
                }
            }
            0x5 => {
                if !self.sram_access {
                    return;
                }
                match self.active_rtc_reg {
                    0 => {
                        sram_bank_set(
                            host,
                            self.sram_bank_offset,
                            (address as usize) & (GB_SIZE_EXTERNAL_RAM - 1),
                            value,
                        );
                    }
                    5 | 6 => {
                        let index = (self.active_rtc_reg - 5) as usize;
                        let state = self.ensure_pkjd();
                        state.reg[index] = value;
                    }
                    7 => {
                        let state = self.ensure_pkjd();
                        match value {
                            0x11 => state.reg[0] = state.reg[0].wrapping_sub(1),
                            0x12 => state.reg[1] = state.reg[1].wrapping_sub(1),
                            0x41 => state.reg[0] = state.reg[0].wrapping_add(state.reg[1]),
                            0x42 => state.reg[1] = state.reg[1].wrapping_add(state.reg[0]),
                            0x51 => state.reg[0] = state.reg[0].wrapping_add(1),
                            0x52 => state.reg[1] = state.reg[1].wrapping_sub(1),
                            _ => {}
                        }
                    }
                    _ => {}
                }
                return;
            }
            _ => {}
        }
        self.mbc3_write(host, address, value);
    }

    pub(crate) fn pkjd_read<H: MbcHost>(&self, host: &H, address: u16) -> u8 {
        if !self.sram_access {
            return 0xFF;
        }
        match self.active_rtc_reg {
            0 => sram_bank_at(
                host,
                self.sram_bank_offset,
                (address as usize) & (GB_SIZE_EXTERNAL_RAM - 1),
            ),
            5 | 6 => match &self.state {
                MbcState::Pkjd(state) => state.reg[(self.active_rtc_reg - 5) as usize],
                _ => 0,
            },
            _ => 0,
        }
    }

    fn nt_old_multicart<H: MbcHost>(
        &mut self,
        host: &mut H,
        address: u16,
        value: u8,
        reorder: &[u8; 8],
    ) {
        match address & 3 {
            0 => {}
            1 => {
                let value = value & 0x3F;
                let state = self.ensure_nt_old();
                state.base_bank = value.wrapping_mul(2);
                let base = state.base_bank as i32;
                if base != 0 {
                    self.switch_bank0(host, base);
                    self.switch_bank(host, base + 1);
                }
            }
            2 => {
                if value & 0xF0 == 0xE0 {
                    host.force_sram_size(0x2000);
                }
                let bank_count = match value & 0xF {
                    0x00 => 32,
                    0x08 => 16,
                    0xC => 8,
                    0xE => 4,
                    0xF => 2,
                    _ => 32,
                };
                self.ensure_nt_old().bank_count = bank_count;
            }
            3 => {
                let swapped = value & 0x10 != 0;
                let state = self.ensure_nt_old();
                state.swapped = swapped;
                let mut bank = self.current_bank;
                if swapped {
                    bank = reorder_bits((bank & 0xFF) as u8, reorder) as i32;
                }
                self.switch_bank(host, bank);
            }
            _ => {}
        }
    }

    pub(crate) fn nt_old1_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        match address >> 12 {
            0x0 | 0x1 => self.mbc3_write(host, address, value),
            0x2 | 0x3 => {
                let mut bank = value & 0x1F;
                if bank == 0 {
                    bank = 1;
                }
                let state = self.ensure_nt_old();
                if state.swapped {
                    bank = reorder_bits(bank, &NT_OLD1_REORDER);
                }
                let bank_count = state.bank_count as i32;
                let base_bank = state.base_bank as i32;
                if bank_count != 0 {
                    bank &= (bank_count - 1) as u8;
                }
                self.switch_bank(host, bank as i32 + base_bank);
            }
            0x5 => {
                self.nt_old_multicart(host, address, value, &NT_OLD1_REORDER);
            }
            _ => {}
        }
    }

    pub(crate) fn nt_old2_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        match address >> 12 {
            0x0 | 0x1 => self.mbc3_write(host, address, value),
            0x2 | 0x3 => {
                let mut bank = value;
                if bank == 0 {
                    bank = 1;
                }
                let state = self.ensure_nt_old();
                if state.swapped {
                    bank = reorder_bits(bank, &NT_OLD2_REORDER);
                }
                let bank_count = state.bank_count as i32;
                let base_bank = state.base_bank as i32;
                if bank_count != 0 {
                    bank &= (bank_count - 1) as u8;
                }
                self.switch_bank(host, bank as i32 + base_bank);
            }
            0x5 => {
                self.nt_old_multicart(host, address, value, &NT_OLD2_REORDER);
                self.nt_old_rumble(host, address, value);
            }
            0x4 => self.nt_old_rumble(host, address, value),
            _ => {}
        }
    }

    fn nt_old_rumble<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        if address == 0x5001 {
            self.ensure_nt_old().rumble = value & 0x80 != 0;
        }
        let state = *self.ensure_nt_old();
        if state.rumble && host.has_rumble() {
            let current_time = host.current_time();
            let enable = if state.swapped {
                value & 0x08 != 0
            } else {
                value & 0x02 != 0
            };
            host.set_rumble(enable, current_time.wrapping_sub(self.last_rumble) as u32);
            self.last_rumble = current_time;
        }
    }

    pub(crate) fn nt_new_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        if address >> 8 == 0x14 {
            self.ensure_nt_new().split_mode = true;
            return;
        }
        if self.ensure_nt_new().split_mode {
            let mut bank = value as i32;
            if bank < 2 {
                bank = 2;
            }
            match address >> 10 {
                8 => {
                    self.switch_half_bank(host, 0, bank);
                    return;
                }
                9 => {
                    self.switch_half_bank(host, 1, bank);
                    return;
                }
                _ => {}
            }
        }
        self.mbc5_write(host, address, value);
    }

    pub(crate) fn bbd_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let mut value = value;
        match address & 0xF0FF {
            0x2000 => {
                let mode = self.ensure_bbd().bank_swap_mode.clamp(0, 7) as usize;
                value = reorder_bits(value, &BBD_BANK_REORDERING[mode]);
            }
            0x2001 => self.ensure_bbd().data_swap_mode = (value & 0x07) as i32,
            0x2080 => self.ensure_bbd().bank_swap_mode = (value & 0x07) as i32,
            _ => {}
        }
        self.mbc5_write(host, address, value);
    }

    pub(crate) fn bbd_read<H: MbcHost>(&self, host: &H, address: u16) -> u8 {
        let byte = bank_at_opt(
            host,
            self.rom_bank_offset,
            self.rom_bank_in_sram,
            (address as usize) & (GB_SIZE_CART_BANK0 - 1),
        );
        if address >> 14 == 1 {
            let mode = match &self.state {
                MbcState::Bbd(s) => s.data_swap_mode.clamp(0, 7) as usize,
                _ => 0,
            };
            reorder_bits(byte, &BBD_DATA_REORDERING[mode])
        } else {
            byte
        }
    }

    pub(crate) fn hitek_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let mut value = value;
        match address & 0xF0FF {
            0x2000 => {
                let mode = self.ensure_bbd().bank_swap_mode.clamp(0, 7) as usize;
                value = reorder_bits(value, &HITEK_BANK_REORDERING[mode]);
            }
            0x2001 => self.ensure_bbd().data_swap_mode = (value & 0x07) as i32,
            0x2080 => self.ensure_bbd().bank_swap_mode = (value & 0x07) as i32,
            0x0300 => return,
            _ => {}
        }
        self.mbc5_write(host, address, value);
    }

    pub(crate) fn hitek_read<H: MbcHost>(&self, host: &H, address: u16) -> u8 {
        let byte = bank_at_opt(
            host,
            self.rom_bank_offset,
            self.rom_bank_in_sram,
            (address as usize) & (GB_SIZE_CART_BANK0 - 1),
        );
        if address >> 14 == 1 {
            let mode = match &self.state {
                MbcState::Bbd(s) => s.data_swap_mode.clamp(0, 7) as usize,
                _ => 0,
            };
            reorder_bits(byte, &HITEK_DATA_REORDERING[mode])
        } else {
            byte
        }
    }

    pub(crate) fn ggb81_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        if address & 0xF0FF == 0x2001 {
            self.ensure_bbd().data_swap_mode = (value & 0x07) as i32;
        }
        self.mbc5_write(host, address, value);
    }

    pub(crate) fn ggb81_read<H: MbcHost>(&self, host: &H, address: u16) -> u8 {
        let byte = bank_at_opt(
            host,
            self.rom_bank_offset,
            self.rom_bank_in_sram,
            (address as usize) & (GB_SIZE_CART_BANK0 - 1),
        );
        if address >> 14 == 1 {
            let mode = match &self.state {
                MbcState::Bbd(s) => s.data_swap_mode.clamp(0, 7) as usize,
                _ => 0,
            };
            reorder_bits(byte, &GGB81_DATA_REORDERING[mode])
        } else {
            byte
        }
    }

    pub(crate) fn li_cheng_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        if address > 0x2100 && address < 0x3000 {
            return;
        }
        self.mbc5_write(host, address, value);
    }

    pub(crate) fn sachen_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let mut bank = value;
        match address >> 13 {
            0 => {
                let state = self.ensure_sachen();
                if state.unmasked_bank & 0x30 == 0x30 {
                    state.base_bank = bank;
                    let base = state.base_bank & state.mask;
                    self.switch_bank0(host, base as i32);
                }
            }
            1 => {
                let state = self.ensure_sachen();
                if bank == 0 {
                    bank = 1;
                }
                state.unmasked_bank = bank;
                bank = (bank & !state.mask) | (state.base_bank & state.mask);
                self.switch_bank(host, bank as i32);
            }
            2 => {
                let state = self.ensure_sachen();
                if state.unmasked_bank & 0x30 == 0x30 {
                    state.mask = value;
                    let mask = state.mask;
                    let bank = (state.unmasked_bank & !mask) | (state.base_bank & mask);
                    let base = state.base_bank & mask;
                    self.switch_bank(host, bank as i32);
                    self.switch_bank0(host, base as i32);
                }
            }
            6 => {
                let is_mmc2 = self.mbc_type == MbcType::UnlSachenMmc2;
                let state = self.ensure_sachen();
                if is_mmc2 && state.locked == GB_SACHEN_LOCKED_DMG {
                    state.locked = GB_SACHEN_LOCKED_CGB;
                    state.transition = 0;
                }
            }
            _ => {}
        }
    }

    pub(crate) fn sachen_mmc1_read<H: MbcHost>(&mut self, host: &H, address: u16) -> u8 {
        let mut address = address;
        {
            let state = self.ensure_sachen();
            if state.locked != GB_SACHEN_UNLOCKED && (address & 0xFF00) == 0x100 {
                state.transition += 1;
                if state.transition == 0x31 {
                    state.locked = GB_SACHEN_UNLOCKED;
                } else {
                    address |= 0x80;
                }
            }
        }
        if (address & 0xFF00) == 0x0100 {
            address = unscramble_sachen(address);
        }
        if address < 0x4000 {
            bank_at_opt(host, self.rom_bank0_offset, false, address as usize)
        } else if address < 0x8000 {
            bank_at_opt(
                host,
                self.rom_bank_offset,
                self.rom_bank_in_sram,
                (address as usize) & (GB_SIZE_CART_BANK0 - 1),
            )
        } else {
            0xFF
        }
    }

    pub(crate) fn sachen_mmc2_read<H: MbcHost>(&mut self, host: &H, address: u16) -> u8 {
        let mut address = address;
        {
            let state = self.ensure_sachen();
            if address >= 0xC000 && state.locked == GB_SACHEN_LOCKED_DMG {
                state.transition = 0;
                state.locked = GB_SACHEN_LOCKED_CGB;
            }
            if state.locked != GB_SACHEN_UNLOCKED && (address & 0x8700) == 0x0100 {
                state.transition += 1;
                if state.transition == 0x31 {
                    state.locked += 1;
                    state.transition = 0;
                }
            }
            if (address & 0xFF00) == 0x0100 {
                if state.locked == GB_SACHEN_LOCKED_CGB {
                    address |= 0x80;
                }
                address = unscramble_sachen(address);
            }
        }
        if address < 0x4000 {
            bank_at_opt(host, self.rom_bank0_offset, false, address as usize)
        } else if address < 0x8000 {
            bank_at_opt(
                host,
                self.rom_bank_offset,
                self.rom_bank_in_sram,
                (address as usize) & (GB_SIZE_CART_BANK0 - 1),
            )
        } else {
            0xFF
        }
    }

    pub(crate) fn sintax_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        let mut value = value;
        if (0x2000..0x3000).contains(&address) {
            let state = self.ensure_sintax();
            state.bank_no = value;
            let mode = state.mode as usize;
            value = reorder_bits(value, &SINTAX_REORDERING[mode]);
            let state = self.ensure_sintax();
            state.rom_bank_xor = state.xor_values[(state.bank_no & 0x3) as usize];
        }
        if address & 0xF0F0 == 0x5010 {
            let mode = value & 0xF;
            self.ensure_sintax().mode = mode;
            let bank_no = self.ensure_sintax().bank_no;
            self.sintax_write(host, 0x2000, bank_no);
            return;
        }
        if (0x7000..0x8000).contains(&address) {
            let xor_no = (address & 0x00F0) >> 4;
            let state = self.ensure_sintax();
            match xor_no {
                2 => state.xor_values[0] = value,
                3 => state.xor_values[1] = value,
                4 => state.xor_values[2] = value,
                5 => state.xor_values[3] = value,
                _ => {}
            }
            let state = self.ensure_sintax();
            state.rom_bank_xor = state.xor_values[(state.bank_no & 0x3) as usize];
        }
        self.mbc5_write(host, address, value);
    }

    pub(crate) fn sintax_read<H: MbcHost>(&self, host: &H, address: u16) -> u8 {
        let xor = match &self.state {
            MbcState::Sintax(state) => state.rom_bank_xor,
            _ => 0,
        };
        match address >> 13 {
            0x2 | 0x3 => {
                bank_at_opt(
                    host,
                    self.rom_bank_offset,
                    self.rom_bank_in_sram,
                    (address as usize) & (GB_SIZE_CART_BANK0 - 1),
                ) ^ xor
            }
            0x5 if self.sram_access && !host.sram().is_empty() => sram_bank_at(
                host,
                self.sram_bank_offset,
                (address as usize) & (GB_SIZE_EXTERNAL_RAM - 1),
            ),
            0x5 => 0xFF,
            _ => 0xFF,
        }
    }
}
