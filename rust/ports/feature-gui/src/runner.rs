//! Port of the run loop and callback plumbing in `src/feature/gui/gui-runner.c`.
//!
//! The C file mixes the emulator core, the platform GUI and the menu stack. This port keeps
//! the observable sequencing (input actions, frame limiter, OSD, autosave, pause commands)
//! behind two traits so a fake core can observe every call without a GUI.

use std::collections::VecDeque;

use core_config::CoreConfig;
use core_input::{InputMap, PlatformInfo};

use crate::config::runner_config;
use crate::remap::{GuiInputKeys, save_input_maps};

/// `GUI_INPUT_MAX`.
pub const GUI_INPUT_MAX: usize = 0x20;
/// `GUI_INPUT_USER_START`.
pub const GUI_INPUT_USER_START: u32 = 0x8;

/// `mGUI_INPUT_INCREASE_BRIGHTNESS`.
pub const M_GUI_INPUT_INCREASE_BRIGHTNESS: u32 = GUI_INPUT_USER_START;
/// `mGUI_INPUT_DECREASE_BRIGHTNESS`.
pub const M_GUI_INPUT_DECREASE_BRIGHTNESS: u32 = GUI_INPUT_USER_START + 1;
/// `mGUI_INPUT_SCREEN_MODE`.
pub const M_GUI_INPUT_SCREEN_MODE: u32 = GUI_INPUT_USER_START + 2;
/// `mGUI_INPUT_SCREENSHOT`.
pub const M_GUI_INPUT_SCREENSHOT: u32 = GUI_INPUT_USER_START + 3;
/// `mGUI_INPUT_FAST_FORWARD_HELD`.
pub const M_GUI_INPUT_FAST_FORWARD_HELD: u32 = GUI_INPUT_USER_START + 4;
/// `mGUI_INPUT_FAST_FORWARD_TOGGLE`.
pub const M_GUI_INPUT_FAST_FORWARD_TOGGLE: u32 = GUI_INPUT_USER_START + 5;
/// `mGUI_INPUT_MUTE_TOGGLE`.
pub const M_GUI_INPUT_MUTE_TOGGLE: u32 = GUI_INPUT_USER_START + 6;

/// `GUI_INPUT_CANCEL`.
pub const GUI_INPUT_CANCEL: u32 = 2;

/// `_mGUIKeyInfo.keyId`, with null entries as `None`.
pub const GUI_KEY_IDS: [Option<&str>; GUI_INPUT_MAX] = [
    Some("Select"),
    Some("Back"),
    Some("Cancel"),
    Some("Up"),
    Some("Down"),
    Some("Left"),
    Some("Right"),
    None,
    Some("Increase solar brightness"),
    Some("Decrease solar brightness"),
    Some("Screen mode"),
    Some("Take screenshot"),
    Some("Fast forward (held)"),
    Some("Fast forward (toggle)"),
    Some("Mute (toggle)"),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
];

/// Builds the platform metadata for the interface key map.
#[must_use]
pub fn gui_platform_info() -> PlatformInfo {
    PlatformInfo::new("gui", GUI_KEY_IDS.iter().map(|id| id.unwrap_or("")))
}

/// `GBA_LUX_LEVELS` from `src/gba/cart/gpio.c`.
pub const GBA_LUX_LEVELS: [i32; 10] = [5, 11, 18, 27, 42, 62, 84, 109, 139, 183];

/// `struct mGUIRunnerLux`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LuminanceSource {
    /// `luxLevel`, always clamped to `0..=10` like the C input handling.
    pub lux_level: i32,
}

impl LuminanceSource {
    /// `_readLux`: the GBA light sensor reading for the current level.
    #[must_use]
    pub fn read_luminance(self) -> u8 {
        let mut value = 0x16;
        if self.lux_level > 0 {
            value += GBA_LUX_LEVELS[self.lux_level as usize - 1];
        }
        (0xFF - value) as u8
    }

    /// `mGUI_INPUT_INCREASE_BRIGHTNESS`.
    pub fn increase(&mut self) {
        if self.lux_level < 10 {
            self.lux_level += 1;
        }
    }

    /// `mGUI_INPUT_DECREASE_BRIGHTNESS`.
    pub fn decrease(&mut self) {
        if self.lux_level > 0 {
            self.lux_level -= 1;
        }
    }
}

/// `FPS_GRANULARITY`.
pub const FPS_GRANULARITY: u32 = 30;
/// `FPS_BUFFER_SIZE`.
pub const FPS_BUFFER_SIZE: usize = 4;
/// `AUTOSAVE_GRANULARITY`.
pub const AUTOSAVE_GRANULARITY: u32 = 600;

/// The rolling FPS calculation from `mGUIRun`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FpsCounter {
    /// The circle buffer of frame deltas, in microseconds.
    pub deltas: VecDeque<u32>,
    /// Sum of `deltas`, in microseconds.
    pub total_delta: i64,
    /// Timestamp of the previous check.
    pub last_check: i64,
    /// Last computed rate.
    pub fps: f32,
}

impl FpsCounter {
    /// Empty counter with a four-entry buffer.
    #[must_use]
    pub fn new() -> Self {
        Self {
            deltas: VecDeque::with_capacity(FPS_BUFFER_SIZE),
            ..Self::default()
        }
    }

    /// Runs the `frame % FPS_GRANULARITY == 0` block. Returns whether the buffer was reset
    /// because the clock jumped backwards or stalled past `INT32_MAX`.
    pub fn check(&mut self, now: i64) -> bool {
        let delta = now - self.last_check;
        self.last_check = now;
        let mut reset = false;
        if delta > 0x7FFF_FFFF {
            self.deltas.clear();
            self.fps = 0.0;
            reset = true;
        }
        if self.deltas.len() == FPS_BUFFER_SIZE
            && let Some(last) = self.deltas.pop_front()
        {
            self.total_delta -= i64::from(last as i32);
        }
        self.deltas.push_back(delta as u32);
        self.total_delta += i64::from(delta as i32);
        // `mCircleBufferSize` counts bytes; canceling its four bytes per entry against the
        // C denominator leaves one multiplication by the number of samples.
        self.fps = (self.deltas.len() as f32 * FPS_GRANULARITY as f32 * 1_000_000.0)
            / self.total_delta as f32;
        reset
    }
}

/// One frame's scheduler decisions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameTick {
    /// `frame % FPS_GRANULARITY == 0`.
    pub fps_check: bool,
    /// `frame % (AUTOSAVE_GRANULARITY * (fastForwarding ? 2 : 1)) == 0`.
    pub autosave: bool,
    /// The frame counter wrapped back to zero.
    pub wrapped: bool,
}

/// The `frame` counter at the bottom of the draw branch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameCounter {
    /// Current frame number.
    pub frame: u32,
}

impl FrameCounter {
    /// Advances the counter and reports the checks due after drawing.
    pub fn advance(&mut self, fast_forward: bool) -> FrameTick {
        self.frame += 1;
        let fps_check = self.frame.is_multiple_of(FPS_GRANULARITY);
        let autosave = self
            .frame
            .is_multiple_of(AUTOSAVE_GRANULARITY * if fast_forward { 2 } else { 1 });
        let wrapped = self.frame == FPS_GRANULARITY * AUTOSAVE_GRANULARITY;
        if wrapped {
            self.frame = 0;
        }
        FrameTick {
            fps_check,
            autosave,
            wrapped,
        }
    }
}

/// Runtime flags read at the start of `mGUIRun` and refreshed after the pause menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeOptions {
    /// `autoload`.
    pub autoload: bool,
    /// `autosave`.
    pub autosave: bool,
    /// `showOSD`.
    pub show_osd: bool,
    /// `fpsCounter`.
    pub draw_fps: bool,
    /// `mute`.
    pub mute: bool,
    /// `fastForwardMute`.
    pub fast_forward_mute: bool,
}

impl Default for RuntimeOptions {
    fn default() -> Self {
        Self {
            autoload: false,
            autosave: false,
            show_osd: true,
            draw_fps: false,
            mute: false,
            fast_forward_mute: false,
        }
    }
}

impl RuntimeOptions {
    /// Reads the options with the C initial values as fallbacks.
    #[must_use]
    pub fn load(config: &CoreConfig) -> Self {
        let default = Self::default();
        Self {
            autoload: int_value(config, "autoload", default.autoload),
            autosave: int_value(config, "autosave", default.autosave),
            show_osd: int_value(config, "showOSD", default.show_osd),
            draw_fps: int_value(config, "fpsCounter", default.draw_fps),
            mute: int_value(config, "mute", default.mute),
            fast_forward_mute: int_value(config, "fastForwardMute", default.fast_forward_mute),
        }
    }

    /// Re-reads the options after the pause menu. The C loop refreshes only these four;
    /// `autoload` and `autosave` keep their session-start values.
    pub fn reload(&mut self, config: &CoreConfig) {
        self.show_osd = int_value(config, "showOSD", self.show_osd);
        self.draw_fps = int_value(config, "fpsCounter", self.draw_fps);
        self.mute = int_value(config, "mute", self.mute);
        self.fast_forward_mute = int_value(config, "fastForwardMute", self.fast_forward_mute);
    }
}

fn int_value(config: &CoreConfig, key: &str, default: bool) -> bool {
    config
        .get_int_value(key)
        .map_or(default, |value| value != 0)
}

/// `SAVESTATE_SCREENSHOT`.
pub const SAVESTATE_SCREENSHOT: u32 = 1;
/// `SAVESTATE_SAVEDATA`.
pub const SAVESTATE_SAVEDATA: u32 = 2;
/// `SAVESTATE_CHEATS`.
pub const SAVESTATE_CHEATS: u32 = 4;
/// `SAVESTATE_RTC`.
pub const SAVESTATE_RTC: u32 = 8;
/// `SAVESTATE_METADATA`.
pub const SAVESTATE_METADATA: u32 = 16;

/// `SCREENSHOT_VALID`.
pub const SCREENSHOT_VALID: u32 = 0x10000;
/// `SCREENSHOT_INVALID`.
pub const SCREENSHOT_INVALID: u32 = 0x20000;

/// The state id stored in the high half of a runner command.
#[must_use]
pub fn command_state(data: u32) -> u32 {
    data >> 16
}

/// `RUNNER_STATE(X)`.
#[must_use]
pub fn runner_state(slot: u32) -> u32 {
    slot << 16
}

/// Whether a cached screenshot matches `slot`.
#[must_use]
pub fn screenshot_valid(cached: u32, slot: u32) -> bool {
    cached == slot | SCREENSHOT_VALID
}

/// Marks a cached screenshot stale, as saving a state does.
pub fn invalidate_screenshot(cached: &mut u32) {
    *cached |= SCREENSHOT_INVALID;
}

/// A platform as `enum mPlatform` reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Platform {
    /// `mPLATFORM_NONE`.
    #[default]
    None,
    /// `mPLATFORM_GBA`.
    Gba,
    /// `mPLATFORM_GB`.
    Gb,
}

/// The parts of `struct mCore` the run loop touches.
pub trait RunnerCore {
    /// `core->setKeys`.
    fn set_keys(&mut self, keys: u16);
    /// `core->runFrame`.
    fn run_frame(&mut self);
    /// `core->reset`.
    fn reset(&mut self);
    /// `core->platform`.
    fn platform(&self) -> Platform;
    /// `mCoreSaveState`.
    fn save_state(&mut self, slot: u32, flags: u32);
    /// `mCoreSaveStateNamed` into memory, used by the autosave thread.
    fn save_state_buffer(&mut self, buffer: &mut Vec<u8>, flags: u32) {
        buffer.clear();
        self.save_state(0, flags);
    }
    /// `mCoreLoadState`.
    fn load_state(&mut self, slot: u32, flags: u32);
    /// `mCoreTakeScreenshot`.
    fn take_screenshot(&mut self);
    /// `core->reloadConfigOption`.
    fn reload_config_option(&mut self, key: &str, config: Option<&CoreConfig>);
    /// Writes a value into the core's own configuration before a reload with `None`.
    fn set_core_config_uint(&mut self, key: &str, value: u32);
    /// `core->setPeripheral` for the GBA luminance source.
    fn set_luminance_source(&mut self, source: &LuminanceSource) {
        let _ = source;
    }
    /// `core->unloadROM`.
    fn unload_rom(&mut self) {}
    /// `mCoreAutoloadSave`, `mCoreAutoloadCheats` and `mCoreAutoloadPatch`.
    fn autoload(&mut self) {}
    /// `mCoreLoadForeignConfig`.
    fn load_foreign_config(&mut self, config: &CoreConfig) {
        let _ = config;
    }
}

/// Callbacks corresponding to the `mGUIRunner` function pointers.
#[allow(unused_variables)]
pub trait RunnerHooks {
    /// `running`.
    fn running(&mut self) -> bool {
        true
    }
    /// `setup`.
    fn setup(&mut self) {}
    /// `teardown`.
    fn teardown(&mut self) {}
    /// `gameLoaded`.
    fn game_loaded(&mut self) {}
    /// `gameUnloaded`.
    fn game_unloaded(&mut self) {}
    /// `prepareForFrame`.
    fn prepare_for_frame(&mut self) {}
    /// `drawFrame`.
    fn draw_frame(&mut self, faded: bool) {}
    /// `drawStart`.
    fn draw_start(&mut self) {}
    /// `drawEnd`.
    fn draw_end(&mut self) {}
    /// `guiPrepare`.
    fn gui_prepare(&mut self) {}
    /// `guiFinish`.
    fn gui_finish(&mut self) {}
    /// The OSD block, replacing the font drawing.
    fn draw_overlay(&mut self, overlay: Overlay) {
        let _ = overlay;
    }
    /// `paused`.
    fn paused(&mut self) {}
    /// `unpaused`.
    fn unpaused(&mut self) {}
    /// `incrementScreenMode`.
    fn increment_screen_mode(&mut self) {}
    /// `setFrameLimiter`.
    fn set_frame_limiter(&mut self, limit: bool) {
        let _ = limit;
    }
    /// `pollGameInput`.
    fn poll_game_input(&mut self) -> u16 {
        0
    }
}

/// Status icons and text drawn by the OSD.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Overlay {
    /// Rate text, when `fpsCounter` is on.
    pub fps: Option<f32>,
    /// Fast-forward icon.
    pub fast_forward: bool,
    /// Mute icon.
    pub muted: bool,
}

/// One frame's inputs, produced by `GUIPollInput`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameInput {
    /// Newly pressed interface keys.
    pub gui_keys: u32,
    /// Held interface keys.
    pub held_keys: u32,
    /// Microsecond timestamp, used by the FPS counter.
    pub now: i64,
}

/// What one frame did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameOutcome {
    /// `GUI_INPUT_CANCEL` was pressed; the inner loop should break.
    pub cancelled: bool,
    /// Fast-forward state for the OSD.
    pub fast_forwarding: bool,
    /// The mute toggle changed the option this frame.
    pub mute_toggle: bool,
    /// The FPS scheduler ran.
    pub frame_tick: Option<FrameTick>,
}

/// Pause menu commands (`RUNNER_*` in the low half of the payload).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunnerCommand {
    /// `RUNNER_CONTINUE`.
    Continue,
    /// `RUNNER_EXIT`.
    Exit,
    /// `RUNNER_SAVE_STATE`.
    SaveState,
    /// `RUNNER_LOAD_STATE`.
    LoadState,
    /// `RUNNER_SCREENSHOT`.
    Screenshot,
    /// `RUNNER_CONFIG`.
    Config,
    /// `RUNNER_RESET`.
    Reset,
    /// `RUNNER_CHEATS`.
    Cheats,
}

/// `RUNNER_COMMAND_MASK`.
pub const RUNNER_COMMAND_MASK: u32 = 0xFFFF;

impl RunnerCommand {
    /// Decodes the low half of a pause menu payload.
    #[must_use]
    pub fn from_data(data: u32) -> Option<Self> {
        match data & RUNNER_COMMAND_MASK {
            1 => Some(Self::Continue),
            2 => Some(Self::Exit),
            3 => Some(Self::SaveState),
            4 => Some(Self::LoadState),
            5 => Some(Self::Screenshot),
            6 => Some(Self::Config),
            7 => Some(Self::Reset),
            8 => Some(Self::Cheats),
            _ => None,
        }
    }

    /// The numeric command.
    #[must_use]
    pub fn value(self) -> u32 {
        match self {
            Self::Continue => 1,
            Self::Exit => 2,
            Self::SaveState => 3,
            Self::LoadState => 4,
            Self::Screenshot => 5,
            Self::Config => 6,
            Self::Reset => 7,
            Self::Cheats => 8,
        }
    }
}

/// Outcome of a pause menu command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseOutcome {
    /// Resume the game loop.
    Continue,
    /// Leave the run loop.
    Exit,
    /// Open the configuration menu.
    Config,
    /// Open the cheat menu.
    Cheats,
}

/// Threaded autosave state (`mGUIAutosaveContext`, without the OS thread).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Autosave {
    /// Whether saves go through the background buffer.
    pub threaded: bool,
    /// A save is waiting for the writer.
    pub pending: bool,
    /// Latest serialized state, when threaded.
    pub buffer: Vec<u8>,
}

impl Autosave {
    /// `_tryAutosave`.
    pub fn try_save(&mut self, config: &CoreConfig, core: &mut impl RunnerCore) {
        if !int_value(config, "autosave", false) {
            return;
        }
        let flags = SAVESTATE_SAVEDATA | SAVESTATE_RTC | SAVESTATE_METADATA;
        if self.threaded {
            core.save_state_buffer(&mut self.buffer, flags);
            self.pending = true;
        } else {
            core.save_state(0, flags);
        }
    }
}

/// `_testExtensions`: whether a file may be a ROM.
#[must_use]
pub fn test_extensions(name: &str) -> bool {
    let extension = name.rfind('.').map_or("", |dot| &name[dot + 1..]);
    !(extension == "sav"
        || extension == "png"
        || extension == "ini"
        || extension == "cheats"
        || extension.starts_with("ss"))
}

/// The `while (keys && frames < 30)` redraw loop after unpausing.
pub fn pause_draw_frames(mut poll_held: impl FnMut() -> u32, mut draw: impl FnMut()) -> u32 {
    let mut keys = poll_held();
    let mut frames = 0;
    while keys != 0 && frames < 30 {
        draw();
        frames += 1;
        keys = poll_held();
    }
    frames
}

/// The `mGUIRunner` state used by the per-frame logic.
pub struct GuiRunner<C: RunnerCore, H: RunnerHooks> {
    /// Emulator core.
    pub core: C,
    /// Platform callbacks.
    pub hooks: H,
    /// Runtime flags.
    pub options: RuntimeOptions,
    /// Solar sensor level.
    pub luminance: LuminanceSource,
    /// Rolling FPS counter.
    pub fps: FpsCounter,
    /// Frame scheduler.
    pub frames: FrameCounter,
    /// Fast-forward toggle (`mGUI_INPUT_FAST_FORWARD_TOGGLE`).
    pub fast_forward: bool,
    /// Autosave context.
    pub autosave: Autosave,
    /// Cached savestate screenshot id (`background.screenshotId`).
    pub screenshot_id: u32,
}

impl<C: RunnerCore, H: RunnerHooks> GuiRunner<C, H> {
    /// Creates a runner with the given core and hooks.
    #[must_use]
    pub fn new(core: C, hooks: H) -> Self {
        Self {
            core,
            hooks,
            options: RuntimeOptions::default(),
            luminance: LuminanceSource::default(),
            fps: FpsCounter::new(),
            frames: FrameCounter::default(),
            fast_forward: false,
            autosave: Autosave::default(),
            screenshot_id: 0,
        }
    }

    /// Reads the runtime options and, on GBA, installs the luminance peripheral.
    pub fn begin_session(&mut self, config: &CoreConfig) {
        self.options = RuntimeOptions::load(config);
        if self.core.platform() == Platform::Gba {
            self.core.set_luminance_source(&self.luminance);
        }
        self.core.load_foreign_config(config);
        self.core.autoload();
        self.hooks.setup();
        self.core.reset();
        if self.options.autoload {
            self.core
                .load_state(0, SAVESTATE_SCREENSHOT | SAVESTATE_RTC);
        }
        self.hooks.game_loaded();
    }

    /// The outer loop's timing reset: clears the FPS buffer, zeros the delta total and
    /// records the current time (`mGUIRun` at the top of the `while (running)` body).
    pub fn reset_frame_timing(&mut self, now: i64) {
        self.fps.deltas.clear();
        self.fps.total_delta = 0;
        self.fps.fps = 0.0;
        self.fps.last_check = now;
        self.frames = FrameCounter::default();
    }

    /// Flushes autosave, unloads the ROM and reports the game-unloaded callback.
    pub fn end_session(&mut self, config: &CoreConfig) {
        self.hooks.game_unloaded();
        self.autosave.pending = false;
        if int_value(config, "autosave", false) {
            self.core
                .save_state(0, SAVESTATE_SAVEDATA | SAVESTATE_RTC | SAVESTATE_METADATA);
        }
        self.core.unload_rom();
        self.hooks.teardown();
    }

    /// Runs one iteration of the inner loop. Returns `cancelled` when the pause menu should
    /// open.
    pub fn frame(&mut self, input: FrameInput, config: &mut CoreConfig) -> FrameOutcome {
        let mut outcome = FrameOutcome::default();
        if input.gui_keys & (1 << GUI_INPUT_CANCEL) != 0 {
            outcome.cancelled = true;
            return outcome;
        }
        if input.gui_keys & (1 << M_GUI_INPUT_INCREASE_BRIGHTNESS) != 0 {
            self.luminance.increase();
        }
        if input.gui_keys & (1 << M_GUI_INPUT_DECREASE_BRIGHTNESS) != 0 {
            self.luminance.decrease();
        }
        if input.gui_keys & (1 << M_GUI_INPUT_SCREEN_MODE) != 0 {
            self.hooks.increment_screen_mode();
        }
        if input.gui_keys & (1 << M_GUI_INPUT_SCREENSHOT) != 0 {
            self.core.take_screenshot();
        }
        let mute_toggle_pressed = input.gui_keys & (1 << M_GUI_INPUT_MUTE_TOGGLE) != 0;
        outcome.mute_toggle = mute_toggle_pressed;
        if mute_toggle_pressed {
            self.options.mute = !self.options.mute;
            config.set_uint_value("mute", u32::from(self.options.mute));
            self.core.reload_config_option("mute", Some(config));
        }
        if input.gui_keys & (1 << M_GUI_INPUT_FAST_FORWARD_TOGGLE) != 0 {
            self.fast_forward = !self.fast_forward;
        }
        let fast_forwarding =
            self.fast_forward || input.held_keys & (1 << M_GUI_INPUT_FAST_FORWARD_HELD) != 0;
        outcome.fast_forwarding = fast_forwarding;
        if fast_forwarding {
            if self.options.fast_forward_mute && !self.options.mute && !mute_toggle_pressed {
                self.core
                    .set_core_config_uint("mute", u32::from(self.options.fast_forward_mute));
                self.core.reload_config_option("mute", None);
            }
            self.hooks.set_frame_limiter(false);
        } else {
            self.hooks.set_frame_limiter(true);
            if self.options.fast_forward_mute && !self.options.mute && !mute_toggle_pressed {
                self.core
                    .set_core_config_uint("mute", u32::from(!self.options.fast_forward_mute));
                self.core.reload_config_option("mute", None);
            }
        }
        let keys = self.hooks.poll_game_input();
        self.hooks.prepare_for_frame();
        self.core.set_keys(keys);
        self.core.run_frame();
        self.hooks.draw_start();
        self.hooks.draw_frame(false);
        if self.options.show_osd || self.options.draw_fps {
            self.hooks.gui_prepare();
            self.hooks.draw_overlay(Overlay {
                fps: self.options.draw_fps.then_some(self.fps.fps),
                fast_forward: fast_forwarding,
                muted: self.options.mute,
            });
            self.hooks.gui_finish();
        }
        self.hooks.draw_end();

        let tick = self.frames.advance(fast_forwarding);
        if tick.fps_check && self.options.draw_fps {
            self.fps.check(input.now);
        }
        if tick.autosave {
            self.autosave.try_save(config, &mut self.core);
        }
        outcome.frame_tick = Some(tick);
        outcome
    }

    /// Applies a pause menu command. `data` is the whole `GUIVariant` value, so the state
    /// slot survives in the high half for save/load actions.
    pub fn pause_command(&mut self, data: u32) -> PauseOutcome {
        match RunnerCommand::from_data(data) {
            Some(RunnerCommand::Exit) => PauseOutcome::Exit,
            Some(RunnerCommand::Config) => PauseOutcome::Config,
            Some(RunnerCommand::Cheats) => PauseOutcome::Cheats,
            Some(RunnerCommand::Reset) => {
                self.core.reset();
                PauseOutcome::Continue
            }
            Some(RunnerCommand::SaveState) => {
                invalidate_screenshot(&mut self.screenshot_id);
                self.core.save_state(
                    command_state(data),
                    SAVESTATE_SCREENSHOT | SAVESTATE_SAVEDATA | SAVESTATE_RTC | SAVESTATE_METADATA,
                );
                PauseOutcome::Continue
            }
            Some(RunnerCommand::LoadState) => {
                self.core
                    .load_state(command_state(data), SAVESTATE_SCREENSHOT | SAVESTATE_RTC);
                PauseOutcome::Continue
            }
            Some(RunnerCommand::Screenshot) => {
                self.core.take_screenshot();
                PauseOutcome::Continue
            }
            Some(RunnerCommand::Continue) | None => PauseOutcome::Continue,
        }
    }

    /// Refresh the options and the core options the C loop reloads after the pause menu.
    pub fn unpause(&mut self, config: &CoreConfig) {
        self.hooks.unpaused();
        self.options.reload(config);
        self.core
            .reload_config_option("threadedVideo.flushScanline", Some(config));
        if self.core.platform() == Platform::Gb {
            self.core.reload_config_option("gb.pal", Some(config));
        }
    }
}

/// `mGUILoadInputMaps` for the interface map and, when a core exists, the game map.
pub fn load_input_maps(
    config: &CoreConfig,
    gui_input: &mut InputMap,
    game_input: Option<&mut InputMap>,
    sources: &[GuiInputKeys],
) {
    let table = config.configuration();
    let mut game_input = game_input;
    for source in sources {
        if source.id == 0 {
            break;
        }
        gui_input.load(source.id, table);
        if let Some(map) = game_input.as_deref_mut() {
            map.load(source.id, table);
        }
    }
}

/// `mGUIRun`'s key-source save at shutdown.
pub fn save_key_sources(
    config: &mut CoreConfig,
    gui_input: &InputMap,
    game_input: &InputMap,
    sources: &[GuiInputKeys],
) {
    let ids = sources
        .iter()
        .take_while(|source| source.id != 0)
        .map(|source| source.id);
    save_input_maps(config, game_input, gui_input, ids);
}

/// Creates the runner configuration with `mGUIInit`'s defaults, then loads it.
#[must_use]
pub fn initialize_config(port: Option<&str>, threading: bool) -> CoreConfig {
    let mut config = runner_config(port, threading);
    let _ = config.load();
    config
}
