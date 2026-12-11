//! TAMA5 mapper and its TAMA6 RTC.

use crate::{
    GBTAMA5_ACTIVE, GBTAMA5_ADDR_HI, GBTAMA5_ADDR_LO, GBTAMA5_BANK_HI, GBTAMA5_BANK_LO,
    GBTAMA5_MAX, GBTAMA5_READ_HI, GBTAMA5_READ_LO, GBTAMA5_WRITE_HI, GBTAMA5_WRITE_LO,
    GBTAMA6_DISABLE_ALARM, GBTAMA6_DISABLE_TIMER, GBTAMA6_ENABLE_ALARM, GBTAMA6_ENABLE_TIMER,
    GBTAMA6_HOUR_READ, GBTAMA6_HOUR_WRITE, GBTAMA6_MINUTE_READ, GBTAMA6_MINUTE_WRITE,
    GBTAMA6_RTC_MAX, GBTAMA6_RTC_PA0_DAY_1, GBTAMA6_RTC_PA0_DAY_10, GBTAMA6_RTC_PA0_HOUR_1,
    GBTAMA6_RTC_PA0_HOUR_10, GBTAMA6_RTC_PA0_MINUTE_1, GBTAMA6_RTC_PA0_MINUTE_10,
    GBTAMA6_RTC_PA0_MONTH_1, GBTAMA6_RTC_PA0_MONTH_10, GBTAMA6_RTC_PA0_SECOND_1,
    GBTAMA6_RTC_PA0_SECOND_10, GBTAMA6_RTC_PA0_WEEK, GBTAMA6_RTC_PA0_YEAR_1,
    GBTAMA6_RTC_PA0_YEAR_10, GBTAMA6_RTC_PA1_24_HOUR, GBTAMA6_RTC_PA1_LEAP_YEAR, GBTAMA6_RTC_PAGE,
    Mbc, MbcHost, sram_at, sram_set, unix_now,
};

/// `struct GBTAMA5State`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tama5State {
    pub reg: u8,
    pub disabled: bool,
    pub registers: [u8; GBTAMA5_MAX],
    pub rtc_timer_page: [u8; GBTAMA6_RTC_MAX],
    pub rtc_alarm_page: [u8; GBTAMA6_RTC_MAX],
    pub rtc_free_page0: [u8; GBTAMA6_RTC_MAX],
    pub rtc_free_page1: [u8; GBTAMA6_RTC_MAX],
}

impl Default for Tama5State {
    fn default() -> Self {
        Self {
            reg: 0,
            disabled: false,
            registers: [0; GBTAMA5_MAX],
            rtc_timer_page: [0; GBTAMA6_RTC_MAX],
            rtc_alarm_page: [0; GBTAMA6_RTC_MAX],
            rtc_free_page0: [0; GBTAMA6_RTC_MAX],
            rtc_free_page1: [0; GBTAMA6_RTC_MAX],
        }
    }
}

const TAMA6_RTC_MASK: [u8; 32] = [
    0xF, 0x7, 0xF, 0x7, 0xF, 0x3, 0x7, 0xF, 0x3, 0xF, 0x1, 0xF, 0xF, 0x0, 0x0, 0x0, 0x0, 0x0, 0xF,
    0x7, 0xF, 0x3, 0x7, 0xF, 0x3, 0x0, 0x1, 0x3, 0x0, 0x0, 0x0, 0x0,
];

const DAYS_TO_MONTH: [i32; 13] = [
    0,
    0,
    31,
    31 + 28,
    31 + 28 + 31,
    31 + 28 + 31 + 30,
    31 + 28 + 31 + 30 + 31,
    31 + 28 + 31 + 30 + 31 + 30,
    31 + 28 + 31 + 30 + 31 + 30 + 31,
    31 + 28 + 31 + 30 + 31 + 30 + 31 + 31,
    31 + 28 + 31 + 30 + 31 + 30 + 31 + 31 + 30,
    31 + 28 + 31 + 30 + 31 + 30 + 31 + 31 + 30 + 31,
    31 + 28 + 31 + 30 + 31 + 30 + 31 + 31 + 30 + 31 + 30,
];

fn tama6_dmy_to_day_of_year(day: i32, month: i32, year: i32) -> i32 {
    if !(1..=12).contains(&month) {
        return -1;
    }
    let mut day = day + DAYS_TO_MONTH[month as usize];
    if month > 2 && (year & 3) == 0 {
        day += 1;
    }
    day
}

fn tama6_day_of_year_to_month(day: i32, year: i32) -> i32 {
    let mut day = day;
    for month in 1..12 {
        if day <= DAYS_TO_MONTH[month as usize + 1] {
            return month;
        }
        if month == 2 && (year & 3) == 0 {
            if day == 60 {
                return 2;
            }
            day -= 1;
        }
    }
    12
}

fn tama6_day_of_year_to_day_of_month(day: i32, year: i32) -> i32 {
    let mut day = day;
    for month in 1..12 {
        if day <= DAYS_TO_MONTH[month as usize + 1] {
            return day - DAYS_TO_MONTH[month as usize];
        }
        if month == 2 && (year & 3) == 0 {
            if day == 60 {
                return 29;
            }
            day -= 1;
        }
    }
    day - DAYS_TO_MONTH[12]
}

fn latch_tama6_rtc<H: MbcHost>(host: &mut H, state: &mut Tama5State, rtc_last_latch: &mut i64) {
    let mut t = host.rtc_unix_time().unwrap_or_else(unix_now);
    let current_latch = t;
    t -= *rtc_last_latch;
    *rtc_last_latch = current_latch;
    if t == 0 || state.disabled {
        return;
    }

    let is24hour = state.rtc_alarm_page[GBTAMA6_RTC_PA1_24_HOUR] != 0;
    let regs = &mut state.rtc_timer_page;

    let mut diff = regs[GBTAMA6_RTC_PA0_SECOND_1] as i64
        + regs[GBTAMA6_RTC_PA0_SECOND_10] as i64 * 10
        + t % 60;
    if diff < 0 {
        diff += 60;
        t -= 60;
    }
    regs[GBTAMA6_RTC_PA0_SECOND_1] = (diff % 10) as u8;
    regs[GBTAMA6_RTC_PA0_SECOND_10] = ((diff % 60) / 10) as u8;
    t /= 60;
    t += diff / 60;

    diff = regs[GBTAMA6_RTC_PA0_MINUTE_1] as i64
        + regs[GBTAMA6_RTC_PA0_MINUTE_10] as i64 * 10
        + t % 60;
    if diff < 0 {
        diff += 60;
        t -= 60;
    }
    regs[GBTAMA6_RTC_PA0_MINUTE_1] = (diff % 10) as u8;
    regs[GBTAMA6_RTC_PA0_MINUTE_10] = ((diff % 60) / 10) as u8;
    t /= 60;
    t += diff / 60;

    diff = regs[GBTAMA6_RTC_PA0_HOUR_1] as i64;
    if is24hour {
        diff += regs[GBTAMA6_RTC_PA0_HOUR_10] as i64 * 10;
    } else {
        let hour10 = regs[GBTAMA6_RTC_PA0_HOUR_10] as i64;
        diff += (hour10 & 1) * 10;
        diff += (hour10 & 2) * 12;
    }
    diff += t % 24;
    if diff < 0 {
        diff += 24;
        t -= 24;
    }
    if is24hour {
        regs[GBTAMA6_RTC_PA0_HOUR_1] = ((diff % 24) % 10) as u8;
        regs[GBTAMA6_RTC_PA0_HOUR_10] = ((diff % 24) / 10) as u8;
    } else {
        regs[GBTAMA6_RTC_PA0_HOUR_1] = ((diff % 12) % 10) as u8;
        regs[GBTAMA6_RTC_PA0_HOUR_10] = ((diff % 12) / 10 + (diff / 12) * 2) as u8;
    }
    t /= 24;
    t += diff / 24;

    let day = regs[GBTAMA6_RTC_PA0_DAY_1] as i32 + regs[GBTAMA6_RTC_PA0_DAY_10] as i32 * 10;
    let month = regs[GBTAMA6_RTC_PA0_MONTH_1] as i32 + regs[GBTAMA6_RTC_PA0_MONTH_10] as i32 * 10;
    let mut year = regs[GBTAMA6_RTC_PA0_YEAR_1] as i32 + regs[GBTAMA6_RTC_PA0_YEAR_10] as i32 * 10;
    let mut leap_year = state.rtc_alarm_page[GBTAMA6_RTC_PA1_LEAP_YEAR] as i32;
    let day_of_week = regs[GBTAMA6_RTC_PA0_WEEK] as i64;
    let mut diff = tama6_dmy_to_day_of_year(day, month, leap_year) as i64 + t;
    while diff <= 0 {
        if leap_year & 3 != 0 {
            diff += 365;
        } else {
            diff += 366;
        }
        year -= 1;
        leap_year -= 1;
    }
    while diff > if leap_year & 3 != 0 { 365 } else { 366 } {
        if year % 4 != 0 {
            diff -= 365;
        } else {
            diff -= 366;
        }
        year += 1;
        leap_year += 1;
    }
    let day_of_week = (day_of_week + diff) % 7;
    year %= 100;
    leap_year &= 3;

    let day = tama6_day_of_year_to_day_of_month(diff as i32, leap_year);
    let month = tama6_day_of_year_to_month(diff as i32, leap_year);

    regs[GBTAMA6_RTC_PA0_WEEK] = day_of_week as u8;
    state.rtc_alarm_page[GBTAMA6_RTC_PA1_LEAP_YEAR] = leap_year as u8;

    regs[GBTAMA6_RTC_PA0_DAY_1] = (day % 10) as u8;
    regs[GBTAMA6_RTC_PA0_DAY_10] = (day / 10) as u8;

    regs[GBTAMA6_RTC_PA0_MONTH_1] = (month % 10) as u8;
    regs[GBTAMA6_RTC_PA0_MONTH_10] = (month / 10) as u8;

    regs[GBTAMA6_RTC_PA0_YEAR_1] = (year % 10) as u8;
    regs[GBTAMA6_RTC_PA0_YEAR_10] = (year / 10) as u8;
}

impl Mbc {
    pub(crate) fn tama5_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        if address >> 13 != 0x5 {
            return;
        }
        if address & 1 != 0 {
            self.ensure_tama5().reg = value;
            return;
        }
        let value = value & 0xF;
        let reg = self.ensure_tama5().reg as usize;
        if reg >= GBTAMA5_MAX {
            return;
        }
        let regs = {
            let state = self.ensure_tama5();
            state.registers[reg] = value;
            state.registers
        };
        let addr5 = (((regs[GBTAMA5_ADDR_HI] as u16) << 4) & 0x10) | regs[GBTAMA5_ADDR_LO] as u16;
        let out = (regs[GBTAMA5_WRITE_HI] << 4) | regs[GBTAMA5_WRITE_LO];
        match reg {
            GBTAMA5_BANK_LO | GBTAMA5_BANK_HI => {
                let bank = (regs[GBTAMA5_BANK_LO] | (regs[GBTAMA5_BANK_HI] << 4)) as i32;
                self.switch_bank(host, bank);
            }
            GBTAMA5_WRITE_LO | GBTAMA5_WRITE_HI | GBTAMA5_ADDR_HI => {}
            GBTAMA5_ADDR_LO => match regs[GBTAMA5_ADDR_HI] >> 1 {
                0x0 => {
                    sram_set(host, 0, addr5 as usize, out);
                }
                0x1 => {}
                0x2 => match addr5 as u8 {
                    GBTAMA6_DISABLE_TIMER => {
                        let state = self.ensure_tama5();
                        state.disabled = true;
                        state.rtc_timer_page[GBTAMA6_RTC_PAGE] &= 0x7;
                        state.rtc_alarm_page[GBTAMA6_RTC_PAGE] &= 0x7;
                        state.rtc_free_page0[GBTAMA6_RTC_PAGE] &= 0x7;
                        state.rtc_free_page1[GBTAMA6_RTC_PAGE] &= 0x7;
                    }
                    GBTAMA6_ENABLE_TIMER => {
                        let state = self.ensure_tama5();
                        state.disabled = false;
                        state.rtc_timer_page[GBTAMA6_RTC_PA0_SECOND_1] = 0;
                        state.rtc_timer_page[GBTAMA6_RTC_PA0_SECOND_10] = 0;
                        state.rtc_timer_page[GBTAMA6_RTC_PAGE] |= 0x8;
                        state.rtc_alarm_page[GBTAMA6_RTC_PAGE] |= 0x8;
                        state.rtc_free_page0[GBTAMA6_RTC_PAGE] |= 0x8;
                        state.rtc_free_page1[GBTAMA6_RTC_PAGE] |= 0x8;
                    }
                    GBTAMA6_MINUTE_WRITE => {
                        let state = self.ensure_tama5();
                        state.rtc_timer_page[GBTAMA6_RTC_PA0_MINUTE_1] = out & 0xF;
                        state.rtc_timer_page[GBTAMA6_RTC_PA0_MINUTE_10] = out >> 4;
                    }
                    GBTAMA6_HOUR_WRITE => {
                        let state = self.ensure_tama5();
                        state.rtc_timer_page[GBTAMA6_RTC_PA0_HOUR_1] = out & 0xF;
                        state.rtc_timer_page[GBTAMA6_RTC_PA0_HOUR_10] = out >> 4;
                    }
                    GBTAMA6_DISABLE_ALARM => {
                        let state = self.ensure_tama5();
                        state.rtc_timer_page[GBTAMA6_RTC_PAGE] &= 0xB;
                        state.rtc_alarm_page[GBTAMA6_RTC_PAGE] &= 0xB;
                        state.rtc_free_page0[GBTAMA6_RTC_PAGE] &= 0xB;
                        state.rtc_free_page1[GBTAMA6_RTC_PAGE] &= 0xB;
                    }
                    GBTAMA6_ENABLE_ALARM => {
                        let state = self.ensure_tama5();
                        state.rtc_timer_page[GBTAMA6_RTC_PAGE] |= 0x4;
                        state.rtc_alarm_page[GBTAMA6_RTC_PAGE] |= 0x4;
                        state.rtc_free_page0[GBTAMA6_RTC_PAGE] |= 0x4;
                        state.rtc_free_page1[GBTAMA6_RTC_PAGE] |= 0x4;
                    }
                    _ => {}
                },
                0x4 => {
                    let address = regs[GBTAMA5_WRITE_LO] as usize;
                    if address >= GBTAMA6_RTC_PAGE {
                        return;
                    }
                    let out = regs[GBTAMA5_WRITE_HI];
                    let state = self.ensure_tama5();
                    match regs[GBTAMA5_ADDR_LO] {
                        0 => {
                            state.rtc_timer_page[address] = out & TAMA6_RTC_MASK[address];
                        }
                        2 => {
                            state.rtc_alarm_page[address] = out & TAMA6_RTC_MASK[address | 0x10];
                        }
                        4 => state.rtc_free_page0[address] = out,
                        6 => state.rtc_free_page1[address] = out,
                        _ => {}
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    pub(crate) fn tama5_read<H: MbcHost>(&mut self, host: &mut H, address: u16) -> u8 {
        if address & 1 != 0 {
            return 0xFF;
        }
        let mut value = 0xF0u8;
        let (reg, regs) = {
            let state = self.ensure_tama5();
            (state.reg, state.registers)
        };
        let addr5 = (((regs[GBTAMA5_ADDR_HI] as u16) << 4) & 0x10) | regs[GBTAMA5_ADDR_LO] as u16;
        match reg {
            GBTAMA5_ACTIVE => return 0xF1,
            GBTAMA5_READ_LO | GBTAMA5_READ_HI => match regs[GBTAMA5_ADDR_HI] >> 1 {
                0x1 => value = sram_at(host, 0, addr5 as usize),
                0x2 => {
                    let mut last = self.rtc_last_latch;
                    {
                        let state = self.ensure_tama5();
                        latch_tama6_rtc(host, state, &mut last);
                    }
                    self.rtc_last_latch = last;
                    let state = self.ensure_tama5();
                    value = match addr5 as u8 {
                        GBTAMA6_MINUTE_READ => {
                            (state.rtc_timer_page[GBTAMA6_RTC_PA0_MINUTE_10] << 4)
                                | state.rtc_timer_page[GBTAMA6_RTC_PA0_MINUTE_1]
                        }
                        GBTAMA6_HOUR_READ => {
                            (state.rtc_timer_page[GBTAMA6_RTC_PA0_HOUR_10] << 4)
                                | state.rtc_timer_page[GBTAMA6_RTC_PA0_HOUR_1]
                        }
                        _ => addr5 as u8,
                    };
                }
                0x4 => {
                    if reg == GBTAMA5_READ_HI {
                        // The C code logs and breaks out of the inner switch.
                    } else {
                        let mut last = self.rtc_last_latch;
                        {
                            let state = self.ensure_tama5();
                            latch_tama6_rtc(host, state, &mut last);
                        }
                        self.rtc_last_latch = last;
                        let write_lo = self.ensure_tama5().registers[GBTAMA5_WRITE_LO] as usize;
                        if write_lo > GBTAMA6_RTC_PAGE {
                            value = 0;
                        } else {
                            let state = self.ensure_tama5();
                            value = match regs[GBTAMA5_ADDR_LO] {
                                1 | 3 | 5 | 7 => state.rtc_timer_page[write_lo],
                                _ => value,
                            };
                        }
                    }
                }
                _ => {}
            },
            _ => return 0xF1,
        }
        if reg == GBTAMA5_READ_HI {
            value >>= 4;
        }
        value | 0xF0
    }

    /// `GBMBCTAMA5Read`.
    pub fn tama5_save_read(&mut self, data: &[u8]) {
        if data.len() < 0x28 {
            let state = self.ensure_tama5();
            state.disabled = false;
            return;
        }
        let state = self.ensure_tama5();
        for i in 0..0x8 {
            state.rtc_timer_page[i * 2] = data[i] & 0xF;
            state.rtc_timer_page[i * 2 + 1] = data[i] >> 4;
            state.rtc_alarm_page[i * 2] = data[0x8 + i] & 0xF;
            state.rtc_alarm_page[i * 2 + 1] = data[0x8 + i] >> 4;
            state.rtc_free_page0[i * 2] = data[0x10 + i] & 0xF;
            state.rtc_free_page0[i * 2 + 1] = data[0x10 + i] >> 4;
            state.rtc_free_page1[i * 2] = data[0x18 + i] & 0xF;
            state.rtc_free_page1[i * 2 + 1] = data[0x18 + i] >> 4;
        }
        let mut unix = [0u8; 8];
        unix.copy_from_slice(&data[0x20..0x28]);
        self.rtc_last_latch = u64::from_le_bytes(unix) as i64;

        let state = self.ensure_tama5();
        state.disabled = state.rtc_timer_page[GBTAMA6_RTC_PAGE] & 0x8 == 0;
        state.rtc_timer_page[GBTAMA6_RTC_PAGE] &= 0xC;
        state.rtc_alarm_page[GBTAMA6_RTC_PAGE] &= 0xC;
        state.rtc_alarm_page[GBTAMA6_RTC_PAGE] |= 1;
        state.rtc_free_page0[GBTAMA6_RTC_PAGE] &= 0xC;
        state.rtc_free_page0[GBTAMA6_RTC_PAGE] |= 2;
        state.rtc_free_page1[GBTAMA6_RTC_PAGE] &= 0xC;
        state.rtc_free_page1[GBTAMA6_RTC_PAGE] |= 3;
    }

    /// `GBMBCTAMA5Write`.
    pub fn tama5_save_write(&self, out: &mut [u8]) {
        if out.len() < 0x28 {
            return;
        }
        if let crate::MbcState::Tama5(state) = &self.state {
            for i in 0..0x8 {
                out[i] =
                    (state.rtc_timer_page[i * 2] & 0xF) | (state.rtc_timer_page[i * 2 + 1] << 4);
                out[0x8 + i] =
                    (state.rtc_alarm_page[i * 2] & 0xF) | (state.rtc_alarm_page[i * 2 + 1] << 4);
                out[0x10 + i] =
                    (state.rtc_free_page0[i * 2] & 0xF) | (state.rtc_free_page0[i * 2 + 1] << 4);
                out[0x18 + i] =
                    (state.rtc_free_page1[i * 2] & 0xF) | (state.rtc_free_page1[i * 2 + 1] << 4);
            }
        }
        out[0x20..0x28].copy_from_slice(&(self.rtc_last_latch as u64).to_le_bytes());
    }
}
