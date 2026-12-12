//! Unit tests for the Game Boy seams the UI drives: `GBYankROM` and the Pocket Cam source.

use gb_machine::vfs::MemoryFile;
use gb_machine::{CameraFrame, ColorFormat, GbSystem, MbcType};
use gb_mbc::MbcHost;

fn load_rom(system: &mut GbSystem) {
    let mut rom = vec![0u8; 0x8000];
    rom[0] = 0xAB;
    // MBC1, 32 KiB ROM, no RAM.
    rom[0x147] = 1;
    rom[0x148] = 0;
    rom[0x149] = 0;
    assert!(system.load_rom(Box::new(MemoryFile::new(&rom))));
}

#[test]
fn yank_hides_the_mapper_and_reset_restores_it() {
    let mut system = GbSystem::new();
    load_rom(&mut system);
    assert_eq!(system.mbc.mbc_type, MbcType::Mbc1);
    assert_eq!(system.with_memory(|bus, host| bus.cpu_load8(host, 0)), 0xAB);

    system.yank_rom();
    assert_eq!(system.yanked_rom_size, 0x8000);
    assert_eq!(system.yanked_mbc, MbcType::Mbc1);
    assert_eq!(system.rom_size, 0);
    assert_eq!(system.mbc.mbc_type, MbcType::None);
    // `GBSetActiveRegion` points the CPU at the yank buffer while `romSize` is zero.
    assert_eq!(system.with_memory(|bus, host| bus.cpu_load8(host, 0)), 0xFF);

    system.reset();
    assert_eq!(system.yanked_rom_size, 0);
    assert_eq!(system.rom_size, 0x8000);
    assert_eq!(system.mbc.mbc_type, MbcType::Mbc1);
    assert_eq!(system.with_memory(|bus, host| bus.cpu_load8(host, 0)), 0xAB);
}

#[test]
fn camera_frame_is_injected_and_cleared() {
    let mut system = GbSystem::new();
    assert!(!MbcHost::has_camera(&system));
    assert!(MbcHost::request_camera_image(&mut system).is_none());

    let data = vec![0x5Au8; 128 * 112 * 4];
    system.set_camera_image(data.clone(), 128, ColorFormat::Xrgb8, 128, 112);

    assert_eq!(
        system.camera_image(),
        Some(&CameraFrame {
            data: data.clone(),
            stride: 128,
            format: ColorFormat::Xrgb8,
            width: 128,
            height: 112,
        })
    );
    assert!(MbcHost::has_camera(&system));
    let image = MbcHost::request_camera_image(&mut system).expect("requested image");
    assert_eq!(image.data, data);
    assert_eq!(image.stride, 128);
    assert_eq!(image.format, ColorFormat::Xrgb8);

    system.clear_camera_image();
    assert!(!MbcHost::has_camera(&system));
    assert!(MbcHost::request_camera_image(&mut system).is_none());
}
