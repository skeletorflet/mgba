//! Regression test: a GBA RTC enabled through the core's override path can be read through the
//! cartridge GPIO window after `init_rtc`.
//!
//! The test builds a minimal cartridge, loads it, enables the RTC, shifts the `RTC_TIME` and
//! `RTC_DATETIME` read commands through the bus at `0x080000C4` and decodes the clocked-out BCD
//! bytes. No oracle is involved: this is the end-to-end path a game uses.

use std::time::{SystemTime, UNIX_EPOCH};

use gba_cart_hardware::LocalTime;
use gba_core::GbaSystem;
use gba_core::vfs::MemoryFile;
use gba_overrides::Gba;

const GPIO_BASE: u32 = 0x0800_0000;
const GPIO_DATA: u32 = GPIO_BASE + 0xC4;
const GPIO_DIRECTION: u32 = GPIO_BASE + 0xC6;
const GPIO_CONTROL: u32 = GPIO_BASE + 0xC8;

const RTC_TIME_READ: u8 = 0x06 | (6 << 4) | 0x80;
const RTC_DATETIME_READ: u8 = 0x06 | (2 << 4) | 0x80;

fn write_gpio(system: &mut GbaSystem, address: u32, value: u16) {
    system.memory_mut().store16(address, value, None);
}

fn shift_byte(system: &mut GbaSystem, byte: u8) {
    for bit in 0..8 {
        let sio = u16::from((byte >> bit) & 1) << 1;
        write_gpio(system, GPIO_DATA, 4 | sio);
        write_gpio(system, GPIO_DATA, 4 | sio | 1);
    }
}

fn send_command(system: &mut GbaSystem, command: u8) {
    // CS falling aborts any transfer; CS rising starts the command shift.
    write_gpio(system, GPIO_DATA, 0);
    write_gpio(system, GPIO_DATA, 4);
    shift_byte(system, command);
}

fn read_rtc(system: &mut GbaSystem, count: usize) -> Vec<u8> {
    // The cartridge drives SIO, so bit 1 becomes an input; SCK and CS stay outputs.
    write_gpio(system, GPIO_DIRECTION, 0x5);
    let mut bytes = Vec::with_capacity(count);
    for _ in 0..count {
        let mut byte = 0u8;
        for bit in 0..8 {
            write_gpio(system, GPIO_DATA, 4 | 1);
            write_gpio(system, GPIO_DATA, 4);
            let pins = system.memory_mut().load16(GPIO_DATA, None) as u16;
            byte |= (((pins >> 1) & 1) as u8) << bit;
        }
        bytes.push(byte);
    }
    write_gpio(system, GPIO_DIRECTION, 0x7);
    bytes
}

fn unbcd(value: u8) -> i32 {
    i32::from(value >> 4) * 10 + i32::from(value & 0xF)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

fn seconds_from_bcd(bytes: &[u8]) -> i64 {
    let time = LocalTime {
        year: 100 + unbcd(bytes[0]),
        month: unbcd(bytes[1]) - 1,
        day: unbcd(bytes[2]),
        hour: unbcd(bytes[4]),
        minute: unbcd(bytes[5]),
        second: unbcd(bytes[6]),
        weekday: 0,
    };
    gba_cart_hardware::unix_from_local_time(time)
}

#[test]
fn rtc_time_is_readable_through_the_core() {
    let mut rom = vec![0u8; 0x1000];
    // A plausible header so the cartridge is recognisable.
    rom[0..4].copy_from_slice(&0xEA00_0002u32.to_le_bytes());
    let mut system = GbaSystem::new();
    assert!(system.load_rom(&mut MemoryFile::new(rom)));

    // `GBAOverrideApply` for an RTC cartridge: `GBAHardwareInitRTC` then `GBASavedataRTCRead`.
    Gba::init_rtc(system.host_mut());
    assert_ne!(system.host().cart_hw.devices & 1, 0);

    write_gpio(&mut system, GPIO_DATA, 0);
    write_gpio(&mut system, GPIO_DIRECTION, 0xF);
    write_gpio(&mut system, GPIO_CONTROL, 1);

    let before = unix_now();
    send_command(&mut system, RTC_TIME_READ);
    let time = read_rtc(&mut system, 3);
    let after = unix_now();

    // RTC_TIME carries hour/minute/second only.
    let hour = unbcd(time[0]);
    let minute = unbcd(time[1]);
    let second = unbcd(time[2]);
    assert!((0..24).contains(&hour), "hour {hour} from {time:?}");
    assert!((0..60).contains(&minute), "minute {minute}");
    assert!((0..60).contains(&second), "second {second}");

    // Read the full date/time and check it is the host clock (24-hour mode is the RTC default).
    send_command(&mut system, RTC_DATETIME_READ);
    let date = read_rtc(&mut system, 7);
    let decoded = seconds_from_bcd(&date);
    let now = unix_now();
    assert!(
        (decoded - now).abs() <= 5 || (decoded - before).abs() <= 5 || (decoded - after).abs() <= 5,
        "RTC {date:?} decoded to {decoded}, host clock was {now}"
    );

    // The control register reads back the 24-hour flag `GBAHardwareInitRTC` sets.
    send_command(&mut system, 0x06 | (4 << 4) | 0x80);
    let control = read_rtc(&mut system, 1);
    assert_eq!(control[0] & 0x40, 0x40);
}
