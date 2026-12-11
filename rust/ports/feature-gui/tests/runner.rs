//! Behavioral tests for the run loop against a fake core and fake hooks.

use std::collections::BTreeMap;

use cheats::{Cheat, CheatDevice, CheatType, Memory, MemoryBlock};
use core_config::CoreConfig;
use core_input::InputMap;
use feature_gui::cheats::apply_cheats;
use feature_gui::config::{
    ConfigItem, ConfigMenu, Variant, last_directory, last_game, preselect_game, record_recent,
    restore_current_path, runner_config,
};
use feature_gui::remap::GuiInputKeys;
use feature_gui::runner::{
    Autosave, FpsCounter, FrameCounter, FrameInput, FrameTick, GBA_LUX_LEVELS, GUI_KEY_IDS,
    GuiRunner, LuminanceSource, Overlay, PauseOutcome, Platform, RUNNER_COMMAND_MASK,
    RunnerCommand, RunnerCore, RunnerHooks, SAVESTATE_METADATA, SAVESTATE_RTC, SAVESTATE_SAVEDATA,
    SAVESTATE_SCREENSHOT, SCREENSHOT_INVALID, SCREENSHOT_VALID, command_state, gui_platform_info,
    invalidate_screenshot, load_input_maps, pause_draw_frames, runner_state, save_key_sources,
    screenshot_valid, test_extensions,
};

#[derive(Default)]
struct FakeCore {
    calls: Vec<String>,
    platform: Platform,
    keys: u16,
    saves: Vec<(u32, u32)>,
    loads: Vec<(u32, u32)>,
    screenshots: u32,
    resets: u32,
    reloads: Vec<(String, bool)>,
    core_config: BTreeMap<String, u32>,
    luminance: Option<LuminanceSource>,
    buffer_saves: Vec<u32>,
}

impl FakeCore {
    fn new(platform: Platform) -> Self {
        Self {
            platform,
            ..Self::default()
        }
    }

    fn call(&mut self, name: impl Into<String>) {
        self.calls.push(name.into());
    }
}

impl RunnerCore for FakeCore {
    fn set_keys(&mut self, keys: u16) {
        self.call("set_keys");
        self.keys = keys;
    }

    fn run_frame(&mut self) {
        self.call("run_frame");
    }

    fn reset(&mut self) {
        self.call("reset");
        self.resets += 1;
    }

    fn platform(&self) -> Platform {
        self.platform
    }

    fn save_state(&mut self, slot: u32, flags: u32) {
        self.call(format!("save_state {slot} {flags}"));
        self.saves.push((slot, flags));
    }

    fn save_state_buffer(&mut self, buffer: &mut Vec<u8>, flags: u32) {
        self.call("save_state_buffer");
        buffer.clear();
        buffer.extend_from_slice(&flags.to_le_bytes());
        self.buffer_saves.push(flags);
    }

    fn load_state(&mut self, slot: u32, flags: u32) {
        self.call(format!("load_state {slot} {flags}"));
        self.loads.push((slot, flags));
    }

    fn take_screenshot(&mut self) {
        self.call("take_screenshot");
        self.screenshots += 1;
    }

    fn reload_config_option(&mut self, key: &str, config: Option<&CoreConfig>) {
        self.call(format!("reload {key} {}", config.is_some()));
        self.reloads.push((key.to_owned(), config.is_some()));
    }

    fn set_core_config_uint(&mut self, key: &str, value: u32) {
        self.call(format!("core_config {key}={value}"));
        self.core_config.insert(key.to_owned(), value);
    }

    fn set_luminance_source(&mut self, source: &LuminanceSource) {
        self.call("set_luminance_source");
        self.luminance = Some(*source);
    }

    fn unload_rom(&mut self) {
        self.call("unload_rom");
    }

    fn autoload(&mut self) {
        self.call("autoload");
    }

    fn load_foreign_config(&mut self, _config: &CoreConfig) {
        self.call("load_foreign_config");
    }
}

#[derive(Default)]
struct FakeHooks {
    calls: Vec<String>,
    keys: u16,
    limiter: Vec<bool>,
    overlays: Vec<Overlay>,
    running: bool,
}

impl FakeHooks {
    fn call(&mut self, name: impl Into<String>) {
        self.calls.push(name.into());
    }
}

impl RunnerHooks for FakeHooks {
    fn running(&mut self) -> bool {
        self.running
    }
    fn setup(&mut self) {
        self.call("setup");
    }
    fn teardown(&mut self) {
        self.call("teardown");
    }
    fn game_loaded(&mut self) {
        self.call("game_loaded");
    }
    fn game_unloaded(&mut self) {
        self.call("game_unloaded");
    }
    fn prepare_for_frame(&mut self) {
        self.call("prepare_for_frame");
    }
    fn draw_frame(&mut self, faded: bool) {
        self.call(format!("draw_frame {faded}"));
    }
    fn draw_start(&mut self) {
        self.call("draw_start");
    }
    fn draw_end(&mut self) {
        self.call("draw_end");
    }
    fn gui_prepare(&mut self) {
        self.call("gui_prepare");
    }
    fn gui_finish(&mut self) {
        self.call("gui_finish");
    }
    fn draw_overlay(&mut self, overlay: Overlay) {
        self.call("draw_overlay");
        self.overlays.push(overlay);
    }
    fn paused(&mut self) {
        self.call("paused");
    }
    fn unpaused(&mut self) {
        self.call("unpaused");
    }
    fn increment_screen_mode(&mut self) {
        self.call("increment_screen_mode");
    }
    fn set_frame_limiter(&mut self, limit: bool) {
        self.call(format!("set_frame_limiter {limit}"));
        self.limiter.push(limit);
    }
    fn poll_game_input(&mut self) -> u16 {
        self.call("poll_game_input");
        self.keys
    }
}

fn runner() -> GuiRunner<FakeCore, FakeHooks> {
    GuiRunner::new(FakeCore::new(Platform::Gba), FakeHooks::default())
}

fn key(input: u32) -> u32 {
    1 << input
}

#[test]
fn begin_session_wires_callbacks_and_options() {
    let mut config = runner_config(None, false);
    config.set_int_value("autoload", 1);
    config.set_int_value("showOSD", 0);
    let mut runner = runner();
    runner.begin_session(&config);

    assert_eq!(
        runner.core.calls,
        vec![
            "set_luminance_source",
            "load_foreign_config",
            "autoload",
            "reset",
            "load_state 0 9",
        ]
    );
    assert_eq!(runner.hooks.calls, vec!["setup", "game_loaded"]);
    assert_eq!(
        runner.core.loads,
        vec![(0, SAVESTATE_SCREENSHOT | SAVESTATE_RTC)]
    );
    assert!(runner.options.autoload);
    assert!(!runner.options.show_osd);
    assert!(runner.core.luminance.is_some());
}

#[test]
fn frame_cancel_stops_before_the_core_runs() {
    let mut config = runner_config(None, false);
    let mut runner = runner();
    let outcome = runner.frame(
        FrameInput {
            gui_keys: key(feature_gui::runner::GUI_INPUT_CANCEL),
            ..FrameInput::default()
        },
        &mut config,
    );
    assert!(outcome.cancelled);
    assert!(runner.core.calls.is_empty());
}

#[test]
fn frame_actions_follow_the_c_order() {
    let mut config = runner_config(None, false);
    let mut runner = runner();
    runner.hooks.keys = 0x1234;

    for _ in 0..12 {
        runner.frame(
            FrameInput {
                gui_keys: key(feature_gui::runner::M_GUI_INPUT_INCREASE_BRIGHTNESS),
                ..FrameInput::default()
            },
            &mut config,
        );
    }
    assert_eq!(runner.luminance.lux_level, 10);
    assert_eq!(
        LuminanceSource { lux_level: 0 }.read_luminance(),
        0xFF - 0x16
    );
    assert_eq!(
        LuminanceSource { lux_level: 10 }.read_luminance(),
        (0xFF - (0x16 + GBA_LUX_LEVELS[9])) as u8
    );
    for _ in 0..3 {
        runner.frame(
            FrameInput {
                gui_keys: key(feature_gui::runner::M_GUI_INPUT_DECREASE_BRIGHTNESS),
                ..FrameInput::default()
            },
            &mut config,
        );
    }
    assert_eq!(runner.luminance.lux_level, 7);

    let mut runner = self::runner();
    let outcome = runner.frame(
        FrameInput {
            gui_keys: key(feature_gui::runner::M_GUI_INPUT_SCREEN_MODE)
                | key(feature_gui::runner::M_GUI_INPUT_SCREENSHOT),
            ..FrameInput::default()
        },
        &mut config,
    );
    assert!(!outcome.cancelled);
    assert_eq!(runner.core.screenshots, 1);
    assert!(
        runner
            .hooks
            .calls
            .contains(&"increment_screen_mode".to_owned())
    );
    assert_eq!(runner.core.keys, 0);

    let outcome = runner.frame(
        FrameInput {
            gui_keys: key(feature_gui::runner::M_GUI_INPUT_MUTE_TOGGLE),
            ..FrameInput::default()
        },
        &mut config,
    );
    assert!(outcome.mute_toggle);
    assert!(runner.options.mute);
    assert_eq!(config.get_uint_value("mute"), Some(1));
    assert!(runner.core.reloads.contains(&("mute".to_owned(), true)));
}

#[test]
fn fast_forward_toggles_limiter_and_fast_forward_mute() {
    let mut config = runner_config(None, false);
    config.set_uint_value("fastForwardMute", 1);
    let mut runner = runner();
    runner.options = feature_gui::runner::RuntimeOptions::load(&config);
    let toggle = key(feature_gui::runner::M_GUI_INPUT_FAST_FORWARD_TOGGLE);
    let held = key(feature_gui::runner::M_GUI_INPUT_FAST_FORWARD_HELD);

    let outcome = runner.frame(
        FrameInput {
            gui_keys: toggle,
            ..FrameInput::default()
        },
        &mut config,
    );
    assert!(outcome.fast_forwarding);
    assert_eq!(runner.hooks.limiter, vec![false]);
    assert_eq!(runner.core.core_config.get("mute"), Some(&1));
    assert_eq!(
        runner.core.reloads.last(),
        Some(&("mute".to_owned(), false))
    );

    runner.frame(
        FrameInput {
            gui_keys: toggle,
            held_keys: held,
            ..FrameInput::default()
        },
        &mut config,
    );
    assert_eq!(runner.hooks.limiter, vec![false, false]);

    let outcome = runner.frame(FrameInput::default(), &mut config);
    assert!(!outcome.fast_forwarding);
    assert_eq!(runner.hooks.limiter, vec![false, false, true]);
    assert_eq!(runner.core.core_config.get("mute"), Some(&0));
    assert_eq!(
        runner.core.reloads.last(),
        Some(&("mute".to_owned(), false))
    );
}

#[test]
fn mute_toggle_suppresses_fast_forward_mute_that_frame() {
    let mut config = runner_config(None, false);
    config.set_uint_value("fastForwardMute", 1);
    let mut runner = runner();
    runner.options = feature_gui::runner::RuntimeOptions::load(&config);
    let gui_keys = key(feature_gui::runner::M_GUI_INPUT_MUTE_TOGGLE)
        | key(feature_gui::runner::M_GUI_INPUT_FAST_FORWARD_TOGGLE);
    let outcome = runner.frame(
        FrameInput {
            gui_keys,
            ..FrameInput::default()
        },
        &mut config,
    );
    assert!(outcome.fast_forwarding);
    assert!(outcome.mute_toggle);
    assert!(!runner.core.core_config.contains_key("mute"));
    assert_eq!(runner.core.reloads.len(), 1);
    assert_eq!(runner.core.reloads[0], ("mute".to_owned(), true));
}

#[test]
fn overlay_follows_show_osd_and_fps_options() {
    let mut config = runner_config(None, false);
    config.set_int_value("showOSD", 1);
    config.set_int_value("fpsCounter", 1);
    config.set_int_value("mute", 1);
    let mut runner = runner();
    runner.options = feature_gui::runner::RuntimeOptions::load(&config);
    for frame in 0..30 {
        runner.frame(
            FrameInput {
                now: (frame as i64 + 1) * 16_666,
                ..FrameInput::default()
            },
            &mut config,
        );
    }
    let overlay = *runner.hooks.overlays.last().unwrap();
    assert!(overlay.fps.is_some());
    assert!(overlay.muted);
    assert!(!overlay.fast_forward);
    assert!(runner.fps.fps > 0.0);

    runner.options.show_osd = false;
    runner.options.draw_fps = false;
    let before = runner.hooks.overlays.len();
    runner.frame(FrameInput::default(), &mut config);
    assert_eq!(runner.hooks.overlays.len(), before);
}

#[test]
fn frame_counter_schedules_fps_and_autosave() {
    let mut counter = FrameCounter::default();
    let mut ticks = Vec::new();
    for _ in 0..600 {
        ticks.push(counter.advance(false));
    }
    assert!(ticks[29].fps_check);
    assert!(!ticks[29].autosave);
    assert!(ticks[599].autosave);
    assert!(!ticks[599].wrapped);

    let mut counter = FrameCounter::default();
    let mut tick = FrameTick::default();
    for _ in 0..1200 {
        tick = counter.advance(true);
    }
    assert!(tick.autosave);
    assert_eq!(counter.frame, 1200);

    let mut counter = FrameCounter::default();
    let mut tick = FrameTick::default();
    for _ in 0..30 * 600 {
        tick = counter.advance(false);
    }
    assert!(tick.wrapped);
    assert_eq!(counter.frame, 0);
}

#[test]
fn fps_counter_rolls_and_resets() {
    let mut fps = FpsCounter::new();
    assert!(!fps.check(1_000_000));
    assert_eq!(fps.fps, 30.0);
    assert!(!fps.check(2_000_000));
    assert!(!fps.check(3_000_000));
    assert!(!fps.check(4_000_000));
    assert_eq!(fps.deltas.len(), 4);
    assert_eq!(fps.total_delta, 4_000_000);
    assert!((fps.fps - 30.0).abs() < 1e-4);
    assert!(!fps.check(5_000_000));
    assert_eq!(fps.deltas.len(), 4);
    assert_eq!(fps.total_delta, 4_000_000);
    assert!(fps.check(5_000_000 + 0x8000_0000));
    assert!(fps.deltas.len() <= 1);
}

#[test]
fn pause_commands_dispatch_to_the_core() {
    let mut runner = runner();
    let save = runner_state(3) | RunnerCommand::SaveState.value();
    runner.screenshot_id = 3 | SCREENSHOT_VALID;
    assert_eq!(runner.pause_command(save), PauseOutcome::Continue);
    assert!(!screenshot_valid(runner.screenshot_id, 3));
    assert_eq!(
        runner.core.saves,
        vec![(
            3,
            SAVESTATE_SCREENSHOT | SAVESTATE_SAVEDATA | SAVESTATE_RTC | SAVESTATE_METADATA
        )]
    );
    assert_eq!(command_state(save), 3);

    let load = runner_state(5) | RunnerCommand::LoadState.value();
    runner.pause_command(load);
    assert_eq!(
        runner.core.loads,
        vec![(5, SAVESTATE_SCREENSHOT | SAVESTATE_RTC)]
    );

    let before = runner.core.screenshots;
    runner.pause_command(RunnerCommand::Screenshot.value());
    assert_eq!(runner.core.screenshots, before + 1);

    runner.pause_command(RunnerCommand::Reset.value());
    assert_eq!(runner.core.resets, 1);
    assert_eq!(
        runner.pause_command(RunnerCommand::Exit.value()),
        PauseOutcome::Exit
    );
    assert_eq!(
        runner.pause_command(RunnerCommand::Config.value()),
        PauseOutcome::Config
    );
    assert_eq!(
        runner.pause_command(RunnerCommand::Cheats.value()),
        PauseOutcome::Cheats
    );
    assert_eq!(
        runner.pause_command(RunnerCommand::Continue.value()),
        PauseOutcome::Continue
    );
    assert_eq!(runner.pause_command(0), PauseOutcome::Continue);
    assert_eq!(
        RunnerCommand::from_data(1 | (7 << 16)),
        Some(RunnerCommand::Continue)
    );
    assert_eq!(RunnerCommand::from_data(99), None);
    assert_eq!(RunnerCommand::Continue.value() & !RUNNER_COMMAND_MASK, 0);
}

#[test]
fn screenshot_cache_tracks_validity() {
    let mut cached = 2;
    assert!(!screenshot_valid(cached, 2));
    cached |= 2 | SCREENSHOT_VALID;
    assert!(screenshot_valid(cached, 2));
    invalidate_screenshot(&mut cached);
    assert!(!screenshot_valid(cached, 2));
    assert!(cached & SCREENSHOT_INVALID != 0);
}

#[test]
fn autosave_uses_the_configured_route() {
    let mut config = runner_config(None, false);
    config.set_int_value("autosave", 1);
    let mut runner = runner();
    let mut autosave = Autosave::default();
    autosave.try_save(&config, &mut runner.core);
    assert_eq!(
        runner.core.saves,
        vec![(0, SAVESTATE_SAVEDATA | SAVESTATE_RTC | SAVESTATE_METADATA)]
    );

    let mut threaded = Autosave {
        threaded: true,
        ..Autosave::default()
    };
    threaded.try_save(&config, &mut runner.core);
    assert!(threaded.pending);
    assert_eq!(
        threaded.buffer,
        (SAVESTATE_SAVEDATA | SAVESTATE_RTC | SAVESTATE_METADATA)
            .to_le_bytes()
            .to_vec()
    );
    assert_eq!(
        runner.core.buffer_saves,
        vec![SAVESTATE_SAVEDATA | SAVESTATE_RTC | SAVESTATE_METADATA]
    );

    config.set_int_value("autosave", 0);
    let mut disabled = Autosave::default();
    disabled.try_save(&config, &mut runner.core);
    assert_eq!(runner.core.saves.len(), 1);
}

#[test]
fn unpause_reloads_core_options() {
    let mut config = runner_config(None, false);
    let mut runner = runner();
    runner.core.platform = Platform::Gb;
    config.set_int_value("showOSD", 0);
    config.set_int_value("autoload", 1);
    runner.options.show_osd = true;
    runner.options.autoload = false;
    runner.unpause(&config);
    assert!(runner.hooks.calls.contains(&"unpaused".to_owned()));
    assert!(!runner.options.show_osd);
    assert!(!runner.options.autoload);
    assert!(
        runner
            .core
            .reloads
            .iter()
            .any(|(key, _)| key == "threadedVideo.flushScanline")
    );
    assert!(runner.core.reloads.iter().any(|(key, _)| key == "gb.pal"));
}

#[test]
fn end_session_saves_unloads_and_tears_down() {
    let mut config = runner_config(None, false);
    config.set_int_value("autosave", 1);
    let mut runner = runner();
    runner.end_session(&config);
    assert_eq!(
        runner.core.saves,
        vec![(0, SAVESTATE_SAVEDATA | SAVESTATE_RTC | SAVESTATE_METADATA)]
    );
    assert_eq!(
        runner.hooks.calls.last().map(String::as_str),
        Some("teardown")
    );
    assert!(runner.hooks.calls.contains(&"game_unloaded".to_owned()));
    assert!(runner.core.calls.contains(&"unload_rom".to_owned()));
}

#[test]
fn file_extensions_match_the_c_filter() {
    for name in ["game.gba", "game.gb", "noext", "dir.v1/file"] {
        assert!(test_extensions(name), "{name}");
    }
    for name in [
        "save.sav",
        "shot.png",
        "config.ini",
        "codes.cheats",
        "state.ss",
        "state.ss1",
        "state.ss2",
    ] {
        assert!(!test_extensions(name), "{name}");
    }
}

#[test]
fn pause_redraw_loop_stops_after_held_keys_are_released() {
    let polls = [1u32, 1, 0];
    let mut index = 0;
    let mut draws = 0;
    let frames = pause_draw_frames(
        || {
            let value = polls[index.min(polls.len() - 1)];
            index += 1;
            value
        },
        || draws += 1,
    );
    assert_eq!(frames, 2);
    assert_eq!(draws, 2);

    let frames = pause_draw_frames(|| 1, || {});
    assert_eq!(frames, 30);
}

#[test]
fn gui_key_info_matches_the_c_table() {
    assert_eq!(GUI_KEY_IDS[0], Some("Select"));
    assert_eq!(GUI_KEY_IDS[7], None);
    assert_eq!(GUI_KEY_IDS[14], Some("Mute (toggle)"));
    let info = gui_platform_info();
    assert_eq!(info.platform_name, "gui");
    assert_eq!(info.n_keys(), 32);
    assert_eq!(info.key_ids[0], "Select");
    assert_eq!(info.key_ids[7], "");
}

#[test]
fn recents_and_defaults_round_trip() {
    let config = runner_config(None, true);
    assert_eq!(config.defaults().get(None, "volume"), Some("256"));
    assert_eq!(
        config.defaults().get(None, "idleOptimization"),
        Some("detect")
    );
    assert_eq!(config.defaults().get(None, "autosave"), Some("1"));
    assert_eq!(config.get_uint_value("volume"), Some(0x100));
    assert_eq!(config.get_uint_value("showOSD"), Some(1));

    let dir = std::env::temp_dir().join("mgba-feature-gui-tests");
    std::fs::create_dir_all(&dir).unwrap();
    let mut config = runner_config(None, false);
    record_recent(&mut config, &dir.to_string_lossy(), "C:/roms/game.gba");
    assert_eq!(
        last_directory(&config),
        Some(dir.to_string_lossy().as_ref())
    );
    assert_eq!(last_game(&config), Some("C:/roms/game.gba"));
    assert_eq!(preselect_game(last_game(&config)), Some("game.gba"));
    let mut current = String::from("unchanged");
    assert!(restore_current_path(&config, &mut current));
    assert_eq!(current, dir.to_string_lossy());

    config.set_value("lastDirectory", Some("Z:/does/not/exist"));
    assert!(!restore_current_path(&config, &mut current));
    assert_eq!(preselect_game(None), None);
    assert_eq!(preselect_game(Some("no-slash")), None);
}

#[test]
fn config_items_with_extra_options_load_and_save() {
    let extra = [
        ConfigItem {
            title: "Extra".to_owned(),
            data: Variant::Str("extra".to_owned()),
            state: 0,
            valid_states: Some(vec![Some("Off".to_owned()), Some("On".to_owned())]),
            state_mappings: None,
        },
        ConfigItem {
            title: "Mapped".to_owned(),
            data: Variant::Str("mapped".to_owned()),
            state: 0,
            valid_states: Some(vec![Some("A".to_owned()), Some("B".to_owned())]),
            state_mappings: Some(vec![Variant::Void, Variant::Str("mapped-b".to_owned())]),
        },
    ];
    let mut config = runner_config(None, false);
    config.set_uint_value("extra", 1);
    config.set_value("mapped", Some("mapped-b"));
    let mut menu = ConfigMenu::new(None, &extra);
    menu.load_states(&config);
    let extra_item = menu
        .items
        .iter()
        .find(|item| item.title == "Extra")
        .unwrap();
    assert_eq!(extra_item.state, 1);
    let mapped = menu
        .items
        .iter()
        .find(|item| item.title == "Mapped")
        .unwrap();
    assert_eq!(mapped.state, 1);
    menu.save(&mut config);
    assert_eq!(config.get_uint_value("extra"), Some(1));
    assert_eq!(config.get_value("mapped"), Some("mapped-b"));

    for item in &mut menu.items {
        if item.title == "Mapped" {
            item.state = 0;
        }
    }
    menu.save(&mut config);
    assert_eq!(config.get_value("mapped"), None);
}

#[test]
fn input_maps_load_and_save_through_the_configuration() {
    let mut config = runner_config(None, false);
    let game_info = core_input::PlatformInfo::new("game", ["A", "B"]);
    let gui_info = gui_platform_info();
    let mut game = InputMap::new(game_info.clone());
    let mut gui = InputMap::new(gui_info.clone());
    game.bind_key(1, 4, 0);
    game.bind_key(1, 5, 1);
    gui.bind_key(1, 6, 0);
    gui.bind_key(1, 7, 3);
    save_key_sources(
        &mut config,
        &gui,
        &game,
        &[GuiInputKeys {
            name: "Pad".to_owned(),
            id: 1,
            key_names: Vec::new(),
        }],
    );
    let mut loaded_game = InputMap::new(game_info);
    let mut loaded_gui = InputMap::new(gui_info);
    load_input_maps(
        &config,
        &mut loaded_gui,
        Some(&mut loaded_game),
        &[GuiInputKeys {
            name: "Pad".to_owned(),
            id: 1,
            key_names: Vec::new(),
        }],
    );
    assert_eq!(loaded_game.query_binding(1, 0), 4);
    assert_eq!(loaded_game.query_binding(1, 1), 5);
    assert_eq!(loaded_gui.query_binding(1, 0), 6);
    assert_eq!(loaded_gui.query_binding(1, 3), 7);
}

#[derive(Default)]
struct FakeMemory {
    bytes: Vec<u8>,
    segments: usize,
}

impl FakeMemory {
    fn index(address: u32) -> usize {
        (address & 0xFFFF) as usize
    }
    fn ensure(&mut self, index: usize) {
        if self.bytes.len() <= index {
            self.bytes.resize(index + 1, 0);
        }
    }
}

impl Memory for FakeMemory {
    fn read8(&mut self, address: u32) -> u8 {
        self.bytes.get(Self::index(address)).copied().unwrap_or(0)
    }
    fn read16(&mut self, address: u32) -> u16 {
        u16::from(self.read8(address)) | (u16::from(self.read8(address + 1)) << 8)
    }
    fn read32(&mut self, address: u32) -> u32 {
        u32::from(self.read16(address)) | (u32::from(self.read16(address + 2)) << 16)
    }
    fn write8(&mut self, address: u32, value: u8) {
        let index = Self::index(address);
        self.ensure(index);
        self.bytes[index] = value;
    }
    fn write16(&mut self, address: u32, value: u16) {
        self.write8(address, value as u8);
        self.write8(address + 1, (value >> 8) as u8);
    }
    fn write32(&mut self, address: u32, value: u32) {
        self.write16(address, value as u16);
        self.write16(address + 2, (value >> 16) as u16);
    }
    fn memory_block(&mut self, _address: u32) -> Option<MemoryBlock> {
        self.segments += 1;
        Some(MemoryBlock {
            start: 0,
            size: 0x10000,
            max_segment: 1,
        })
    }
}

#[test]
fn apply_cheats_writes_enabled_sets_to_memory() {
    let mut device = CheatDevice::gba();
    let mut set = device.create_set(Some("write"));
    set.data.list.push(Cheat {
        type_: CheatType::Assign,
        width: 1,
        address: 0x10,
        operand: 0x42,
        repeat: 1,
        ..Cheat::default()
    });
    device.add_set(set);
    let mut memory = FakeMemory::default();
    apply_cheats(&mut device, &mut memory);
    assert_eq!(memory.bytes.get(0x10), Some(&0x42));

    device.sets[0].data.enabled = false;
    memory.bytes[0x10] = 0;
    apply_cheats(&mut device, &mut memory);
    assert_eq!(memory.bytes.get(0x10), Some(&0));
}
