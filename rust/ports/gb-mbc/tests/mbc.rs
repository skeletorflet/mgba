//! Differential tests for the GB memory bank controllers against `src/gb/mbc.c` and the
//! mapper translation units under `src/gb/mbc/`.

mod support;

use gb_mbc::{ColorFormat, MbcType, mbc_from_gbx};
use support::{Fixture, Rng, build_rom, metadata};

fn random_address(rng: &mut Rng) -> u16 {
    match rng.range(8) {
        0..=2 => rng.range(0x8000) as u16,
        3 => (0x4000 + rng.range(0x4000)) as u16,
        4 => (0x6000 + rng.range(0x2000)) as u16,
        5 => (0xA000 + rng.range(0x2000)) as u16,
        6 => rng.range(0x2000) as u16,
        _ => (0xC000 + rng.range(0x3E00)) as u16,
    }
}

fn fuzz_mapper(mbc_type: MbcType, rom_len: usize, ram_size: u32, seed: u64, steps: usize) {
    fuzz_fixture(
        Fixture::new(
            build_rom(rom_len),
            metadata(mbc_type, rom_len as u32, ram_size),
        ),
        seed,
        steps,
    );
}

fn fuzz_fixture(mut fixture: Fixture, seed: u64, steps: usize) {
    let mbc_type = fixture.host.metadata.mbc;
    fixture.set_rtc(1_600_000_000);
    fixture.reset();
    fixture.assert("reset");

    let mut rng = Rng::new(seed);
    for step in 0..steps {
        match rng.range(10) {
            0 => fixture.set_time(rng.next() as i32),
            1 => fixture.set_pc(rng.next() as u16),
            2..=5 => {
                let address = random_address(&mut rng);
                let value = rng.next_u8();
                fixture.write(address, value);
            }
            _ => {
                let address = random_address(&mut rng);
                fixture.read(address);
            }
        }
        let context = format!("{mbc_type:?} step {step}");
        fixture.assert(&context);
        if step % 8 == 0 {
            fixture.assert_banks(&context);
            if fixture.host.sram_size <= 0x20000 {
                fixture.assert_sram(&context);
            }
        }
    }
    fixture.assert_banks("final banks");
    fixture.assert_sram("final sram");
}

#[test]
fn gbx_fourcc_table_matches() {
    let ids: [&[u8; 4]; 35] = [
        b"ROM\0",
        b"MBC1",
        b"MBC2",
        b"MBC3",
        b"MBC5",
        b"MBC6",
        b"MBC7",
        b"MB1M",
        b"MMM1",
        b"CAMR",
        b"HUC1",
        b"HUC3",
        b"TAM5",
        b"M161",
        b"BBD\0",
        b"HITK",
        b"SNTX",
        b"NTO1",
        b"NTO2",
        b"NTN\0",
        b"LICH",
        b"LBMC",
        b"LIBA",
        b"PKJD",
        b"WISD",
        b"SAM1",
        b"SAM2",
        b"ROCK",
        b"NGHK",
        b"GB81",
        b"TPP1",
        b"VF01",
        b"SKL8",
        b"\0\0\0\0",
        b"ZZZZ",
    ];
    for id in ids {
        let expected = unsafe { support::oracle_type_from_gbx(id.as_ptr()) };
        let actual = mbc_from_gbx(*id);
        assert_eq!(expected, actual as i32, "fourcc {id:?}");
    }
}

#[test]
fn cart_type_detection_matches() {
    let cart_types: [u8; 30] = [
        0x00, 0x01, 0x02, 0x03, 0x05, 0x06, 0x08, 0x09, 0x0B, 0x0C, 0x0D, 0x0F, 0x10, 0x11, 0x12,
        0x13, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x20, 0x22, 0xFC, 0xFD, 0xFE, 0xFF, 0x07, 0x23,
    ];
    let ram_sizes = [0u8, 2, 3, 4, 5];
    for cart_type in cart_types {
        for ram_size in ram_sizes {
            let mut rom = build_rom(0x8000);
            rom[0x147] = cart_type;
            rom[0x148] = 0;
            rom[0x149] = ram_size;
            let mut fixture = Fixture::new(rom, metadata(MbcType::AutoDetect, 0, 0));
            fixture.reset();
            fixture.assert(&format!("cart type {cart_type:02X} ram {ram_size}"));
        }
    }
}

#[test]
fn second_footer_and_multicart_detection_match() {
    // A ROM large enough to carry a second cartridge footer at romSize - 0x7F00.
    let rom_len = 0x8000;
    let mut rom = build_rom(rom_len);
    let footer = rom_len - 0x7F00;
    rom[footer + 0x47] = 0x0B;
    // The logo CRC will not match, so this exercises the ordinary header path. Then place a
    // valid header in the multicart slots so MBC1 picks stride 4.
    let mut multicart = build_rom(0x4000 * 0x31);
    for slot in [0x10usize, 0x20, 0x30] {
        let base = 0x4000 * slot + 0x100;
        multicart[base + 4..base + 8].copy_from_slice(&[0xCE, 0xED, 0x66, 0x66]);
    }
    multicart[0x147] = 0x01;
    let mut fixture = Fixture::new(multicart, metadata(MbcType::AutoDetect, 0, 0));
    fixture.reset();
    fixture.assert("multicart");
    assert_eq!(fixture.mbc.mbc1_state().unwrap().multicart_stride, 4);
    fuzz_fixture(
        Fixture::new(
            {
                let mut rom = build_rom(0x4000 * 0x31);
                for slot in [0x10usize, 0x20, 0x30] {
                    let base = 0x4000 * slot + 0x100;
                    rom[base + 4..base + 8].copy_from_slice(&[0xCE, 0xED, 0x66, 0x66]);
                }
                rom[0x147] = 0x01;
                rom
            },
            metadata(MbcType::Mbc1, 0x4000 * 0x31, 0x8000),
        ),
        0xCAFE_0004,
        120,
    );
}

#[test]
fn mapper_var_stride_matches() {
    let mut meta = metadata(MbcType::Mbc1, 0x8000, 0);
    meta.mapper_vars[0] = 6;
    let mut fixture = Fixture::new(build_rom(0x40000), meta);
    fixture.reset();
    fixture.assert("mapper var stride");
    assert_eq!(fixture.mbc.mbc1_state().unwrap().multicart_stride, 6);
    fuzz_fixture(Fixture::new(build_rom(0x40000), meta), 0xCAFE_0006, 120);
}

#[test]
fn mbc1_banks_and_ram_enable() {
    let mut fixture = Fixture::new(build_rom(0x80000), metadata(MbcType::Mbc1, 0x80000, 0x8000));
    fixture.reset();
    // RAM enable.
    fixture.write(0x0000, 0x0A);
    fixture.write(0xA000, 0x5A);
    fixture.read(0xA000);
    // Bank low/high and mode.
    for value in [0x00u8, 0x01, 0x1F, 0x20, 0x40, 0x60] {
        fixture.write(0x2000, value);
        fixture.read(0x4000);
        fixture.assert(&format!("mbc1 bank {value:02X}"));
    }
    for value in [0u8, 1, 2, 3] {
        fixture.write(0x4000, value);
        fixture.read(0x0000);
        fixture.read(0x4000);
        fixture.read(0xA000);
        fixture.assert(&format!("mbc1 high {value:02X}"));
    }
    for value in [0u8, 1] {
        fixture.write(0x6000, value);
        fixture.read(0x0000);
        fixture.read(0x4000);
        fixture.read(0xA000);
        fixture.assert(&format!("mbc1 mode {value:02X}"));
    }
    fixture.write(0x0000, 0x00);
    fixture.read(0xA000);
    fixture.assert_banks("mbc1 final");
    fixture.assert_sram("mbc1 final");
}

#[test]
fn mbc3_rtc_latch_tick_and_read() {
    let mut fixture = Fixture::new(
        build_rom(0x40000),
        metadata(MbcType::Mbc3Rtc, 0x40000, 0x8000),
    );
    fixture.set_rtc(1_600_000_000);
    fixture.reset();
    fixture.assert("rtc reset");
    let mut rng = Rng::new(0x5EED_1234);
    let mut time = 1_600_000_000i64;
    for step in 0..200 {
        match rng.range(6) {
            0 => {
                time += rng.range(200_000) as i64;
                fixture.set_rtc(time);
            }
            1 => {
                fixture.write(0x6000, 0);
                fixture.write(0x6000, 1);
            }
            2 => {
                let bank = 8 + rng.range(5) as u8;
                fixture.write(0x4000, bank);
            }
            3 => {
                fixture.read(0xA000 + rng.range(0x2000) as u16);
            }
            4 => {
                fixture.write(0xA000 + rng.range(0x2000) as u16, rng.next_u8());
            }
            _ => {
                fixture.write(0x2000, rng.next_u8());
                fixture.write(0x0000, if rng.range(2) == 0 { 0x0A } else { 0 });
            }
        }
        fixture.assert(&format!("rtc step {step}"));
    }
}

#[test]
fn mbc5_rumble_and_high_bank() {
    let mut fixture = Fixture::new(
        build_rom(0x800000),
        metadata(MbcType::Mbc5Rumble, 0x800000, 0x20000),
    );
    fixture.reset();
    fixture.write(0x2000, 0xFF);
    fixture.write(0x3000, 0x01);
    fixture.read(0x4000);
    fixture.assert("mbc5 high bank");
    assert_eq!(fixture.mbc.current_bank, 0x1FF);

    let mut rng = Rng::new(0xABCD_0001);
    for step in 0..80 {
        fixture.set_time(step * 7 - 40);
        let value = rng.next_u8();
        fixture.write(0x4000 + rng.range(0x2000) as u16, value);
        fixture.assert(&format!("rumble step {step}"));
    }

    // Without a rumble device the writes only select the RAM bank.
    fixture.set_rumble_present(false);
    for step in 0..20 {
        fixture.set_time(step * 11);
        fixture.write(0x4000, (step * 9) as u8);
        fixture.assert(&format!("no-rumble step {step}"));
    }
}

#[test]
fn nt_old2_rumble() {
    let mut fixture = Fixture::new(
        build_rom(0x100000),
        metadata(MbcType::UnlNtOld2, 0x100000, 0x8000),
    );
    fixture.reset();
    fixture.write(0x5001, 0x80);
    fixture.assert("nt old2 rumble enable");
    let mut rng = Rng::new(0x1234_5678);
    for step in 0..60 {
        fixture.set_time(step * 13);
        fixture.write(0x4000 + rng.range(0x2000) as u16, rng.next_u8());
        fixture.write(0x5000 + rng.range(0x1000) as u16, rng.next_u8());
        fixture.assert(&format!("nt old2 rumble step {step}"));
    }
}

#[test]
fn mbc6_flash_and_half_banks() {
    let mut fixture = Fixture::new(
        build_rom(0x100000),
        metadata(MbcType::Mbc6, 0x100000, 0x2000),
    );
    fixture.reset();
    let mut rng = Rng::new(0x600D_600D);
    for step in 0..300 {
        let address = match rng.range(6) {
            0 => rng.range(0x4000) as u16,
            1 => (0x2000 + rng.range(0x2000)) as u16,
            2 => (0x4000 + rng.range(0x2000)) as u16,
            3 => (0x6000 + rng.range(0x2000)) as u16,
            4 => (0xA000 + rng.range(0x2000)) as u16,
            _ => (0xB000 + rng.range(0x1000)) as u16,
        };
        fixture.write(address, rng.next_u8());
        fixture.read(address);
        fixture.assert(&format!("mbc6 step {step}"));
        fixture.assert_banks(&format!("mbc6 banks {step}"));
    }
    fixture.assert_sram("mbc6 final");
}

#[test]
fn mbc7_eeprom_and_rotation() {
    let mut fixture = Fixture::new(build_rom(0x80000), metadata(MbcType::Mbc7, 0x80000, 0x100));
    fixture.reset();
    fixture.set_rotation(0x2A_0000, -0x15_0000);
    fixture.write(0x0000, 0x0A);
    fixture.write(0x4000, 0x40);
    fixture.assert("mbc7 access");

    // Latch the accelerometer: 0x55 then 0xAA.
    fixture.write(0xA000, 0x55);
    fixture.write(0xA010, 0xAA);
    fixture.assert("mbc7 rotation latch");
    fixture.read(0xA020);
    fixture.read(0xA030);
    fixture.read(0xA040);
    fixture.read(0xA050);
    fixture.read(0xA060);
    fixture.assert("mbc7 tilt reads");

    let mut rng = Rng::new(0x9876_5432);
    for step in 0..400 {
        let address = 0xA000 + rng.range(0x100) as u16;
        if rng.range(2) == 0 {
            fixture.write(address, rng.next_u8());
        } else {
            fixture.read(address);
        }
        fixture.assert(&format!("mbc7 eeprom step {step}"));
        fixture.assert_banks(&format!("mbc7 banks {step}"));
    }
    fixture.assert_sram("mbc7 final");
}

#[test]
fn pocket_cam_registers_and_capture() {
    let mut fixture = Fixture::new(
        build_rom(0x80000),
        metadata(MbcType::PocketCam, 0x80000, 0x2000),
    );
    fixture.reset();
    fixture.assert("pocket cam reset");

    let formats = [
        (ColorFormat::Xbgr8, 4),
        (ColorFormat::Xrgb8, 4),
        (ColorFormat::Abgr8, 4),
        (ColorFormat::Argb8, 4),
        (ColorFormat::Bgrx8, 4),
        (ColorFormat::Rgbx8, 4),
        (ColorFormat::Rgba8, 4),
        (ColorFormat::Bgra8, 4),
        (ColorFormat::Bgr5, 2),
        (ColorFormat::Rgb5, 2),
        (ColorFormat::Argb5, 2),
        (ColorFormat::Abgr5, 2),
        (ColorFormat::Bgr565, 2),
        (ColorFormat::Rgb565, 2),
        (ColorFormat::Bgra5, 2),
        (ColorFormat::Rgba5, 2),
        (ColorFormat::L8, 1),
    ];
    for (format, bytes_per_pixel) in formats {
        let mut image = vec![0u8; 128 * 112 * bytes_per_pixel];
        for (i, byte) in image.iter_mut().enumerate() {
            *byte = (i * 31 + 7) as u8;
        }
        fixture.set_camera_image(image, 128, format);
        fixture.write(0xA000, 0x01);
        fixture.assert(&format!("pocket cam capture {format:?}"));
        fixture.assert_sram(&format!("pocket cam sram {format:?}"));
    }
}

#[test]
fn pocket_cam_without_camera() {
    let mut fixture = Fixture::new(
        build_rom(0x80000),
        metadata(MbcType::PocketCam, 0x80000, 0x2000),
    );
    fixture.set_camera_present(false);
    fixture.reset();
    fixture.write(0x4000, 0x10);
    fixture.write(0xA000, 0x01);
    fixture.assert("pocket cam no camera");
}

#[test]
fn tama5_round_trip() {
    let mut fixture = Fixture::new(build_rom(0x80000), metadata(MbcType::Tama5, 0x80000, 0x20));
    fixture.set_rtc(1_700_000_000);
    fixture.reset();
    fixture.assert("tama5 reset");
    assert_eq!(
        fixture.mbc.tama5_state().unwrap().rtc_alarm_page[support::TAMA5_PAGE],
        1
    );

    let mut rng = Rng::new(0x7A_3A5);
    for step in 0..400 {
        match rng.range(5) {
            0 => fixture.write(0xA000 + rng.range(0x2000) as u16, rng.next_u8()),
            1 => {
                fixture.read(0xA000 + rng.range(0x2000) as u16);
            }
            2 => fixture.write(0x2001, rng.next_u8()),
            3 => fixture.write(0xA000, rng.next_u8()),
            _ => fixture.write(0x2000, rng.next_u8()),
        }
        fixture.assert(&format!("tama5 step {step}"));
    }
    fixture.assert_sram("tama5 sram");
}

#[test]
fn huc3_rtc_and_modes() {
    let mut fixture = Fixture::new(build_rom(0x40000), metadata(MbcType::HuC3, 0x40000, 0x8000));
    fixture.set_rtc(1_500_000_000);
    fixture.reset();
    fixture.assert("huc3 reset");
    let mut rng = Rng::new(0x00C3_00C3);
    for step in 0..300 {
        match rng.range(6) {
            0 => {
                let time = 1_500_000_000 + (step as i64) * 97;
                fixture.set_rtc(time);
            }
            1 => fixture.write(0x0000, rng.next_u8()),
            2 => fixture.write(0x4000, rng.next_u8()),
            3 => fixture.write(0xA000, rng.next_u8()),
            4 => {
                fixture.read(0xA000 + rng.range(0x2000) as u16);
            }
            _ => fixture.write(0x2000, rng.next_u8()),
        }
        fixture.assert(&format!("huc3 step {step}"));
    }
}

#[test]
fn random_mappers_match() {
    let cases: [(MbcType, usize, u32, u64); 26] = [
        (MbcType::Mbc1, 0x80000, 0x8000, 0x1001),
        (MbcType::Mbc2, 0x40000, 0, 0x1002),
        (MbcType::Mbc3, 0x40000, 0x8000, 0x1003),
        (MbcType::Mbc3Rtc, 0x40000, 0x8000, 0x1004),
        (MbcType::Mbc5, 0x100000, 0x20000, 0x1005),
        (MbcType::Mbc5Rumble, 0x100000, 0x20000, 0x1006),
        (MbcType::Mbc6, 0x100000, 0x2000, 0x1007),
        (MbcType::Mbc7, 0x80000, 0x100, 0x1008),
        (MbcType::Mmm01, 0x40000, 0x8000, 0x1009),
        (MbcType::HuC1, 0x40000, 0x8000, 0x100A),
        (MbcType::HuC3, 0x40000, 0x8000, 0x100B),
        (MbcType::PocketCam, 0x80000, 0x2000, 0x100C),
        (MbcType::Tama5, 0x80000, 0x20, 0x100D),
        (MbcType::M161, 0x40000, 0x8000, 0x100E),
        (MbcType::UnlWisdomTree, 0x40000, 0x8000, 0x100F),
        (MbcType::UnlPkjd, 0x40000, 0x8000, 0x1010),
        (MbcType::UnlNtOld1, 0x100000, 0x8000, 0x1011),
        (MbcType::UnlNtOld2, 0x100000, 0x8000, 0x1012),
        (MbcType::UnlNtNew, 0x100000, 0x8000, 0x1013),
        (MbcType::UnlBbd, 0x100000, 0x8000, 0x1014),
        (MbcType::UnlHitek, 0x100000, 0x8000, 0x1015),
        (MbcType::UnlLiCheng, 0x80000, 0x8000, 0x1016),
        (MbcType::UnlGgb81, 0x100000, 0x8000, 0x1017),
        (MbcType::UnlSachenMmc1, 0x80000, 0x8000, 0x1018),
        (MbcType::UnlSachenMmc2, 0x80000, 0x8000, 0x1019),
        (MbcType::UnlSintax, 0x100000, 0x8000, 0x101A),
    ];
    for (mbc_type, rom_len, ram_size, seed) in cases {
        fuzz_mapper(mbc_type, rom_len, ram_size, seed, 120);
    }
}

#[test]
fn no_mapper_write_is_inert() {
    let mut fixture = Fixture::new(build_rom(0x8000), metadata(MbcType::None, 0x8000, 0));
    fixture.reset();
    fixture.write(0x0000, 0x0A);
    fixture.write(0x2000, 0x05);
    fixture.write(0xA000, 0x77);
    fixture.assert("none");
    assert_eq!(fixture.read(0x4000), fixture.host.rom[0x4000]);
    assert_eq!(fixture.read(0xA000), 0xFF);
}

fn mbc7_clock(fixture: &mut Fixture, clock: bool, di: bool) {
    let mut value = (clock as u8) << 6;
    value |= (di as u8) << 1;
    fixture.write(0xA080, value);
}

fn mbc7_send_start(fixture: &mut Fixture) {
    mbc7_send_bits(fixture, &[true]);
}

fn mbc7_send_bits(fixture: &mut Fixture, bits: &[bool]) {
    for &bit in bits {
        mbc7_clock(fixture, false, bit);
        mbc7_clock(fixture, true, bit);
        mbc7_clock(fixture, false, bit);
    }
}

fn mbc7_command_bits(command: u8, address: u8) -> Vec<bool> {
    let mut bits = Vec::with_capacity(10);
    for i in 0..4 {
        bits.push(command & (1 << (3 - i)) != 0);
    }
    for i in 0..6 {
        bits.push(address & (1 << (5 - i)) != 0);
    }
    bits
}

#[test]
fn mbc7_eeprom_commands() {
    let mut fixture = Fixture::new(build_rom(0x80000), metadata(MbcType::Mbc7, 0x80000, 0x100));
    fixture.reset();
    fixture.write(0x0000, 0x0A);
    fixture.write(0x4000, 0x40);
    fixture.assert("mbc7 access");

    // CS low, enable writes.
    fixture.write(0xA080, 0x00);
    mbc7_send_start(&mut fixture);
    mbc7_send_bits(&mut fixture, &mbc7_command_bits(0x13, 0));
    fixture.write(0xA080, 0x80);
    fixture.assert("mbc7 ewen");

    // Write 0xABCD at address 5.
    fixture.write(0xA080, 0x00);
    mbc7_send_start(&mut fixture);
    mbc7_send_bits(&mut fixture, &mbc7_command_bits(0x14, 5));
    let mut data = [false; 16];
    for (i, bit) in data.iter_mut().enumerate() {
        *bit = 0xABCDu16 & (1 << (15 - i)) != 0;
    }
    mbc7_send_bits(&mut fixture, &data);
    fixture.write(0xA080, 0x80);
    fixture.assert("mbc7 write");
    fixture.assert_sram("mbc7 write sram");

    // Read the value back.
    fixture.write(0xA080, 0x00);
    mbc7_send_start(&mut fixture);
    mbc7_send_bits(&mut fixture, &mbc7_command_bits(0x18, 5));
    let mut received = 0u16;
    for _ in 0..16 {
        mbc7_clock(&mut fixture, true, false);
        received <<= 1;
        if fixture.read(0xA080) & 1 != 0 {
            received |= 1;
        }
        mbc7_clock(&mut fixture, false, false);
    }
    fixture.write(0xA080, 0x80);
    assert_eq!(received, 0xABCD);
    fixture.assert("mbc7 read");

    // Erase the address, then read all ones.
    fixture.write(0xA080, 0x00);
    mbc7_send_start(&mut fixture);
    mbc7_send_bits(&mut fixture, &mbc7_command_bits(0x1C, 5));
    fixture.write(0xA080, 0x80);
    fixture.assert("mbc7 erase");
    fixture.assert_sram("mbc7 erase sram");

    // Write-all, then erase-all.
    fixture.write(0xA080, 0x00);
    mbc7_send_start(&mut fixture);
    mbc7_send_bits(&mut fixture, &mbc7_command_bits(0x11, 0));
    mbc7_send_bits(&mut fixture, &data);
    fixture.write(0xA080, 0x80);
    fixture.assert("mbc7 wral");
    fixture.assert_sram("mbc7 wral sram");
    fixture.write(0xA080, 0x00);
    mbc7_send_start(&mut fixture);
    mbc7_send_bits(&mut fixture, &mbc7_command_bits(0x12, 0));
    fixture.write(0xA080, 0x80);
    fixture.assert("mbc7 eral");
    fixture.assert_sram("mbc7 eral sram");
}

#[test]
fn bank_boundaries_match() {
    let cases = [
        (MbcType::Mbc1, 0x80000usize, 0x8000u32),
        (MbcType::Mbc3, 0x80000, 0x8000),
        (MbcType::Mbc5, 0x800000, 0x20000),
        (MbcType::Mbc5Rumble, 0x800000, 0x20000),
        (MbcType::UnlGgb81, 0x800000, 0x8000),
    ];
    for (mbc_type, rom_len, ram_size) in cases {
        let mut fixture = Fixture::new(
            build_rom(rom_len),
            metadata(mbc_type, rom_len as u32, ram_size),
        );
        fixture.reset();
        let mut rng = Rng::new(rom_len as u64);
        for step in 0..200 {
            let address = random_address(&mut rng);
            fixture.write(address, rng.next_u8());
            fixture.read(address);
            fixture.assert(&format!("{mbc_type:?} boundary {step}"));
        }
        fixture.assert_banks("boundary final");
        fixture.assert_sram("boundary final");
    }
}

fn crc_table() -> &'static [u32; 256] {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (i, entry) in table.iter_mut().enumerate() {
            let mut crc = i as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
            *entry = crc;
        }
        table
    })
}

fn crc_step(crc: u32, byte: u8) -> u32 {
    let table = crc_table();
    table[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8)
}

fn crc_internal(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc = crc_step(crc, byte);
    }
    crc
}

fn invert_crc_with_low(next: u32, low: u8) -> Option<(u32, u8)> {
    let table = crc_table();
    let idx = (0..256).find(|&i| (table[i] >> 24) == (next >> 24))?;
    let high = next ^ table[idx];
    if high >> 24 != 0 {
        return None;
    }
    let previous = (high << 8) | low as u32;
    Some((previous, (idx as u8) ^ low))
}

/// Returns the four suffix bytes that make `prefix` CRC to `target`.
fn forge_crc(prefix: &[u8], target: u32) -> [u8; 4] {
    use std::collections::HashMap;

    let start = crc_internal(prefix);
    let finish = !target;

    // Meet in the middle: two bytes forward from the prefix, two bytes back from the target.
    let mut forward = HashMap::with_capacity(65536);
    for b0 in 0..=255u8 {
        let s1 = crc_step(start, b0);
        for b1 in 0..=255u8 {
            forward.insert(crc_step(s1, b1), (b0, b1));
        }
    }
    for low3 in 0..=255u8 {
        let Some((s3, b3)) = invert_crc_with_low(finish, low3) else {
            continue;
        };
        for low2 in 0..=255u8 {
            let Some((s2, b2)) = invert_crc_with_low(s3, low2) else {
                continue;
            };
            if let Some(&(b0, b1)) = forward.get(&s2) {
                let bytes = [b0, b1, b2, b3];
                debug_assert_eq!(crc_internal(&[prefix, &bytes].concat()), !target);
                return bytes;
            }
        }
    }
    panic!("unable to forge CRC suffix");
}

#[test]
fn unlicensed_autodetection_matches() {
    fn with_secondary_crc(crc: u32, cart_type: u8, rom_len: usize) -> Vec<u8> {
        let mut rom = build_rom(rom_len);
        rom[0x147] = cart_type;
        let prefix: Vec<u8> = (0..0x2C).map(|i| (i * 13 + 5) as u8).collect();
        rom[0x184..0x184 + 0x2C].copy_from_slice(&prefix);
        let suffix = forge_crc(&prefix, crc);
        rom[0x184 + 0x2C..0x184 + 0x30].copy_from_slice(&suffix);
        rom
    }

    let cases: [(u32, u8, usize, u8, MbcType); 10] = [
        (0x4FDA_B691, 0x01, 0x8000, 0, MbcType::UnlHitek),
        (0xC7D8_C1DF, 0x01, 0x8000, 0, MbcType::UnlBbd),
        (0x6D1E_A662, 0x01, 0x8000, 0, MbcType::UnlBbd),
        (0x79F3_4594, 0x01, 0x8000, 0, MbcType::UnlGgb81),
        (0x7E8C_539B, 0x01, 0x8000, 0, MbcType::UnlGgb81),
        (0x20D0_92E2, 0x01, 0x8000, 0, MbcType::UnlLiCheng),
        (0xD2B5_7657, 0x00, 0x10000, 0, MbcType::UnlLiCheng),
        (0x6C1D_CF2D, 0x01, 0x8000, 0, MbcType::UnlSintax),
        (0x4FDA_B691, 0x00, 0x8000, 0, MbcType::UnlHitek),
        (0x79F3_4594, 0x00, 0x8000, 0, MbcType::UnlGgb81),
    ];
    for (crc, cart_type, rom_len, marker, expected) in cases {
        let mut rom = with_secondary_crc(crc, cart_type, rom_len);
        rom[0x7FFF] = marker;
        let mut fixture = Fixture::new(rom, metadata(MbcType::AutoDetect, 0, 0));
        fixture.reset();
        fixture.assert(&format!("unl crc {crc:08X}"));
        assert_eq!(fixture.mbc.mbc_type, expected, "crc {crc:08X}");
    }

    // "Fixed" versions fall through to the ordinary cartridge-type mapping.
    for crc in [0xC7D8_C1DFu32, 0x6D1E_A662, 0x6C1D_CF2D] {
        let mut rom = with_secondary_crc(crc, 0x01, 0x8000);
        rom[0x7FFF] = 0x01;
        let mut fixture = Fixture::new(rom, metadata(MbcType::AutoDetect, 0, 0));
        fixture.reset();
        fixture.assert(&format!("fixed crc {crc:08X}"));
        assert_eq!(fixture.mbc.mbc_type, MbcType::Mbc1);
    }

    // Li-Cheng with a matching ROM size but not the fixed type.
    let rom = with_secondary_crc(0x20D0_92E2, 0x00, 0x8000);
    let mut fixture = Fixture::new(rom, metadata(MbcType::AutoDetect, 0, 0));
    fixture.reset();
    assert_eq!(fixture.mbc.mbc_type, MbcType::UnlLiCheng);
    fixture.assert("licheng size match");
}

#[test]
fn wisdom_tree_and_sachen_detection() {
    // Wisdom Tree: zeroed title/logo words and the WISDOM/TREE signature.
    let mut rom = build_rom(0x8000);
    rom[0x147] = 0;
    for i in (0x134..0x14C).step_by(4) {
        rom[i..i + 4].fill(0);
    }
    for i in (0xF0..0x100).step_by(4) {
        rom[i..i + 4].fill(0);
    }
    rom[0x14D] = 0xE7;
    rom[0x400..0x406].copy_from_slice(b"WISDOM");
    rom[0x407..0x40B].copy_from_slice(b"TREE");
    let mut fixture = Fixture::new(rom, metadata(MbcType::AutoDetect, 0, 0));
    fixture.reset();
    assert_eq!(fixture.mbc.mbc_type, MbcType::UnlWisdomTree);
    fixture.assert("wisdom tree");

    let mut rom = build_rom(0x8000);
    rom[0x147] = 1;
    rom[0x104] = 0xCE;
    rom[0x144] = 0xED;
    rom[0x114] = 0x66;
    let mut fixture = Fixture::new(rom, metadata(MbcType::AutoDetect, 0, 0));
    fixture.reset();
    assert_eq!(fixture.mbc.mbc_type, MbcType::UnlSachenMmc1);
    fixture.assert("sachen mmc1");

    let mut rom = build_rom(0x8000);
    rom[0x147] = 1;
    rom[0x184] = 0xCE;
    rom[0x1C4] = 0xED;
    rom[0x194] = 0x66;
    let mut fixture = Fixture::new(rom, metadata(MbcType::AutoDetect, 0, 0));
    fixture.reset();
    assert_eq!(fixture.mbc.mbc_type, MbcType::UnlSachenMmc2);
    fixture.assert("sachen mmc2");
}

fn tama5_select(fixture: &mut Fixture, register: u8) {
    fixture.write(0xA001, register);
}

fn tama5_write(fixture: &mut Fixture, value: u8) {
    fixture.write(0xA000, value);
}

#[test]
fn tama5_rtc_register_protocol() {
    let mut fixture = Fixture::new(build_rom(0x80000), metadata(MbcType::Tama5, 0x80000, 0x20));
    fixture.set_rtc(1_700_000_000);
    fixture.reset();

    // Enable the timer: ADDR_HI = 4 (command page), then ADDR_LO = ENABLE_TIMER.
    tama5_select(&mut fixture, 6);
    tama5_write(&mut fixture, 4);
    tama5_select(&mut fixture, 7);
    tama5_write(&mut fixture, 1);
    fixture.assert("tama5 enable timer");

    // Program minute 0x42 through WRITE_LO/WRITE_HI and the MINUTE_WRITE command.
    tama5_select(&mut fixture, 4);
    tama5_write(&mut fixture, 2);
    tama5_select(&mut fixture, 5);
    tama5_write(&mut fixture, 4);
    tama5_select(&mut fixture, 7);
    tama5_write(&mut fixture, 4);
    fixture.assert("tama5 minute write");

    // Let time pass, then latch and read minutes and hours.
    let time = 1_700_000_000 + 3 * 3600 + 125;
    fixture.set_rtc(time);
    tama5_select(&mut fixture, 7);
    tama5_write(&mut fixture, 6);
    tama5_select(&mut fixture, 0xC);
    let minute = fixture.read(0xA000);
    tama5_select(&mut fixture, 7);
    tama5_write(&mut fixture, 7);
    tama5_select(&mut fixture, 0xC);
    let hour = fixture.read(0xA000);
    fixture.assert("tama5 rtc read");
    assert_ne!(minute, 0xF0);
    assert_ne!(hour, 0xF0);

    // Alarm page toggles.
    tama5_select(&mut fixture, 7);
    tama5_write(&mut fixture, 0x11);
    fixture.assert("tama5 enable alarm");
    tama5_select(&mut fixture, 7);
    tama5_write(&mut fixture, 0x10);
    fixture.assert("tama5 disable alarm");
    tama5_select(&mut fixture, 7);
    tama5_write(&mut fixture, 0x00);
    fixture.assert("tama5 disable timer");
}

#[test]
fn nt_new_split_mode() {
    let mut fixture = Fixture::new(
        build_rom(0x100000),
        metadata(MbcType::UnlNtNew, 0x100000, 0x8000),
    );
    fixture.reset();
    fixture.write(0x1400, 0x00);
    assert!(fixture.mbc.nt_new_state().unwrap().split_mode);
    fixture.assert("nt new split");
    for (low, high) in [(2u8, 3u8), (5, 6), (0, 1), (0xFF, 0x00)] {
        fixture.write(0x2000, low);
        fixture.write(0x2400, high);
        fixture.read(0x4000);
        fixture.read(0x6000);
        fixture.assert(&format!("nt new banks {low:02X}/{high:02X}"));
        fixture.assert_banks("nt new banks");
    }
    fixture.assert_sram("nt new sram");
}

#[test]
fn sachen_unlock_sequences() {
    // MMC1: 0x31 reads of 0x0100 unlock the mapper.
    let mut fixture = Fixture::new(
        build_rom(0x80000),
        metadata(MbcType::UnlSachenMmc1, 0x80000, 0x8000),
    );
    fixture.reset();
    for step in 0..70 {
        fixture.read(0x0100);
        fixture.read(0x0140);
        fixture.read(0x4000);
        fixture.assert(&format!("sachen mmc1 unlock {step}"));
    }
    assert_eq!(
        fixture.mbc.sachen_state().unwrap().locked,
        gb_mbc::GB_SACHEN_UNLOCKED
    );
    fixture.write(0x2000, 0x03);
    fixture.write(0x4000, 0x05);
    fixture.read(0x0000);
    fixture.read(0x4000);
    fixture.assert("sachen mmc1 banks");
    fixture.assert_banks("sachen mmc1 banks");

    // MMC2: the same unlock path plus the 0xC000 lock transition.
    let mut fixture = Fixture::new(
        build_rom(0x80000),
        metadata(MbcType::UnlSachenMmc2, 0x80000, 0x8000),
    );
    fixture.reset();
    fixture.read(0xC000);
    fixture.assert("sachen mmc2 cgb lock");
    for step in 0..140 {
        fixture.read(0x0100);
        fixture.assert(&format!("sachen mmc2 unlock {step}"));
    }
    assert_eq!(
        fixture.mbc.sachen_state().unwrap().locked,
        gb_mbc::GB_SACHEN_UNLOCKED
    );
    fixture.write(0x2000, 0x07);
    fixture.write(0x4000, 0x02);
    fixture.read(0x0040);
    fixture.read(0x4000);
    fixture.assert("sachen mmc2 banks");
    fixture.assert_banks("sachen mmc2 banks");
}

#[test]
fn hitek_and_bbd_reordering() {
    for mbc_type in [MbcType::UnlHitek, MbcType::UnlBbd, MbcType::UnlGgb81] {
        let mut fixture = Fixture::new(build_rom(0x100000), metadata(mbc_type, 0x100000, 0x8000));
        fixture.reset();
        fixture.write(0x2080, 0x03);
        fixture.write(0x2001, 0x04);
        for bank in 0u8..8 {
            fixture.write(0x2000, bank);
            fixture.read(0x4000);
            fixture.read(0x7FFF);
            fixture.assert(&format!("{mbc_type:?} bank {bank}"));
        }
    }
}
