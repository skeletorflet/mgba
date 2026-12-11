//! Facade tests for `src/gb/core.c`.
//!
//! The C differential harness is documented as the crate's seam: `core.c` needs the whole GB
//! machine, SM83 core, scheduler and mapper set, and the ported machine/unit crates already
//! carry that differential coverage. These tests exercise the facade on its own: construction,
//! configuration, overrides and resets across models, ROM/BIOS/save loading, checksums, keys,
//! game info, memory blocks, registers, palettes/SGB controls, channel toggles and state
//! round-trips.

use gb_core::renderer::{GB_LAYER_BACKGROUND, GB_LAYER_OBJ, GB_LAYER_WINDOW};
use gb_core::{
    ChecksumType, CoreCallbacks, CoreConfig, CoreOptions, GbCore, GbModel, MemoryFile, Override, Platform,
    StateExtdata, GB_VIDEO_HORIZONTAL_PIXELS, GB_VIDEO_VERTICAL_PIXELS,
};
use gb_overrides::Model;

fn rom(cgb: u8, sgb: u8, mbc: u8, ram_size: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    rom[0x100] = 0x18;
    rom[0x101] = 0xFE;
    rom[0x104..0x108].copy_from_slice(&[0xCE, 0xED, 0x66, 0x66]);
    rom[0x134..0x13B].copy_from_slice(b"GBTEST\0");
    rom[0x143] = cgb;
    rom[0x146] = sgb;
    rom[0x147] = mbc;
    rom[0x148] = 0x00;
    rom[0x149] = ram_size;
    rom[0x14B] = if sgb == 0x03 { 0x33 } else { 0x00 };
    rom
}

fn core_with(rom_data: &[u8]) -> GbCore {
    let mut core = GbCore::new();
    assert!(core.init());
    assert!(core.load_rom(Box::new(MemoryFile::new(rom_data))));
    core
}

fn model_name(model: Model) -> &'static str {
    match model {
        Model::Dmg => "DMG",
        Model::Sgb => "SGB",
        Model::Mgb => "MGB",
        Model::Sgb2 => "SGB2",
        Model::Cgb => "CGB",
        Model::Scgb => "SCGB",
        Model::Agb => "AGB",
        Model::AutoDetect => "AUTODETECT",
    }
}

#[test]
fn construction_and_static_tables() {
    let mut core = GbCore::new();
    assert!(core.init());
    assert_eq!(core.platform(), gb_core::PlatformKind::Gb);
    assert!(!core.supports_feature(0));
    assert_eq!(core.base_video_size(), (256, 224));
    assert_eq!(core.current_video_size(), (256, 224));
    let _ = (GB_VIDEO_HORIZONTAL_PIXELS, GB_VIDEO_VERTICAL_PIXELS);
    assert_eq!(core.video_scale(), 1);
    // The boot ROM enables the SGB border and the model is still autodetect (SGB bit set).
    assert_eq!(core.screen_regions().len(), 2);
    assert_eq!(core.screen_regions()[0].description, "Screen");
    assert_eq!(core.screen_regions()[1].description, "Border");
    assert_eq!(core.list_video_layers().len(), 3);
    assert_eq!(core.list_audio_channels().len(), 4);
    assert_eq!(core.list_registers().len(), 14);
    assert_eq!(core.audio_sample_rate(), 131_072);
    assert_eq!(core.audio_buffer_size(), 2048);
    assert_eq!(core.rom_size(), 0);
    assert_eq!(core.frame_cycles(), 70_224 * 2);
    assert_eq!(core.frequency(), 0x80_0000);
    assert_eq!(core.timing_frequency(), 0x80_0000);
    assert_eq!(core.checksum(ChecksumType::Crc32), vec![0, 0, 0, 0]);
    assert_eq!(core.checksum(ChecksumType::Md5).len(), 16);
    assert_eq!(core.checksum(ChecksumType::Sha1).len(), 20);

    let callbacks = gb_core::CoreCallbacks {
        video_frame_ended: true,
        ..CoreCallbacks::default()
    };
    core.add_core_callbacks(callbacks);
    assert_eq!(core.core_callbacks(), &[callbacks]);
    core.remove_core_callbacks(&callbacks);
    assert!(core.core_callbacks().is_empty());
    core.add_core_callbacks(callbacks);
    core.clear_core_callbacks();
    assert!(core.core_callbacks().is_empty());
    core.deinit();
}

#[test]
fn reset_across_models() {
    for model in [
        Model::Dmg,
        Model::Sgb,
        Model::Mgb,
        Model::Sgb2,
        Model::Cgb,
        Model::Scgb,
        Model::Agb,
    ] {
        let data = rom(0, 0, 0, 0);
        let mut core = core_with(&data);
        let mut override_ = Override::new(0x1234_5678);
        override_.model = model;
        core.set_override(override_);
        core.reset();
        let final_model = core.machine().expect("machine").system().model;
        // A non-CGB cartridge cannot boot the CGB/SGB boot path: `GBSkipBIOS` falls back to DMG.
        let expected = match model {
            Model::Cgb | Model::Scgb | Model::Agb => GbModel::DMG,
            _ => match model {
                Model::Dmg => GbModel::DMG,
                Model::Sgb => GbModel::SGB,
                Model::Mgb => GbModel::MGB,
                Model::Sgb2 => GbModel::SGB2,
                Model::Cgb => GbModel::CGB,
                Model::Scgb => GbModel::SCGB,
                Model::Agb => GbModel::AGB,
                Model::AutoDetect => GbModel::AUTODETECT,
            },
        };
        assert_eq!(final_model, expected, "{}", model_name(model));
        assert_eq!(core.override_().expect("override").header_crc32, 0x1234_5678);
        assert_eq!(
            core.frame_cycles(),
            if final_model >= GbModel::CGB { 70_224 * 2 } else { 70_224 }
        );
        match final_model {
            GbModel::SGB => assert_eq!(core.frequency(), 0x41_8B1E),
            GbModel::CGB | GbModel::SCGB | GbModel::AGB => assert_eq!(core.frequency(), 0x80_0000),
            _ => assert_eq!(core.frequency(), 0x40_0000),
        }
    }
}

#[test]
fn config_model_selection() {
    let data = rom(0x80, 0x00, 0x01, 0x00);
    let mut core = core_with(&data);
    let mut config = CoreConfig::new(Some("gb"));
    config.set_value("cgb.hybridModel", Some("MGB"));
    core.load_config(&config);
    core.reset();
    assert_eq!(core.machine().expect("machine").system().model, GbModel::MGB);
}

#[test]
fn rom_loading_checksums_and_game_info() {
    let mut data = rom(0x80, 0x00, 0x03, 0x02);
    data[0x13F..0x143].copy_from_slice(b"ABCD");
    data[0x144..0x146].copy_from_slice(b"01");
    data[0x14C] = 7;
    let mut core = core_with(&data);
    core.reset();
    assert_eq!(core.rom_size(), 0x8000);
    assert_eq!(core.checksum(ChecksumType::Crc32), gb_machine::crc32(&data).to_le_bytes());
    assert_eq!(
        core.checksum(ChecksumType::Md5),
        mgba_util::md5::digest(&data)
    );
    assert_eq!(
        core.checksum(ChecksumType::Sha1),
        mgba_util::sha1::digest(&data)
    );
    let info = core.game_info();
    assert_eq!(&info.system, b"DMG\0");
    assert_eq!(&info.title[..6], b"GBTEST");
    assert_eq!(info.version, 7);
    assert!(GbCore::is_rom(&mut MemoryFile::new(&data)));

    core.unload_rom();
    assert_eq!(core.rom_size(), 0);
    assert_eq!(core.checksum(ChecksumType::Md5).len(), 16);
}

#[test]
fn save_loading_and_sram_sizes() {
    let data = rom(0x00, 0x00, 0x03, 0x02);
    let mut core = core_with(&data);
    core.reset();
    let save = vec![0xA5u8; 0x2000];
    assert!(core.load_save(Box::new(MemoryFile::new(&save))));
    {
        let system = core.system().expect("machine");
        assert_eq!(system.sram_size, 0x2000);
        assert_eq!(system.sram[0], 0xA5);
    }
    assert!(core.load_temporary_save(Box::new(MemoryFile::new(&[0x5Au8; 0x2000]))));
    assert_eq!(core.system().expect("machine").sram[0], 0x5A);

    let clone = core.savedata_clone().expect("sram clone");
    assert_eq!(clone, vec![0x5Au8; 0x2000]);
    assert!(core.savedata_restore(&[0x33u8; 0x2000], false));
    assert_eq!(core.system().expect("machine").sram[0], 0x33);
}

#[test]
fn keys_and_registers() {
    let data = rom(0x00, 0x00, 0x00, 0x00);
    let mut core = core_with(&data);
    core.reset();
    core.set_keys(0x0F);
    assert_eq!(core.keys(), 0x0F);
    core.add_keys(0xF0);
    assert_eq!(core.keys(), 0xFF);
    core.clear_keys(0x0F);
    assert_eq!(core.keys(), 0xF0);
    assert_eq!(core.system().expect("machine").key_source, 0xF0);

    for (name, value) in [
        ("a", 0x12),
        ("f", 0xF3),
        ("bc", 0x3456),
        ("de", 0x789A),
        ("hl", 0xBCDE),
        ("sp", 0xFFFE),
        ("pc", 0x150),
        ("af", 0x1234),
    ] {
        assert!(core.write_register(name, value));
        let expected = if name == "f" {
            value & 0xF0
        } else if name == "af" {
            (value & 0xFF00) | (value & 0xF0)
        } else {
            value
        };
        assert_eq!(core.read_register(name), Some(expected), "register {name}");
    }
    assert!(!core.write_register("nope", 0));
    assert!(core.read_register("nope").is_none());
}

#[test]
fn memory_blocks() {
    let data = rom(0x80, 0x00, 0x03, 0x02);
    let mut core = core_with(&data);
    let mut override_ = Override::new(1);
    override_.model = Model::Cgb;
    core.set_override(override_);
    core.reset();

    let blocks = core.list_memory_blocks();
    assert_eq!(blocks.len(), 8);
    assert_eq!(blocks[0].internal_name, "mem");
    let cart = blocks.iter().find(|block| block.id == gb_core::GB_REGION_CART_BANK0).expect("cart");
    assert_eq!(cart.size, 0x8000);
    assert_eq!(cart.max_segment, 1);
    let sram = blocks.iter().find(|block| block.id == gb_core::GB_REGION_EXTERNAL_RAM).expect("sram");
    assert_eq!(sram.size, 0x2000);

    let (cart_data, size) = core.get_memory_block(gb_core::GB_REGION_CART_BANK0).expect("cart data");
    assert_eq!(size, 0x8000);
    assert_eq!(&cart_data[0x100..0x102], &[0x18, 0xFE]);
    let (vram, size) = core.get_memory_block(gb_core::GB_REGION_VRAM).expect("vram");
    assert_eq!(size, 0x2000);
    assert_eq!(vram.len(), 0x4000);
    let (oam, size) = core.get_memory_block(gb_core::GB_BASE_OAM).expect("oam");
    assert_eq!((size, oam.len()), (0xA0, 0xA0));
    assert!(core.get_memory_block(0x1234).is_none());
}

#[test]
fn palettes_sgb_and_channels() {
    let data = rom(0x00, 0x03, 0x00, 0x00);
    let mut core = core_with(&data);
    let mut override_ = Override::new(0x42);
    override_.model = Model::Sgb;
    core.set_override(override_);
    let mut config = CoreConfig::new(Some("gb"));
    config.set_value("gb.pal[0]", Some("1122867"));
    config.set_value("gb.pal[1]", Some("4478310"));
    config.set_value("sgb.borders", Some("1"));
    core.load_config(&config);
    core.set_video_buffer(vec![0u32; 256 * 224], 256);
    core.reset();
    {
        let system = core.system().expect("machine");
        assert_ne!(system.video.dmg_palette[0], 0x7FFF);
        assert_ne!(system.video.dmg_palette[1], 0x56B5);
        assert!(system.video.sgb_borders);
    }
    assert_eq!(core.screen_regions().len(), 2);
    assert_eq!(core.current_video_size(), (256, 224));

    core.enable_video_layer(GB_LAYER_BACKGROUND, false);
    core.enable_video_layer(GB_LAYER_WINDOW, false);
    core.enable_video_layer(GB_LAYER_OBJ, false);
    core.enable_audio_channel(0, false);
    core.enable_audio_channel(3, false);
    core.adjust_video_layer(GB_LAYER_BACKGROUND, 3, -4);
    core.adjust_video_layer(GB_LAYER_WINDOW, -5, 6);
    core.adjust_video_layer(GB_LAYER_OBJ, 7, -8);
    {
        let control = core.renderer_control().borrow();
        assert!(control.disable_bg && control.disable_win && control.disable_obj);
        assert_eq!((control.offset_scx, control.offset_scy), (3, -4));
        assert_eq!((control.offset_wx, control.offset_wy), (-5, 6));
        assert_eq!((control.obj_offset_x, control.obj_offset_y), (7, -8));
    }
    assert!(core.audio_channel_disabled(0));
    assert!(core.audio_channel_disabled(3));
    assert!(!core.audio_channel_disabled(1));
    core.set_audio_buffer_size(1024);
    assert_eq!(core.audio_buffer_size(), 1024);
}

#[test]
fn state_round_trip() {
    let data = rom(0x80, 0x00, 0x03, 0x02);
    let mut core = core_with(&data);
    let mut override_ = Override::new(0xDEAD_BEEF);
    override_.model = Model::Cgb;
    core.set_override(override_);
    core.reset();
    core.set_keys(0xF7);
    for _ in 0..3 {
        core.run_frame();
    }
    let saved = core.save_state();
    assert!(!saved.is_empty());
    assert!(saved.len() <= gb_core::STATE_SIZE);
    assert!(core.load_state(&saved), "own state loads");

    let mut control = core_with(&data);
    let mut override_ = Override::new(0xDEAD_BEEF);
    override_.model = Model::Cgb;
    control.set_override(override_);
    control.reset();
    control.set_keys(0xF7);
    for _ in 0..3 {
        control.run_frame();
    }
    let before = control.save_state();
    assert_eq!(saved, before, "deterministic frames");
    assert!(control.load_state(&saved));
    assert_eq!(control.save_state(), before);

    assert!(!core.load_state(&[0, 1, 2, 3]));
    let mut truncated = saved.clone();
    truncated.truncate(8);
    assert!(!core.load_state(&truncated));
}

#[test]
fn extra_state_and_platform_files() {
    let mut core = GbCore::new();
    assert!(core.init());
    let mut extdata = StateExtdata::new();
    extdata.put(0x40, vec![1, 2, 3]);
    assert!(extdata.contains(0x40));
    assert_eq!(extdata.get(0x40), Some(&[1, 2, 3][..]));
    assert!(core.load_extra_state(&extdata));
    core.save_extra_state(&mut extdata);

    struct Files;
    impl Platform for Files {
        fn open_file(&self, path: &str) -> Option<Box<dyn gb_core::File>> {
            (path == "rom.gb").then(|| Box::new(MemoryFile::new(&[1, 2, 3])) as Box<dyn gb_core::File>)
        }
    }
    let platform = Files;
    let mut file = platform.open_file("rom.gb").expect("file");
    assert_eq!(file.size(), 3);
    assert!(platform.open_file("missing").is_none());
}

#[test]
fn options_and_reload() {
    let data = rom(0x00, 0x00, 0x00, 0x00);
    let mut core = core_with(&data);
    let opts = CoreOptions {
        mute: true,
        volume: 0x80,
        frameskip: 2,
        ..CoreOptions::default()
    };
    core.set_options(opts);
    assert!(core.options().mute);
    assert_eq!(core.system().expect("machine").audio.master_volume, 0);
    assert_eq!(core.system().expect("machine").video.frameskip, 2);

    let mut config = CoreConfig::new(Some("gb"));
    config.set_value("mute", Some("0"));
    config.set_value("volume", Some("100"));
    config.set_value("frameskip", Some("5"));
    config.set_value("allowOpposingDirections", Some("0"));
    core.reload_config_option(Some("mute"), Some(&config));
    core.reload_config_option(Some("volume"), Some(&config));
    core.reload_config_option(Some("frameskip"), Some(&config));
    core.reload_config_option(Some("allowOpposingDirections"), Some(&config));
    assert_eq!(core.options().volume, 100);
    assert_eq!(core.system().expect("machine").audio.master_volume, 100);
    assert_eq!(core.system().expect("machine").video.frameskip, 5);
    assert!(!core.system().expect("machine").allow_opposing_directions);
    core.reload_config_option(None, None);
    assert_eq!(core.options().frameskip, 5);
}
