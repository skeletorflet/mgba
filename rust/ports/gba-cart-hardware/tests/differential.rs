//! Differential tests against the C originals in `src/gba/cart/`.
//!
//! Every wrapper in `tests/support/oracle.c` drives the unmodified C code. The tests apply the
//! same GPIO pin sequences, matrix commands, cartridge probes and savestate blocks to both
//! implementations and compare the full state after each step.

use gba_cart_hardware::{
    GBA_SIZE_ROM0, Hardware, Host, LocalTime, Matrix, Rtc, SioState, UnlCart, UnlCartType,
    VfameCartType, CARTRIDGE_STATE_SIZE, GPIO_REG_CONTROL, GPIO_REG_DATA, GPIO_REG_DIRECTION,
    HARDWARE_STATE_SIZE, HW_GYRO, HW_LIGHT_SENSOR, HW_RTC, HW_RUMBLE, HW_TILT, RTC_BYTES,
    RTC_CONTROL, RTC_DATETIME, RTC_RESET, RTC_TIME, vfame_pattern_value, utc_local_time,
};

#[repr(C)]
struct OracleGba {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn oracle_gba_new(rom_alloc: usize, rom_size: usize, file_size: usize) -> *mut OracleGba;
    fn oracle_gba_free(oracle: *mut OracleGba);
    fn oracle_set_time(oracle: *mut OracleGba, time: i64);
    fn oracle_rtc_samples(oracle: *mut OracleGba) -> i32;
    fn oracle_set_vba_bug(oracle: *mut OracleGba, enabled: i32);
    fn oracle_set_timing(oracle: *mut OracleGba, master_cycles: u32);

    fn oracle_rom_write(oracle: *mut OracleGba, offset: u32, data: *const u8, size: usize);
    fn oracle_rom_fill(oracle: *mut OracleGba, offset: u32, size: usize, value: u8);
    fn oracle_rom_read(oracle: *mut OracleGba, offset: u32, data: *mut u8, size: usize);
    fn oracle_rom_size(oracle: *mut OracleGba) -> u32;
    fn oracle_set_rom_size(oracle: *mut OracleGba, size: u32);
    fn oracle_vf_write(oracle: *mut OracleGba, offset: u32, data: *const u8, size: usize);
    fn oracle_set_rom_crc32(oracle: *mut OracleGba, crc: u32);

    fn oracle_hw_init(oracle: *mut OracleGba, devices: u32);
    fn oracle_hw_init_rtc(oracle: *mut OracleGba);
    fn oracle_hw_init_gyro(oracle: *mut OracleGba);
    fn oracle_hw_init_rumble(oracle: *mut OracleGba);
    fn oracle_hw_init_light(oracle: *mut OracleGba);
    fn oracle_hw_init_tilt(oracle: *mut OracleGba);
    fn oracle_hw_gpio_write(oracle: *mut OracleGba, address: u32, value: u16);
    fn oracle_hw_tilt_write(oracle: *mut OracleGba, address: u32, value: u8);
    fn oracle_hw_tilt_read(oracle: *mut OracleGba, address: u32) -> u8;

    fn oracle_hw_devices(oracle: *mut OracleGba) -> u32;
    fn oracle_hw_pin_state(oracle: *mut OracleGba) -> u8;
    fn oracle_hw_write_latch(oracle: *mut OracleGba) -> u8;
    fn oracle_hw_direction(oracle: *mut OracleGba) -> u8;
    fn oracle_hw_read_write(oracle: *mut OracleGba) -> u8;
    fn oracle_hw_rtc_command(oracle: *mut OracleGba) -> u32;
    fn oracle_hw_rtc_bits(oracle: *mut OracleGba) -> i32;
    fn oracle_hw_rtc_bits_read(oracle: *mut OracleGba) -> i32;
    fn oracle_hw_rtc_bytes_remaining(oracle: *mut OracleGba) -> i32;
    fn oracle_hw_rtc_command_active(oracle: *mut OracleGba) -> i32;
    fn oracle_hw_rtc_sck_edge(oracle: *mut OracleGba) -> i32;
    fn oracle_hw_rtc_sio_output(oracle: *mut OracleGba) -> i32;
    fn oracle_hw_rtc_control(oracle: *mut OracleGba) -> u8;
    fn oracle_hw_rtc_time(oracle: *mut OracleGba, index: i32) -> u8;
    fn oracle_hw_rtc_last_latch(oracle: *mut OracleGba) -> i64;
    fn oracle_hw_rtc_offset(oracle: *mut OracleGba) -> i64;
    fn oracle_hw_gyro_sample(oracle: *mut OracleGba) -> u16;
    fn oracle_hw_gyro_edge(oracle: *mut OracleGba) -> i32;
    fn oracle_hw_light_counter(oracle: *mut OracleGba) -> u16;
    fn oracle_hw_light_sample(oracle: *mut OracleGba) -> u8;
    fn oracle_hw_light_edge(oracle: *mut OracleGba) -> i32;
    fn oracle_hw_tilt_x(oracle: *mut OracleGba) -> u16;
    fn oracle_hw_tilt_y(oracle: *mut OracleGba) -> u16;
    fn oracle_hw_tilt_state(oracle: *mut OracleGba) -> i32;

    fn oracle_attach_rotation(oracle: *mut OracleGba, gyro: i32, tilt: i32);
    fn oracle_set_rotation(oracle: *mut OracleGba, gyro_z: i32);
    fn oracle_set_tilt(oracle: *mut OracleGba, x: i32, y: i32);
    fn oracle_attach_luminance(oracle: *mut OracleGba, value: u8);
    fn oracle_rumble_calls(oracle: *mut OracleGba) -> i32;
    fn oracle_rumble_enable(oracle: *mut OracleGba) -> i32;
    fn oracle_rumble_since_last(oracle: *mut OracleGba) -> u32;
    fn oracle_last_rumble(oracle: *mut OracleGba) -> i32;

    fn oracle_hw_serialize(oracle: *mut OracleGba, out: *mut u8);
    fn oracle_hw_serialize_sio(oracle: *mut OracleGba, out: *mut u8, next_event: i32);
    fn oracle_hw_deserialize(oracle: *mut OracleGba, input: *const u8);

    fn oracle_matrix_reset(oracle: *mut OracleGba);
    fn oracle_matrix_write(oracle: *mut OracleGba, address: u32, value: u32);
    fn oracle_matrix_write16(oracle: *mut OracleGba, address: u32, value: u16);
    fn oracle_matrix_cmd(oracle: *mut OracleGba) -> u32;
    fn oracle_matrix_paddr(oracle: *mut OracleGba) -> u32;
    fn oracle_matrix_vaddr(oracle: *mut OracleGba) -> u32;
    fn oracle_matrix_size(oracle: *mut OracleGba) -> u32;
    fn oracle_matrix_mapping(oracle: *mut OracleGba, index: i32) -> u32;
    fn oracle_matrix_serialize(
        oracle: *mut OracleGba,
        out_matrix: *mut u8,
        out_cart: *mut u8,
    );
    fn oracle_matrix_deserialize(
        oracle: *mut OracleGba,
        in_matrix: *const u8,
        in_cart: *const u8,
    );

    fn oracle_unl_init(oracle: *mut OracleGba);
    fn oracle_unl_detect(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_reset(oracle: *mut OracleGba);
    fn oracle_unl_unload(oracle: *mut OracleGba);
    fn oracle_unl_write_sram(oracle: *mut OracleGba, address: u32, value: u8);
    fn oracle_unl_settle(oracle: *mut OracleGba);
    fn oracle_unl_type(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_rom_pointer_offset(oracle: *mut OracleGba) -> u32;
    fn oracle_unl_sram(oracle: *mut OracleGba, address: u32) -> u8;
    fn oracle_unl_sram_fill(oracle: *mut OracleGba, value: u8);
    fn oracle_unl_vfame_cart_type(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_vfame_sram_mode(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_vfame_rom_mode(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_vfame_accepting(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_vfame_sequence(oracle: *mut OracleGba, index: i32) -> u8;
    fn oracle_unl_multi_bank(oracle: *mut OracleGba) -> u8;
    fn oracle_unl_multi_offset(oracle: *mut OracleGba) -> u8;
    fn oracle_unl_multi_size(oracle: *mut OracleGba) -> u8;
    fn oracle_unl_multi_sram_active(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_multi_locked(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_multi_unk(oracle: *mut OracleGba) -> u8;
    fn oracle_unl_multi_full_size(oracle: *mut OracleGba) -> usize;
    fn oracle_unl_multi_scheduled(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_multi_when(oracle: *mut OracleGba) -> i32;
    fn oracle_unl_serialize(
        oracle: *mut OracleGba,
        out_hw: *mut u8,
        out_cart: *mut u8,
    );
    fn oracle_unl_deserialize(
        oracle: *mut OracleGba,
        in_hw: *const u8,
        in_cart: *const u8,
    );

    fn oracle_vfame_pattern(address: u32, bits: i32) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn oracle_localtime(
        time: i64,
        year: *mut i32,
        month: *mut i32,
        day: *mut i32,
        hour: *mut i32,
        minute: *mut i32,
        second: *mut i32,
        weekday: *mut i32,
    );
}

/// A deterministic host matching the oracle's sources.
struct TestHost {
    vba_bug_compat: bool,
    now: i32,
    unix_time: i64,
    gyro: Option<i32>,
    tilt: Option<(i32, i32)>,
    luminance: Option<u8>,
    last_rumble: i32,
    rumble_enable: bool,
    rumble_since_last: i32,
    rumble_calls: i32,
}

impl TestHost {
    fn new(unix_time: i64) -> Self {
        Self {
            vba_bug_compat: false,
            now: 0,
            unix_time,
            gyro: None,
            tilt: None,
            luminance: None,
            last_rumble: 0,
            rumble_enable: false,
            rumble_since_last: 0,
            rumble_calls: 0,
        }
    }
}

impl Host for TestHost {
    fn vba_bug_compat(&self) -> bool {
        self.vba_bug_compat
    }
    fn unix_time(&mut self) -> i64 {
        self.unix_time
    }
    fn current_time(&self) -> i32 {
        self.now
    }
    fn set_rumble(&mut self, enable: bool, now: i32) {
        self.rumble_enable = enable;
        self.rumble_since_last = now.wrapping_sub(self.last_rumble);
        self.rumble_calls += 1;
        self.last_rumble = now;
    }
    fn gyro_z(&mut self) -> Option<i32> {
        self.gyro
    }
    fn tilt(&mut self) -> Option<(i32, i32)> {
        self.tilt
    }
    fn luminance(&mut self) -> Option<u8> {
        self.luminance
    }
}

/// Compares every field the C oracle exposes, including the GPIO window bytes.
fn check_hardware(our: &Hardware, oracle: *mut OracleGba, base: Option<&[u8; 6]>) {
    unsafe {
        assert_eq!(our.devices, oracle_hw_devices(oracle), "devices");
        assert_eq!(our.pin_state, oracle_hw_pin_state(oracle), "pinState");
        assert_eq!(
            our.write_latch,
            oracle_hw_write_latch(oracle),
            "writeLatch"
        );
        assert_eq!(our.direction, oracle_hw_direction(oracle), "direction");
        assert_eq!(
            u8::from(our.read_write),
            oracle_hw_read_write(oracle),
            "readWrite"
        );
        assert_eq!(our.rtc.command, oracle_hw_rtc_command(oracle), "rtc.command");
        assert_eq!(
            our.rtc.bits as i32,
            oracle_hw_rtc_bits(oracle),
            "rtc.bits"
        );
        assert_eq!(
            our.rtc.bits_read,
            oracle_hw_rtc_bits_read(oracle),
            "rtc.bitsRead"
        );
        assert_eq!(
            our.rtc.bytes_remaining,
            oracle_hw_rtc_bytes_remaining(oracle),
            "rtc.bytesRemaining"
        );
        assert_eq!(
            i32::from(our.rtc.command_active),
            oracle_hw_rtc_command_active(oracle),
            "rtc.commandActive"
        );
        assert_eq!(
            i32::from(our.rtc.sck_edge),
            oracle_hw_rtc_sck_edge(oracle),
            "rtc.sckEdge"
        );
        assert_eq!(
            i32::from(our.rtc.sio_output),
            oracle_hw_rtc_sio_output(oracle),
            "rtc.sioOutput"
        );
        assert_eq!(
            our.rtc.control,
            oracle_hw_rtc_control(oracle),
            "rtc.control"
        );
        for (index, value) in our.rtc.time.iter().enumerate() {
            assert_eq!(
                *value,
                oracle_hw_rtc_time(oracle, index as i32),
                "rtc.time[{index}]"
            );
        }
        assert_eq!(
            our.rtc.last_latch,
            oracle_hw_rtc_last_latch(oracle),
            "rtc.lastLatch"
        );
        assert_eq!(our.rtc.offset, oracle_hw_rtc_offset(oracle), "rtc.offset");
        assert_eq!(
            our.gyro_sample,
            oracle_hw_gyro_sample(oracle),
            "gyroSample"
        );
        assert_eq!(
            i32::from(our.gyro_edge),
            oracle_hw_gyro_edge(oracle),
            "gyroEdge"
        );
        assert_eq!(
            our.light_counter,
            oracle_hw_light_counter(oracle),
            "lightCounter"
        );
        assert_eq!(
            our.light_sample,
            oracle_hw_light_sample(oracle),
            "lightSample"
        );
        assert_eq!(
            i32::from(our.light_edge),
            oracle_hw_light_edge(oracle),
            "lightEdge"
        );
        assert_eq!(our.tilt_x, oracle_hw_tilt_x(oracle), "tiltX");
        assert_eq!(our.tilt_y, oracle_hw_tilt_y(oracle), "tiltY");
        assert_eq!(our.tilt_state, oracle_hw_tilt_state(oracle), "tiltState");
        if let Some(base) = base {
            let mut c_base = [0u8; 6];
            oracle_rom_read(oracle, 0xC4, c_base.as_mut_ptr(), 6);
            assert_eq!(base, &c_base, "GPIO window");
        }
    }
}

fn write_gpio(
    hardware: &mut Hardware,
    host: &mut TestHost,
    base: &mut [u8; 6],
    oracle: *mut OracleGba,
    address: u32,
    value: u16,
) {
    hardware.gpio_write(address, value, host, Some(&mut base[..]));
    unsafe { oracle_hw_gpio_write(oracle, address, value) };
    check_hardware(hardware, oracle, Some(base));
}

/// Shifts one byte into the RTC command/data register, LSB first.
fn shift_byte(
    hardware: &mut Hardware,
    host: &mut TestHost,
    base: &mut [u8; 6],
    oracle: *mut OracleGba,
    byte: u8,
) {
    for bit in 0..8 {
        let sio = u16::from((byte >> bit) & 1) << 1;
        write_gpio(hardware, host, base, oracle, GPIO_REG_DATA, 4 | sio);
        write_gpio(hardware, host, base, oracle, GPIO_REG_DATA, 4 | sio | 1);
    }
}

/// Clocks out `count` bytes of RTC data and returns them.
fn read_rtc_bytes(
    hardware: &mut Hardware,
    host: &mut TestHost,
    base: &mut [u8; 6],
    oracle: *mut OracleGba,
    count: usize,
) -> Vec<u8> {
    // SIO is an input while the RTC clocks data out: SCK and CS stay outputs.
    write_gpio(hardware, host, base, oracle, GPIO_REG_DIRECTION, 0x5);
    let mut bytes = Vec::with_capacity(count);
    for _ in 0..count {
        let mut byte = 0u8;
        for bit in 0..8 {
            write_gpio(hardware, host, base, oracle, GPIO_REG_DATA, 4 | 1);
            write_gpio(hardware, host, base, oracle, GPIO_REG_DATA, 4);
            byte |= ((hardware.pin_state >> 1) & 1) << bit;
        }
        bytes.push(byte);
    }
    write_gpio(hardware, host, base, oracle, GPIO_REG_DIRECTION, 0x7);
    bytes
}

fn send_command(
    hardware: &mut Hardware,
    host: &mut TestHost,
    base: &mut [u8; 6],
    oracle: *mut OracleGba,
    command: u32,
    reading: bool,
) {
    // CS falling aborts any transfer and starts the next one; CS rising enables it.
    write_gpio(hardware, host, base, oracle, GPIO_REG_DATA, 0);
    write_gpio(hardware, host, base, oracle, GPIO_REG_DATA, 4);
    let byte = 0x06 | ((command as u8) << 4) | (u8::from(reading) << 7);
    shift_byte(hardware, host, base, oracle, byte);
}

fn setup_rtc(unix_time: i64) -> (Hardware, TestHost, [u8; 6], *mut OracleGba) {
    let oracle = unsafe { oracle_gba_new(0x1000, 0x1000, 0) };
    unsafe {
        oracle_hw_init(oracle, HW_RTC);
        oracle_hw_init_rtc(oracle);
        oracle_set_time(oracle, unix_time);
        oracle_rom_fill(oracle, 0xC4, 6, 0xAA);
    }
    let mut hardware = Hardware::new();
    hardware.init_rtc();
    let host = TestHost::new(unix_time);
    let base = [0xAA; 6];
    (hardware, host, base, oracle)
}

fn begin_rtc(
    hardware: &mut Hardware,
    host: &mut TestHost,
    base: &mut [u8; 6],
    oracle: *mut OracleGba,
) {
    write_gpio(hardware, host, base, oracle, GPIO_REG_DATA, 0);
    write_gpio(hardware, host, base, oracle, GPIO_REG_DIRECTION, 0xF);
    write_gpio(hardware, host, base, oracle, GPIO_REG_CONTROL, 1);
    write_gpio(hardware, host, base, oracle, GPIO_REG_DATA, 4);
}

#[test]
fn rtc_pin_protocol_matches_c() {
    // 2000-01-01, 2024-02-29 (leap day, 12-hour edge), 2024-03-01 00:30, 1999-12-31.
    let times = [
        946_684_800,
        1_709_250_839,
        1_709_269_800,
        946_598_400,
        1_733_011_200,
    ];
    for unix_time in times {
        for hour24 in [true, false] {
            let (mut hardware, mut host, mut base, oracle) = setup_rtc(unix_time);
            begin_rtc(&mut hardware, &mut host, &mut base, oracle);

            // Reset clears the control register.
            send_command(
                &mut hardware,
                &mut host,
                &mut base,
                oracle,
                RTC_CONTROL,
                false,
            );
            // A control write: 0x40 for 24h, 0 for 12h.
            shift_byte(
                &mut hardware,
                &mut host,
                &mut base,
                oracle,
                if hour24 { 0x40 } else { 0 },
            );

            for command in [RTC_DATETIME, RTC_TIME] {
                send_command(
                    &mut hardware,
                    &mut host,
                    &mut base,
                    oracle,
                    command,
                    true,
                );
                let bytes = read_rtc_bytes(
                    &mut hardware,
                    &mut host,
                    &mut base,
                    oracle,
                    RTC_BYTES[command as usize] as usize,
                );
                let base = if command == RTC_TIME { 4 } else { 0 };
                let expected: Vec<u8> = (0..RTC_BYTES[command as usize])
                    .map(|index| unsafe { oracle_hw_rtc_time(oracle, index + base) })
                    .collect();
                assert_eq!(bytes, expected, "command {command} output");
            }

            // A read of the control register after the write.
            send_command(
                &mut hardware,
                &mut host,
                &mut base,
                oracle,
                RTC_CONTROL,
                true,
            );
            let control = read_rtc_bytes(&mut hardware, &mut host, &mut base, oracle, 1);
            assert_eq!(control[0], if hour24 { 0x40 } else { 0 });

            // Reset, then abort a command with CS low.
            send_command(
                &mut hardware,
                &mut host,
                &mut base,
                oracle,
                RTC_DATETIME,
                true,
            );
            shift_byte(&mut hardware, &mut host, &mut base, oracle, 0x55);
            write_gpio(&mut hardware, &mut host, &mut base, oracle, GPIO_REG_DATA, 0);
            check_hardware(&hardware, oracle, Some(&base));

            unsafe { oracle_gba_free(oracle) };
            let _ = host.rumble_calls;
        }
    }
}

#[test]
fn rtc_reset_command_and_12_hour_match_c() {
    let unix_time = 1_700_000_000; // 2023-11-14 22:13:20 UTC
    for (hour24, expected_hour) in [(true, 22u8), (false, 10u8)] {
        let (mut hardware, mut host, mut base, oracle) = setup_rtc(unix_time);
        begin_rtc(&mut hardware, &mut host, &mut base, oracle);
        send_command(
            &mut hardware,
            &mut host,
            &mut base,
            oracle,
            RTC_RESET,
            false,
        );
        assert_eq!(hardware.rtc.control, 0);
        assert_eq!(unsafe { oracle_hw_rtc_control(oracle) }, 0);
        if hour24 {
            send_command(
                &mut hardware,
                &mut host,
                &mut base,
                oracle,
                RTC_CONTROL,
                false,
            );
            shift_byte(&mut hardware, &mut host, &mut base, oracle, 0x40);
        }
        send_command(
            &mut hardware,
            &mut host,
            &mut base,
            oracle,
            RTC_DATETIME,
            true,
        );
        let bytes = read_rtc_bytes(&mut hardware, &mut host, &mut base, oracle, 7);
        assert_eq!(bytes[4], expected_hour / 10 * 16 + expected_hour % 10);
        check_hardware(&hardware, oracle, Some(&base));
        unsafe { oracle_gba_free(oracle) };
    }
}

#[test]
fn rtc_clock_samples_are_deterministic() {
    let unix_time = 1_600_000_000;
    let (mut hardware, mut host, mut base, oracle) = setup_rtc(unix_time);
    begin_rtc(&mut hardware, &mut host, &mut base, oracle);
    send_command(
        &mut hardware,
        &mut host,
        &mut base,
        oracle,
        RTC_DATETIME,
        true,
    );
    check_hardware(&hardware, oracle, Some(&base));
    assert_eq!(hardware.rtc.last_latch, unix_time);
    assert_eq!(unsafe { oracle_hw_rtc_last_latch(oracle) }, unix_time);
    assert_eq!(unsafe { oracle_rtc_samples(oracle) }, 1);
    unsafe { oracle_gba_free(oracle) };
    let _ = &mut host;
}

#[test]
fn gpio_sensors_match_c() {
    let oracle = unsafe { oracle_gba_new(0x1000, 0x1000, 0) };
    unsafe {
        oracle_hw_init(
            oracle,
            HW_GYRO | HW_RUMBLE | HW_LIGHT_SENSOR | HW_TILT,
        );
        oracle_hw_init_gyro(oracle);
        oracle_hw_init_rumble(oracle);
        oracle_hw_init_light(oracle);
        oracle_hw_init_tilt(oracle);
        oracle_attach_rotation(oracle, 1, 1);
        oracle_set_rotation(oracle, 0x1234_5678);
        oracle_set_tilt(oracle, 0x1111_1111u32 as i32, 0xF000_0000u32 as i32);
        oracle_attach_luminance(oracle, 0x40);
        oracle_rom_fill(oracle, 0xC4, 6, 0);
    }
    let mut hardware = Hardware::new();
    hardware.init_gyro();
    hardware.init_rumble();
    hardware.init_light();
    hardware.init_tilt();
    let mut host = TestHost::new(0);
    host.gyro = Some(0x1234_5678);
    host.tilt = Some((0x1111_1111u32 as i32, 0xF000_0000u32 as i32));
    host.luminance = Some(0x40);
    let mut base = [0u8; 6];

    write_gpio(&mut hardware, &mut host, &mut base, oracle, GPIO_REG_DATA, 0);
    write_gpio(
        &mut hardware,
        &mut host,
        &mut base,
        oracle,
        GPIO_REG_DIRECTION,
        0xF,
    );
    write_gpio(
        &mut hardware,
        &mut host,
        &mut base,
        oracle,
        GPIO_REG_CONTROL,
        1,
    );

    // Deterministic pin walk covering every device.
    let mut value = 0x1234_5678u32;
    for step in 0..128 {
        value = value.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        host.now = step * 37;
        unsafe { oracle_set_timing(oracle, step as u32 * 37) };
        write_gpio(
            &mut hardware,
            &mut host,
            &mut base,
            oracle,
            GPIO_REG_DATA,
            (value & 0xF) as u16,
        );
        assert_eq!(
            host.rumble_calls,
            unsafe { oracle_rumble_calls(oracle) },
            "rumble calls"
        );
        if host.rumble_calls != 0 {
            assert_eq!(
                host.rumble_enable,
                unsafe { oracle_rumble_enable(oracle) } != 0
            );
            assert_eq!(
                host.rumble_since_last as u32,
                unsafe { oracle_rumble_since_last(oracle) }
            );
            assert_eq!(host.last_rumble, unsafe { oracle_last_rumble(oracle) });
        }
    }

    // Tilt handshake.
    for (address, value) in [(0x8000u32, 0x55u8), (0x8100, 0xAA), (0x8000, 0) , (0x8100, 0xAA)] {
        hardware.tilt_write(address, value, &mut host);
        unsafe { oracle_hw_tilt_write(oracle, address, value) };
        check_hardware(&hardware, oracle, Some(&base));
    }
    for address in [0x8200u32, 0x8300, 0x8400, 0x8500] {
        assert_eq!(
            hardware.tilt_read(address),
            unsafe { oracle_hw_tilt_read(oracle, address) }
        );
    }

    // VBA bug compatibility changes the latch semantics.
    host.vba_bug_compat = true;
    unsafe { oracle_set_vba_bug(oracle, 1) };
    for step in 0..32 {
        host.now = 10_000 + step;
        unsafe { oracle_set_timing(oracle, (10_000 + step) as u32) };
        write_gpio(
            &mut hardware,
            &mut host,
            &mut base,
            oracle,
            GPIO_REG_DATA,
            (step & 0xF) as u16,
        );
        write_gpio(
            &mut hardware,
            &mut host,
            &mut base,
            oracle,
            GPIO_REG_DIRECTION,
            ((step * 3) & 0xF) as u16,
        );
    }
    unsafe { oracle_gba_free(oracle) };
}

#[test]
fn matrix_matches_c() {
    let source: Vec<u8> = (0..0x4000).map(|index| (index * 7) as u8).collect();
    let initial = vec![0xAAu8; 0x4000];
    let oracle = unsafe { oracle_gba_new(initial.len(), initial.len(), source.len()) };
    unsafe {
        oracle_rom_fill(oracle, 0, initial.len(), 0xAA);
        oracle_vf_write(oracle, 0, source.as_ptr(), source.len());
        oracle_matrix_reset(oracle);
    }
    let mut matrix = Matrix::default();
    let mut rom = initial;
    matrix.reset(Some(&source), &mut rom);

    let check = |matrix: &Matrix, rom: &[u8]| unsafe {
        assert_eq!(matrix.cmd, oracle_matrix_cmd(oracle));
        assert_eq!(matrix.paddr, oracle_matrix_paddr(oracle));
        assert_eq!(matrix.vaddr, oracle_matrix_vaddr(oracle));
        assert_eq!(matrix.size, oracle_matrix_size(oracle));
        for (index, mapping) in matrix.mappings.iter().enumerate() {
            assert_eq!(
                *mapping,
                oracle_matrix_mapping(oracle, index as i32),
                "mapping {index}"
            );
        }
        let mut c_rom = vec![0u8; rom.len()];
        oracle_rom_read(oracle, 0, c_rom.as_mut_ptr(), rom.len());
        assert_eq!(rom, c_rom);
    };
    check(&matrix, &rom);

    // Nibble/word register writes, including the remap commands and 16-bit merges.
    let commands = [
        (0x4u32, 0x0000_0200u32),
        (0x8, 0x0000_2000),
        (0xC, 0x0000_0002),
        (0x0, 0x0000_0001),
        (0x4, 0x0000_0400),
        (0x8, 0x0000_3000),
        (0x0, 0x0000_0011),
        (0x4, 0x0000_0100),
        (0x8, 0x0000_1800),
        (0xC, 0x0000_0001),
        (0x0, 0x0000_0001),
    ];
    for (address, value) in commands {
        matrix.write(address, value, Some(&source), &mut rom);
        unsafe { oracle_matrix_write(oracle, address, value) };
        check(&matrix, &rom);
    }

    for (address, value) in [
        (0x4u32, 0x1234u16),
        (0x8, 0x2345),
        (0xC, 0x0001),
        (0x0, 0x0001),
    ] {
        matrix.write16(address, value, Some(&source), &mut rom);
        unsafe { oracle_matrix_write16(oracle, address, value) };
        check(&matrix, &rom);
    }

    // Invalid mappings are rejected without touching the map.
    matrix.write(0x8, 1, Some(&source), &mut rom);
    unsafe { oracle_matrix_write(oracle, 0x8, 1) };
    matrix.write(0x0, 1, Some(&source), &mut rom);
    unsafe { oracle_matrix_write(oracle, 0x0, 1) };
    check(&matrix, &rom);

    // Serialization.
    let mut our_matrix = [0u8; 0x10];
    let mut our_cart = [0u8; CARTRIDGE_STATE_SIZE];
    matrix.serialize(&mut our_matrix, &mut our_cart);
    let mut c_matrix = [0u8; 0x10];
    let mut c_cart = [0u8; CARTRIDGE_STATE_SIZE];
    unsafe { oracle_matrix_serialize(oracle, c_matrix.as_mut_ptr(), c_cart.as_mut_ptr()) };
    assert_eq!(our_matrix, c_matrix);
    assert_eq!(our_cart, c_cart);

    // Deserialization reproduces the map and the copied pages.
    let mut restored = Matrix::default();
    let mut restored_rom = vec![0xAAu8; initial_len()];
    restored.deserialize(&c_matrix, &c_cart, Some(&source), &mut restored_rom);
    let oracle2 = unsafe { oracle_gba_new(restored_rom.len(), restored_rom.len(), source.len()) };
    unsafe {
        oracle_vf_write(oracle2, 0, source.as_ptr(), source.len());
        oracle_rom_fill(oracle2, 0, restored_rom.len(), 0xAA);
        oracle_matrix_deserialize(oracle2, c_matrix.as_ptr(), c_cart.as_ptr());
    }
    let mut c_rom2 = vec![0u8; restored_rom.len()];
    unsafe { oracle_rom_read(oracle2, 0, c_rom2.as_mut_ptr(), c_rom2.len()) };
    assert_eq!(restored_rom, c_rom2);
    unsafe {
        oracle_gba_free(oracle2);
        oracle_gba_free(oracle);
    }
}

fn initial_len() -> usize {
    0x4000
}

fn vfame_rom(title: &[u8], init_sequence: bool) -> Vec<u8> {
    let mut rom = vec![0u8; 0x400000];
    for (index, byte) in rom.iter_mut().enumerate() {
        *byte = (index * 13) as u8;
    }
    if init_sequence {
        rom[0x15C..0x16C].copy_from_slice(&[
            0xB4, 0x00, 0x9F, 0xE5, 0x99, 0x10, 0xA0, 0xE3, 0x00, 0x10, 0xC0, 0xE5, 0xAC, 0x00,
            0x9F, 0xE5,
        ]);
    }
    let count = title.len().min(16);
    rom[0xA0..0xA0 + count].copy_from_slice(&title[..count]);
    rom
}

fn detect_vfame(rom: &[u8], rom_size: usize, crc32: u32) -> (UnlCart, *mut OracleGba) {
    let oracle = unsafe { oracle_gba_new(rom.len(), rom.len(), rom.len()) };
    unsafe {
        oracle_rom_write(oracle, 0, rom.as_ptr(), rom.len());
        oracle_set_rom_size(oracle, rom_size as u32);
        oracle_set_rom_crc32(oracle, crc32);
        oracle_vf_write(oracle, 0, rom.as_ptr(), rom.len());
        oracle_unl_init(oracle);
        oracle_unl_detect(oracle);
    }
    let mut cart = UnlCart::default();
    cart.detect(rom, rom_size, rom.len(), crc32);
    (cart, oracle)
}

fn check_vfame(cart: &UnlCart, oracle: *mut OracleGba) {
    unsafe {
        assert_eq!(cart.typ.raw(), oracle_unl_type(oracle), "unl type");
        assert_eq!(
            cart.vfame.cart_type.raw(),
            oracle_unl_vfame_cart_type(oracle),
            "vfame cart type"
        );
        assert_eq!(
            cart.vfame.sram_mode,
            oracle_unl_vfame_sram_mode(oracle),
            "sramMode"
        );
        assert_eq!(
            cart.vfame.rom_mode,
            oracle_unl_vfame_rom_mode(oracle),
            "romMode"
        );
        assert_eq!(
            i32::from(cart.vfame.accepting_mode_change),
            oracle_unl_vfame_accepting(oracle),
            "acceptingModeChange"
        );
        for (index, value) in cart.vfame.write_sequence.iter().enumerate() {
            assert_eq!(*value, oracle_unl_vfame_sequence(oracle, index as i32));
        }
    }
}

#[test]
fn vfame_detection_matches_c() {
    let cases: [(&[u8], bool, u32, bool, VfameCartType); 6] = [
        (b"TESTGAME", true, 0, true, VfameCartType::Standard),
        (b"\0LORD\0WORD\0\0AKIJ", false, 0, true, VfameCartType::Standard),
        (b"George Sango", false, 0, true, VfameCartType::George),
        (b"TESTGAME", false, 0x793A_328F, true, VfameCartType::Alternate),
        (b"TESTGAME", false, 0, false, VfameCartType::Standard),
        (b"George Sango", true, 0x793A_328F, true, VfameCartType::George),
    ];
    for (title, init, crc, detected, cart_type) in cases {
        let rom = vfame_rom(title, init);
        let (cart, oracle) = detect_vfame(&rom, rom.len(), crc);
        assert_eq!(cart.typ == UnlCartType::Vfame, detected);
        assert_eq!(cart.vfame.cart_type, cart_type);
        assert_eq!(
            cart.vfame.sram_mode,
            if detected { -1 } else { 0 }
        );
        check_vfame(&cart, oracle);
        unsafe { oracle_gba_free(oracle) };
    }

    // A 32 MiB dump is never a VF game.
    let rom = vfame_rom(b"TESTGAME", true);
    let mut large = rom.clone();
    large.resize(GBA_SIZE_ROM0, 0);
    let (cart, oracle) = detect_vfame(&large, GBA_SIZE_ROM0, 0);
    assert_eq!(cart.typ, UnlCartType::None);
    check_vfame(&cart, oracle);
    unsafe { oracle_gba_free(oracle) };
}

#[test]
fn vfame_sram_and_pattern_match_c() {
    let rom = vfame_rom(b"TESTGAME", true);
    let (mut cart, oracle) = detect_vfame(&rom, rom.len(), 0);
    assert_eq!(cart.typ, UnlCartType::Vfame);

    let mut sram = vec![0xEEu8; 0x8000];
    unsafe { oracle_unl_sram_fill(oracle, 0xEE) };

    macro_rules! write {
        ($address:expr, $value:expr) => {{
            cart.write_sram($address, $value, &mut sram, 0);
            unsafe { oracle_unl_write_sram(oracle, $address, $value) };
            check_vfame(&cart, oracle);
            for index in [0usize, 1, 0x1234, 0x7FFF] {
                assert_eq!(sram[index], unsafe { oracle_unl_sram(oracle, index as u32) });
            }
        }};
    }

    // Mode is uninitialised: writes to the data window are ignored.
    write!(0x1000, 0x11);
    for (index, value) in [0x99u8, 0x02, 0x05, 0x02, 0x03].into_iter().enumerate() {
        write!(0xFFF8 + index as u32, value);
    }
    assert!(cart.vfame.accepting_mode_change);
    write!(0xFFFE, 0x05);
    write!(0xFFFD, 0x00);
    assert_eq!(cart.vfame.sram_mode, 5);
    assert_eq!(cart.vfame.rom_mode, 0);

    let mut value = 0x1357_9BDFu32;
    for _ in 0..256 {
        value = value.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let address = value & 0xFFFF;
        write!(address, (value >> 16) as u8);
    }

    // Reordered value modes and the XOR flag.
    for mode in [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 0x7F, 0x80, 0x81, 0xFF] {
        write!(0xFFFE, mode);
    }
    for (index, value) in [0x99u8, 0x03, 0x62, 0x02, 0x56].into_iter().enumerate() {
        write!(0xFFF8 + index as u32, value);
    }
    assert!(!cart.vfame.accepting_mode_change);

    // Serialization and deserialization of the VFame mode state.
    let mut our_hw = [0u8; HARDWARE_STATE_SIZE];
    let mut our_cart = [0u8; CARTRIDGE_STATE_SIZE];
    cart.serialize(&mut our_hw, &mut our_cart);
    let mut c_hw = [0u8; 2];
    let mut c_cart = [0u8; CARTRIDGE_STATE_SIZE];
    unsafe { oracle_unl_serialize(oracle, c_hw.as_mut_ptr(), c_cart.as_mut_ptr()) };
    assert_eq!(our_hw[0x32..0x34], c_hw);
    assert_eq!(our_cart[..10], c_cart[..10]);

    let (mut restored, _) = detect_vfame(&rom, rom.len(), 0);
    let mut hw_state = [0u8; HARDWARE_STATE_SIZE];
    hw_state[0x32..0x34].copy_from_slice(&c_hw);
    let _ = restored.deserialize(&hw_state, &c_cart, 0, rom.len());
    check_vfame(&restored, oracle);
    assert_eq!(restored.vfame.sram_mode, cart.vfame.sram_mode);
    assert_eq!(restored.vfame.rom_mode, cart.vfame.rom_mode);
    assert_eq!(restored.vfame.accepting_mode_change, cart.vfame.accepting_mode_change);

    let mut address = 0u32;
    for _ in 0..512 {
        address = address.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        for bits in [8u32, 16, 32] {
            assert_eq!(
                vfame_pattern_value(address, bits),
                unsafe { oracle_vfame_pattern(address, bits as i32) } as u32,
                "pattern {address:#x}/{bits}"
            );
        }
    }
    for address in [
        0u32, 1, 2, 0x1F_FFFF, 0x20_0000, 0x3F_FFFF, 0x7F_FFFF, 0x100_0000, 0xFFFFFFFF,
    ] {
        for bits in [8u32, 16, 32] {
            assert_eq!(
                vfame_pattern_value(address, bits),
                unsafe { oracle_vfame_pattern(address, bits as i32) } as u32
            );
        }
    }

    unsafe { oracle_gba_free(oracle) };
}

fn multicart_fixture() -> (UnlCart, Vec<u8>, *mut OracleGba) {
    let size = 0x0400_0000usize;
    let mut file = vec![0u8; size];
    for (index, byte) in file.iter_mut().enumerate() {
        *byte = (index * 31) as u8;
    }
    let mut rom = vec![0u8; 0x1000];
    rom[0xAC..0xB2].copy_from_slice(b"AXVJ01");
    let oracle = unsafe { oracle_gba_new(rom.len(), rom.len(), size) };
    unsafe {
        oracle_rom_write(oracle, 0, rom.as_ptr(), rom.len());
        oracle_vf_write(oracle, 0, file.as_ptr(), file.len());
        oracle_unl_init(oracle);
        oracle_unl_detect(oracle);
    }
    let mut cart = UnlCart::default();
    cart.detect(&rom, rom.len(), size, 0);
    (cart, file, oracle)
}

fn check_multicart(cart: &UnlCart, oracle: *mut OracleGba) {
    unsafe {
        assert_eq!(cart.typ.raw(), oracle_unl_type(oracle));
        assert_eq!(cart.multi.bank, oracle_unl_multi_bank(oracle));
        assert_eq!(cart.multi.offset, oracle_unl_multi_offset(oracle));
        assert_eq!(cart.multi.size, oracle_unl_multi_size(oracle));
        assert_eq!(
            i32::from(cart.multi.sram_active),
            oracle_unl_multi_sram_active(oracle)
        );
        assert_eq!(i32::from(cart.multi.locked), oracle_unl_multi_locked(oracle));
        assert_eq!(cart.multi.unk, oracle_unl_multi_unk(oracle));
        assert_eq!(cart.multi.full_size, oracle_unl_multi_full_size(oracle));
        assert_eq!(
            i32::from(cart.multi.settle_scheduled),
            oracle_unl_multi_scheduled(oracle)
        );
        if cart.multi.settle_scheduled {
            assert_eq!(cart.multi.settle_when, oracle_unl_multi_when(oracle));
        }
    }
}

#[test]
fn multicart_matches_c() {
    let (mut cart, file, oracle) = multicart_fixture();
    assert_eq!(cart.typ, UnlCartType::Multicart);
    assert_eq!(unsafe { oracle_unl_type(oracle) }, 2);
    // Detection changes the ROM pointer but not the loaded size.
    assert_eq!(unsafe { oracle_rom_size(oracle) }, 0x1000);
    assert_eq!(cart.multi.window_size, 0x1000);
    check_multicart(&cart, oracle);

    let mut sram = vec![0u8; 0x8000];
    macro_rules! write {
        ($address:expr, $value:expr, $now:expr) => {{
            cart.write_sram($address, $value, &mut sram, $now);
            unsafe {
                oracle_set_timing(oracle, $now as u32);
                oracle_unl_write_sram(oracle, $address, $value);
            }
            check_multicart(&cart, oracle);
            assert_eq!(
                sram[($address as usize) & 0x7FFF],
                unsafe { oracle_unl_sram(oracle, $address) }
            );
        }};
    }

    // bank / offset / size / sram / unk.
    write!(2, 0x10, 0);
    write!(3, 0x40, 10);
    write!(4, 0x3E, 20);
    write!(5, 1, 30);
    write!(6, 0x5A, 40);
    assert!(cart.multi.sram_active);
    check_multicart(&cart, oracle);

    let (offset, size) = cart.settle().expect("in range");
    unsafe { oracle_unl_settle(oracle) };
    assert_eq!(offset, 0x200_0000);
    assert_eq!(size, 0x100_000);
    assert_eq!(offset, unsafe { oracle_unl_rom_pointer_offset(oracle) } as usize);
    assert_eq!(size, unsafe { oracle_rom_size(oracle) } as usize);
    let mut c_window = vec![0u8; size];
    unsafe { oracle_rom_read(oracle, 0, c_window.as_mut_ptr(), size) };
    assert_eq!(&file[offset..offset + size], &c_window[..]);

    // Locked mode ignores bank/offset/size and keeps writing SRAM.
    write!(3, 0xC1, 50);
    assert!(cart.multi.locked);
    write!(2, 0x00, 60);
    write!(3, 0x00, 70);
    write!(4, 0x00, 80);
    write!(5, 0, 90);
    check_multicart(&cart, oracle);

    // Serialize/deserialize.
    let mut our_hw = [0u8; HARDWARE_STATE_SIZE];
    let mut our_cart = [0u8; CARTRIDGE_STATE_SIZE];
    cart.serialize(&mut our_hw, &mut our_cart);
    let mut c_hw = [0u8; 2];
    let mut c_cart = [0u8; CARTRIDGE_STATE_SIZE];
    unsafe { oracle_unl_serialize(oracle, c_hw.as_mut_ptr(), c_cart.as_mut_ptr()) };
    assert_eq!(our_hw[0x32..0x34], c_hw);
    assert_eq!(our_cart[..16], c_cart[..16]);

    let (mut restored, _, oracle2) = multicart_fixture();
    unsafe { oracle_unl_deserialize(oracle2, c_hw.as_ptr(), c_cart.as_ptr()) };
    let mut hw_state = [0u8; HARDWARE_STATE_SIZE];
    hw_state[0x32..0x34].copy_from_slice(&c_hw);
    let now = 0;
    let _ = restored.deserialize(&hw_state, &c_cart, now, file.len());
    check_multicart(&restored, oracle2);
    check_multicart(&cart, oracle);

    // Unload/reset behaviour.
    cart.reset();
    unsafe { oracle_unl_reset(oracle) };
    assert_eq!(cart.multi.bank, 0);
    assert_eq!(unsafe { oracle_rom_size(oracle) }, GBA_SIZE_ROM0 as u32);
    check_multicart(&cart, oracle);
    cart.unload();
    unsafe { oracle_unl_unload(oracle) };

    unsafe {
        oracle_gba_free(oracle2);
        oracle_gba_free(oracle);
    }
}

#[test]
fn hardware_savestate_matches_c() {
    let unix_time = 1_700_000_000;
    let (mut hardware, mut host, mut base, oracle) = setup_rtc(unix_time);
    begin_rtc(&mut hardware, &mut host, &mut base, oracle);
    send_command(
        &mut hardware,
        &mut host,
        &mut base,
        oracle,
        RTC_DATETIME,
        true,
    );
    // Leave the transfer mid-byte, so bitsRead/bits/sioOutput are non-trivial.
    write_gpio(&mut hardware, &mut host, &mut base, oracle, GPIO_REG_DATA, 5);
    write_gpio(&mut hardware, &mut host, &mut base, oracle, GPIO_REG_DATA, 4);
    write_gpio(&mut hardware, &mut host, &mut base, oracle, GPIO_REG_DATA, 5);

    let mut our = [0u8; HARDWARE_STATE_SIZE];
    hardware.serialize(&mut our, SioState::default());
    let mut c = [0u8; HARDWARE_STATE_SIZE];
    unsafe { oracle_hw_serialize(oracle, c.as_mut_ptr()) };
    assert_eq!(our, c, "hardware block");

    // The legacy GB Player SIO fields.
    let mut our_sio = [0u8; HARDWARE_STATE_SIZE];
    hardware.serialize(
        &mut our_sio,
        SioState {
            gbp_inputs_posted: 2,
            gbp_tx_position: 5,
            next_event: 0x80,
        },
    );
    let mut c_sio = [0u8; HARDWARE_STATE_SIZE];
    unsafe { oracle_hw_serialize_sio(oracle, c_sio.as_mut_ptr(), 0) };
    assert_eq!(our_sio, c_sio, "hardware block with SIO fields");

    // Restore into a fresh Rust machine and a fresh C machine.
    let mut restored = Hardware::new();
    let mut restored_base = [0xAAu8; 6];
    let sio = restored.deserialize(&c_sio, Some(&mut restored_base));
    let mut c_restored_base = [0xAAu8; 6];
    unsafe {
        oracle_rom_fill(oracle, 0xC4, 6, 0xAA);
        oracle_hw_deserialize(oracle, c_sio.as_ptr());
        oracle_rom_read(oracle, 0xC4, c_restored_base.as_mut_ptr(), 6);
    }
    assert_eq!(
        sio,
        SioState {
            gbp_inputs_posted: 2,
            gbp_tx_position: 5,
            next_event: 0x80,
        }
    );
    // Neither serializer stores `lastLatch`/`offset`; the C deserializer leaves the fields at
    // their pre-restore values, so mirror that before comparing.
    restored.rtc.last_latch = unsafe { oracle_hw_rtc_last_latch(oracle) };
    restored.rtc.offset = unsafe { oracle_hw_rtc_offset(oracle) };
    check_hardware(&restored, oracle, Some(&restored_base));
    assert_eq!(restored_base, c_restored_base);

    // Round trip through the Rust serializer.
    let mut again = [0u8; HARDWARE_STATE_SIZE];
    restored.serialize(&mut again, sio);
    assert_eq!(again, c_sio);

    unsafe { oracle_gba_free(oracle) };
}

#[test]
fn rtc_save_buffer_round_trips() {
    let rtc = Rtc {
        time: [0x24, 0x02, 0x29, 0x04, 0x23, 0x59, 0x58],
        control: 0x40,
        last_latch: 1_700_000_000,
        ..Rtc::default()
    };
    let buffer = rtc.save_buffer();

    let mut restored = Rtc::default();
    assert!(restored.read_save_buffer(&buffer));
    assert_eq!(restored.time, rtc.time);
    assert_eq!(restored.control, rtc.control);
    assert_eq!(restored.last_latch, rtc.last_latch);
    // 2024-02-29 23:59:58 UTC.
    assert_eq!(
        restored.offset,
        rtc.last_latch - 1_709_251_198,
        "computed RTC offset"
    );

    // The FlashGBX 0x01 filler is not a valid control value.
    let mut buffer = buffer;
    buffer[7] = 1;
    let mut restored = Rtc::default();
    assert!(restored.read_save_buffer(&buffer));
    assert_eq!(restored.control, 0);
    assert!(!restored.read_save_buffer(&buffer[..15]));
}

#[test]
fn calendar_matches_c_localtime() {
    let times = [
        0,
        946_684_800,
        1_700_000_000,
        1_709_250_839,
        4_102_444_800,
        2_147_483_647,
    ];
    for time in times {
        let mut year = 0;
        let mut month = 0;
        let mut day = 0;
        let mut hour = 0;
        let mut minute = 0;
        let mut second = 0;
        let mut weekday = 0;
        unsafe {
            oracle_localtime(
                time,
                &mut year,
                &mut month,
                &mut day,
                &mut hour,
                &mut minute,
                &mut second,
                &mut weekday,
            );
        }
        assert_eq!(
            utc_local_time(time),
            LocalTime {
                year,
                month,
                day,
                hour,
                minute,
                second,
                weekday,
            },
            "time {time}"
        );
    }
}
