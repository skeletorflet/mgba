//! The eframe application: framebuffer, menus, status bar and the cheat/script dialogs.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use feature_gui::remap::{GuiInputKeys, RemapData, RemapMenu};
use frontend_input::{Action, BINDING_CONTROLLER, BINDING_KEY, InputMap};

use crate::audio::{self, Output as AudioOutput};
use crate::battlechip::{BattlechipCommand, BattlechipPanel};
use crate::camera::{CameraCommand, CameraPanel};
use crate::cheats::Cheats;
use crate::debugger::{Debugger, Request as DebugRequest};
use crate::effects::{self, Effect};
use crate::emulator::{Emulator, PlatformKind, RomInfo, write_image};
use crate::frame_view::FrameView;
use crate::gamepad::Gamepad;
use crate::gdb;
use crate::gif_recorder::{GifAction, GifRecorder};
use crate::input::{Autofire, Input, map_key};
use crate::library_view::LibraryView;
use crate::link::{LinkSession, player2_keys};
use crate::log_view::LogViewer;
use crate::lua::{Error as ScriptError, Runtime, Screenshot};
use crate::memory_view::MemoryViewer;
use crate::oam_view::OamViewer;
use crate::osd::{Kind as OsdKind, Osd};
use crate::overrides_dialog::OverridesDialog;
use crate::preview::Preview;
#[cfg(feature = "ffmpeg")]
use crate::recorder::Recorder;
use crate::rewind::Rewind;
use crate::save_game::{Loaded as SaveLoaded, Persisted, SaveGame};
use crate::save_view::SaveTools;
use crate::sensors::{SensorChanges, SensorState, SensorWindow};
use crate::settings::{FpsTarget, GbaRenderer, Settings};
use crate::settings_dialog::{Action as SettingsAction, SettingsDialog};
use crate::shortcuts;
use crate::state_history::StateHistory;
use crate::states;
use crate::video_log::VideoLogRecorder;
use crate::video_view::{AssetViewer, PaletteViewer};

/// Never run more than this many frames in one UI update (avoids a spiral after a stall).
const MAX_CATCH_UP: u32 = 4;
/// Wall-clock budget for an unthrottled fast-forward burst in one UI update.
const TURBO_BUDGET: Duration = Duration::from_millis(20);
/// Hard cap on frames per unthrottled burst, so a stalled clock cannot lock the UI.
const TURBO_MAX_FRAMES: u32 = 2000;
/// How often an in-memory save medium is compared against its `.sav` file.
const SAVE_INTERVAL: Duration = Duration::from_secs(10);

/// The remap menu's interface map; this frontend has no interface key actions to bind.
fn empty_interface_map() -> InputMap {
    InputMap::new(frontend_input::PlatformInfo::new(
        "gba",
        std::iter::empty::<String>(),
    ))
}

/// Whether a state browser writes or reads slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StateMode {
    Save,
    Load,
}

/// A destructive slot action waiting for its confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StateConfirm {
    Overwrite(u8),
    Delete(u8),
}

/// One slot card: the model plus its lazily decoded thumbnail.
struct SlotView {
    info: states::SlotInfo,
    /// `None` when there is no thumbnail file; `Some(Err)` when it exists but does not decode.
    preview: Option<Result<Preview, String>>,
}

/// The `Save state…` / `Load state…` slot grid.
struct StateBrowser {
    mode: StateMode,
    rom: PathBuf,
    slots: Vec<SlotView>,
    confirm: Option<StateConfirm>,
}

impl StateBrowser {
    fn open(rom: PathBuf, mode: StateMode) -> Self {
        let mut browser = Self {
            mode,
            rom,
            slots: Vec::new(),
            confirm: None,
        };
        browser.reload();
        browser
    }

    fn reload(&mut self) {
        self.confirm = None;
        self.slots = states::scan(&self.rom)
            .into_iter()
            .map(|info| {
                let preview = if info.occupied() && info.thumbnail_size.is_some() {
                    Some(Preview::load(&info.paths.thumbnail))
                } else {
                    None
                };
                SlotView { info, preview }
            })
            .collect();
    }

    const fn title(&self) -> &'static str {
        match self.mode {
            StateMode::Save => "Save state",
            StateMode::Load => "Load state",
        }
    }
}

/// An action chosen in a state browser, applied after its window closes for the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StateAction {
    Save(u8),
    Load(u8),
    Delete(u8),
}

/// Fixed thumbnail box inside a slot card.
const THUMBNAIL_BOX: egui::Vec2 = egui::vec2(104.0, 72.0);

/// The values `File > ROM info…` shows, captured when the dialog opens.
struct RomInfoView {
    info: RomInfo,
    rom: PathBuf,
    save: PathBuf,
}

/// One label/value row in the ROM info grid.
fn info_row(ui: &mut egui::Ui, label: &str, value: impl Into<String>) {
    ui.label(label);
    ui.monospace(value.into());
    ui.end_row();
}

/// Lowercase hex for a digest.
fn hex_digest(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

/// Averages two 0x00BBGGRR pixels channel by channel, keeping the current pixel's high byte.
fn blend_pixel(current: u32, previous: u32) -> u32 {
    let blend =
        |shift: u32| ((((current >> shift) & 0xFF) + ((previous >> shift) & 0xFF)) / 2) << shift;
    (current & 0xFF00_0000) | blend(0) | blend(8) | blend(16)
}

/// Adds or removes `id` from a sorted disabled-id list.
fn set_disabled(ids: &mut Vec<u32>, id: usize, enabled: bool) {
    let id = id as u32;
    if enabled {
        ids.retain(|&disabled| disabled != id);
    } else if !ids.contains(&id) {
        ids.push(id);
        ids.sort_unstable();
    }
}

/// The `.sav` path for `rom`, honouring the configured save directory.
fn save_path_for(settings: &Settings, rom: &Path) -> PathBuf {
    if let Some(directory) = settings.save_directory.as_deref().map(Path::new) {
        let mut name = rom.file_stem().unwrap_or_default().to_os_string();
        name.push(".sav");
        return directory.join(name);
    }
    rom.with_extension("sav")
}

/// The base path save-state slots are derived from, honouring the configured directory.
fn state_base_for(settings: &Settings, rom: &Path) -> PathBuf {
    match settings.state_directory.as_deref().map(Path::new) {
        Some(directory) if !directory.as_os_str().is_empty() => {
            directory.join(rom.file_name().unwrap_or_default())
        }
        _ => rom.to_path_buf(),
    }
}

/// Creates a file's parent directory, ignoring an empty path or a race.
fn ensure_parent(path: &Path) {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
}

/// The patch directory as a path, when one is configured.
fn patch_dir(settings: &Settings) -> Option<PathBuf> {
    settings
        .patch_directory
        .as_deref()
        .map(Path::new)
        .filter(|directory| !directory.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

/// Applies the persisted layer/channel switches to a freshly loaded machine.
fn apply_core_toggles(settings: &Settings, emulator: &mut Emulator) {
    let (layers, channels) = match emulator.kind() {
        PlatformKind::Gb => (&settings.video_layers_gb, &settings.audio_channels_gb),
        PlatformKind::Gba => (&settings.video_layers_gba, &settings.audio_channels_gba),
    };
    for layer in emulator.video_layers() {
        emulator.enable_video_layer(layer.id, !layers.contains(&(layer.id as u32)));
    }
    for channel in emulator.audio_channels() {
        emulator.enable_audio_channel(channel.id, !channels.contains(&(channel.id as u32)));
    }
}

/// Draws a bordered placeholder and returns its response (for hover text).
fn state_placeholder(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(THUMBNAIL_BOX, egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::TextStyle::Small.resolve(ui.style()),
        egui::Color32::GRAY,
    );
    response
}

/// One slot card: thumbnail, timestamp/platform/size, and the mode's buttons.
fn state_slot_card(
    ui: &mut egui::Ui,
    view: &mut SlotView,
    mode: StateMode,
    confirm: &mut Option<StateConfirm>,
    action: &mut Option<StateAction>,
) {
    let slot = view.info.slot;
    let occupied = view.info.occupied();
    ui.group(|ui| {
        ui.set_width(THUMBNAIL_BOX.x + 8.0);
        ui.strong(format!("Slot {slot}"));
        match view.preview.as_mut() {
            Some(Ok(preview)) => {
                let (width, height) = preview.size();
                let scale = (THUMBNAIL_BOX.x / width as f32).min(THUMBNAIL_BOX.y / height as f32);
                let size = egui::vec2(width as f32 * scale, height as f32 * scale);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().image(
                    preview.texture(ui.ctx()).id(),
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            Some(Err(message)) => {
                state_placeholder(ui, "thumbnail\nunreadable").on_hover_text(message.as_str());
            }
            None if occupied => {
                state_placeholder(ui, "no thumbnail");
            }
            None => {
                state_placeholder(ui, "empty");
            }
        }
        if occupied {
            ui.small(states::format_timestamp(view.info.timestamp));
            if let Some(metadata) = view.info.metadata {
                ui.small(format!(
                    "{} · {}",
                    metadata.platform.label(),
                    states::format_size(metadata.state_size)
                ));
                ui.small(format!("{}x{}", metadata.width, metadata.height));
            } else if view.info.metadata_error {
                ui.small("metadata unreadable");
            } else {
                ui.small("metadata missing");
            }
        } else {
            ui.small("Empty");
        }
        ui.horizontal_wrapped(|ui| match mode {
            StateMode::Save => {
                let label = if occupied { "Overwrite" } else { "Save" };
                if ui.button(label).clicked() {
                    if occupied {
                        *confirm = Some(StateConfirm::Overwrite(slot));
                    } else {
                        *action = Some(StateAction::Save(slot));
                    }
                }
            }
            StateMode::Load => {
                if ui
                    .add_enabled(occupied, egui::Button::new("Load"))
                    .clicked()
                {
                    *action = Some(StateAction::Load(slot));
                }
                if ui
                    .add_enabled(occupied, egui::Button::new("Delete"))
                    .clicked()
                {
                    *confirm = Some(StateConfirm::Delete(slot));
                }
            }
        });
    });
}

/// Builds the screenshot callback a Lua runtime hands to `emu:screenshot`.
fn script_screenshot(core: &Rc<RefCell<Emulator>>) -> Screenshot {
    let core = Rc::clone(core);
    Rc::new(move |path| {
        let Some(path) = path else {
            return Ok(());
        };
        let (width, height) = core.borrow().screen_size();
        let mut frame = vec![0u32; width * height];
        if !core.borrow().copy_screen(&mut frame, width, height) {
            return Err("the renderer produced no framebuffer".to_owned());
        }
        write_image(Path::new(path), &frame, width, height)
    })
}

/// The main window state.
pub struct App {
    emulator: Option<Rc<RefCell<Emulator>>>,
    rom_path: Option<PathBuf>,
    cheats: Option<Cheats>,
    debugger: Debugger,
    script: Option<Runtime>,
    script_errors: Rc<RefCell<Vec<String>>>,
    script_output: Rc<RefCell<Vec<String>>>,
    script_path: Option<PathBuf>,
    script_console_open: bool,
    script_input: String,
    script_history: Vec<String>,
    script_history_index: Option<usize>,
    gdb: gdb::Window,
    autofire: Autofire,
    auto_paused: bool,
    dialog_was_open: bool,
    input: Input,
    gamepad: Option<Gamepad>,
    pad_keys: u32,
    settings: Settings,
    settings_path: PathBuf,
    settings_dirty: bool,
    audio: Option<AudioOutput>,
    save_game: SaveGame,
    last_save_check: Instant,
    /// Last automatic save-state check.
    last_autosave: Instant,
    /// Last title pushed to the window manager.
    window_title: String,
    /// Whether the window is focused, cached for the unfocused-mute rule.
    focused: bool,
    texture: Option<egui::TextureHandle>,
    /// Reused staging buffer for the shader pass, in the cores' `0x00BBGGRR` layout.
    frame_buffer: Vec<u32>,
    /// CPU post-processing with its own snapshot buffer (no per-frame allocation).
    shader_processor: effects::Processor,
    /// OpenGL context from eframe; `None` means the GPU shader path is unavailable.
    gl: Option<std::sync::Arc<eframe::glow::Context>>,
    /// The context handed to the GBA GL renderer. Declared after `emulator` so the session (and
    /// its GL objects) drop first; `App::on_exit` releases them while the context is current.
    gl_context: Option<crate::gba_gl::Context>,
    /// Lazily created GLSL presenter, kept across frames and shader switches.
    gpu: Option<crate::gpu::Renderer>,
    /// The last GBA OpenGL failure (startup, shader link or readback), shown in the menu; on a
    /// startup failure the machine runs software meanwhile.
    gba_gl_error: Option<String>,
    /// The last raw frame presented, for `View > Interframe blending`.
    blend_previous: Vec<u32>,
    /// The open `File > ROM info…` dialog, if any.
    rom_info: Option<RomInfoView>,
    /// The last printed Game Boy Printer PNG shown by the preview window.
    printer_preview: Option<Preview>,
    /// Whether the Game Boy Printer preview window is open.
    show_printer: bool,
    /// Whether the GameShark button is latched from the menu (Ctrl+G holds it too).
    game_shark: bool,
    /// The GameShark button state last sent to the cheat device.
    game_shark_down: bool,
    /// Whether a rewind key/action is held for continuous rewinding.
    rewind_held: bool,
    /// Why the GPU presenter could not be created; the selected mode then runs on the CPU.
    gpu_error: Option<String>,
    preview: Option<Preview>,
    state_browser: Option<StateBrowser>,
    image_size: (usize, usize),
    paused: bool,
    /// Fast-forward latch toggled with Ctrl+Tab (Tab alone holds it).
    turbo_toggle: bool,
    /// Whether the last update ran fast-forward; drives the audio mute transition.
    turbo_active: bool,
    integer_scale: bool,
    sgb_border: bool,
    error: Option<String>,
    show_about: bool,
    show_cheats: bool,
    show_remap: bool,
    show_dolphin: bool,
    dolphin_host: String,
    dolphin_data_port: String,
    dolphin_clock_port: String,
    remap_source: usize,
    remap_menu: Option<RemapMenu>,
    remap_capture: Option<usize>,
    remap_message: String,
    cheat_input: String,
    cheat_error: Option<String>,
    notice: String,
    osd: Osd,
    osd_error: Option<String>,
    frames_run: u64,
    fps: f32,
    fps_frames: u32,
    fps_since: Instant,
    frame_accumulator: Duration,
    last_update: Instant,
    frame_dirty: bool,
    frameskip_counter: u32,
    rewind: Rewind,
    audio_frames: u64,
    link: Option<LinkSession>,
    link_texture: Option<egui::TextureHandle>,
    link_size: (usize, usize),
    link_dirty: bool,
    link_keys: u32,
    /// Asset and memory viewers.
    palette_viewer: PaletteViewer,
    tile_viewer: AssetViewer,
    map_viewer: AssetViewer,
    memory_viewer: MemoryViewer,
    settings_dialog: SettingsDialog,
    shortcuts_editor: shortcuts::Editor,
    overrides_dialog: OverridesDialog,
    log_viewer: LogViewer,
    save_tools: SaveTools,
    /// The ROM catalogue browser.
    library: LibraryView,
    /// Per-frame wall time and cycle history.
    frame_history: FrameView,
    /// In-memory undo/redo states.
    state_history: StateHistory,
    /// Solar sensor and tilt/gyro window.
    sensors: SensorWindow,
    /// BattleChip Gate configuration window.
    battlechip: BattlechipPanel,
    /// Pocket Cam image window.
    camera: CameraPanel,
    /// OAM/sprite table window.
    oam_viewer: OamViewer,
    /// GBA layer placement window state.
    show_layers: bool,
    obj_offset: (i32, i32),
    window_offsets: [(i32, i32); 2],
    /// The active `.mvl` recording.
    video_log: Option<VideoLogRecorder>,
    /// The GIF export in progress, independent of the FFmpeg recorder.
    gif_recorder: Option<GifRecorder>,
    /// Emulated frames accumulated toward the next GIF frame.
    gif_accumulator: u32,
    #[cfg(feature = "ffmpeg")]
    recorder: Option<Recorder>,
}

impl App {
    /// Builds the window state; `initial` is the ROM loaded from the command line, if any.
    ///
    /// `gl` is eframe's glow context (present with the glow renderer); it enables the GPU
    /// shader path and is validated lazily when a `Gpu*` mode is selected.
    #[must_use]
    pub fn new(
        initial: Option<Emulator>,
        rom_path: Option<PathBuf>,
        cheats: Vec<String>,
        script: Option<PathBuf>,
        startup_error: Option<String>,
        settings: Settings,
        gl: Option<std::sync::Arc<eframe::glow::Context>>,
    ) -> Self {
        let (kind, width, height) = initial.as_ref().map_or((None, 160, 144), |emulator| {
            let (width, height) = emulator.screen_size();
            (Some(emulator.kind()), width, height)
        });
        let settings_path = Settings::path();
        // The GBA renderer keeps a `&'static glow::Context`, so it gets an owning handle that
        // outlives the session's renderer and frees the reference count when the window closes.
        let gl_context = gl
            .as_ref()
            .map(|context| crate::gba_gl::Context::new(std::sync::Arc::clone(context)));
        let rewind = Rewind::new(settings.rewind_frames as usize);
        let input = Input::with_settings(&settings);
        let mut gamepad = Gamepad::open().ok();
        if let Some(gamepad) = gamepad.as_mut() {
            gamepad.apply_bindings(&settings.keyboard_bindings, &settings.controller_bindings);
        }
        let autofire = Autofire::new(settings.autofire, settings.autofire_period);
        let state_history_depth = settings.state_history;
        let mut app = Self {
            emulator: None,
            rom_path: None,
            cheats: kind.map(Cheats::new),
            debugger: Debugger::new(),
            script: None,
            script_errors: Rc::new(RefCell::new(Vec::new())),
            script_output: Rc::new(RefCell::new(Vec::new())),
            script_path: None,
            script_console_open: false,
            script_input: String::new(),
            script_history: Vec::new(),
            script_history_index: None,
            gdb: gdb::Window::new(),
            autofire,
            auto_paused: false,
            dialog_was_open: false,
            input,
            gamepad,
            pad_keys: 0,
            settings,
            settings_path,
            settings_dirty: false,
            audio: None,
            save_game: SaveGame::default(),
            last_save_check: Instant::now(),
            last_autosave: Instant::now(),
            window_title: String::new(),
            focused: true,
            texture: None,
            frame_buffer: Vec::new(),
            shader_processor: effects::Processor::new(),
            gl,
            gl_context,
            gpu: None,
            gba_gl_error: None,
            blend_previous: Vec::new(),
            rom_info: None,
            printer_preview: None,
            show_printer: false,
            game_shark: false,
            game_shark_down: false,
            rewind_held: false,
            gpu_error: None,
            preview: None,
            state_browser: None,
            image_size: (width, height),
            paused: false,
            turbo_toggle: false,
            turbo_active: false,
            integer_scale: true,
            sgb_border: false,
            error: startup_error,
            show_about: false,
            show_cheats: false,
            show_remap: false,
            show_dolphin: false,
            dolphin_host: std::env::var("MGBA_DOLPHIN_HOST")
                .ok()
                .filter(|host| !host.is_empty())
                .unwrap_or_else(|| crate::peripherals::DOLPHIN_HOST.to_owned()),
            dolphin_data_port: std::env::var("MGBA_DOLPHIN_DATA_PORT")
                .ok()
                .filter(|port| !port.is_empty())
                .unwrap_or_else(|| crate::peripherals::DOLPHIN_DATA_PORT.to_string()),
            dolphin_clock_port: std::env::var("MGBA_DOLPHIN_CLOCK_PORT")
                .ok()
                .filter(|port| !port.is_empty())
                .unwrap_or_else(|| crate::peripherals::DOLPHIN_CLOCK_PORT.to_string()),
            remap_source: 0,
            remap_menu: None,
            remap_capture: None,
            remap_message: String::new(),
            cheat_input: String::new(),
            cheat_error: None,
            notice: String::new(),
            osd: Osd::new(),
            osd_error: None,
            frames_run: 0,
            fps: 0.0,
            fps_frames: 0,
            fps_since: Instant::now(),
            frame_accumulator: Duration::ZERO,
            last_update: Instant::now(),
            frame_dirty: true,
            frameskip_counter: 0,
            rewind,
            audio_frames: 0,
            link: None,
            link_texture: None,
            link_size: (160, 144),
            link_dirty: false,
            link_keys: 0,
            palette_viewer: PaletteViewer::default(),
            tile_viewer: AssetViewer::tiles(),
            map_viewer: AssetViewer::map(),
            memory_viewer: MemoryViewer::default(),
            settings_dialog: SettingsDialog::new(),
            shortcuts_editor: shortcuts::Editor::default(),
            overrides_dialog: OverridesDialog::default(),
            log_viewer: LogViewer::default(),
            save_tools: SaveTools::default(),
            library: LibraryView::default(),
            frame_history: FrameView::default(),
            state_history: StateHistory::new(state_history_depth),
            sensors: SensorWindow::default(),
            battlechip: BattlechipPanel::default(),
            camera: CameraPanel::default(),
            oam_viewer: OamViewer::default(),
            show_layers: false,
            obj_offset: (0, 0),
            window_offsets: [(0, 0); 2],
            video_log: None,
            gif_recorder: None,
            gif_accumulator: 0,
            #[cfg(feature = "ffmpeg")]
            recorder: None,
        };
        crate::log_view::install();
        crate::log_view::configure(
            app.settings.log_level.bits(),
            app.settings.log_file.as_deref().map(Path::new),
        );
        if let Some(emulator) = initial {
            app.install(emulator, rom_path);
        }
        app.memory_viewer.refresh_after_frames = app.settings.memory_refresh;
        app.memory_viewer.refresh_frames = app.settings.memory_refresh_frames;
        app.library.root = app.settings.library_root.clone().map(PathBuf::from);
        app.library.grid = app.settings.library_grid;
        for code in cheats {
            app.add_cheat_code(&code);
        }
        if let Some(path) = script {
            app.run_script(&path);
        }
        app
    }

    fn install(&mut self, mut emulator: Emulator, rom_path: Option<PathBuf>) {
        // Persist the cartridge that is being replaced before its machine is dropped.
        self.stop_video_log();
        self.stop_link();
        self.stop_recording();
        self.stop_gif();
        self.persist_save();
        self.save_game = SaveGame::default();
        apply_core_toggles(&self.settings, &mut emulator);
        if let Some(path) = rom_path.as_deref() {
            self.record_recent(path);
        }
        let (width, height) = emulator.screen_size();
        self.sgb_border = self.settings.sgb_border && emulator.supports_sgb_border();
        if self.sgb_border {
            emulator.set_sgb_border(true);
        }
        // The override databases are applied at reset, like mGBA's `GBAOverrideApply`.
        let overridden = crate::overrides_dialog::apply(&mut emulator, &self.settings);
        apply_core_toggles(&self.settings, &mut emulator);
        self.apply_rom_sensors(&mut emulator);
        if emulator.kind() == PlatformKind::Gba && self.settings.battlechip_attached {
            let gate = crate::battlechip::build(&self.settings);
            if let Err(message) = emulator.attach_battlechip(gate) {
                self.warn(format!("BattleChip Gate not attached: {message}"));
            }
        }
        if self.sgb_border {
            emulator.set_sgb_border(true);
        }
        self.cheats = Some(Cheats::new(emulator.kind()));
        self.debugger.reset(emulator.kind());
        self.rom_path = rom_path;
        self.rewind = Rewind::new(self.settings.rewind_frames as usize);
        self.rewind.reset(&mut emulator, 0);
        self.audio_frames = 0;
        self.blend_previous.clear();
        self.rewind_held = false;
        self.game_shark = false;
        self.game_shark_down = false;
        self.rom_info = None;
        self.printer_preview = None;
        self.emulator = Some(Rc::new(RefCell::new(emulator)));
        self.script = None;
        self.script_errors.borrow_mut().clear();
        self.image_size = (width, height);
        self.texture = None;
        self.frame_buffer.clear();
        self.blend_previous.clear();
        self.preview = None;
        self.state_browser = None;
        self.memory_viewer.reset();
        self.state_history.clear();
        self.frame_history.reset();
        self.overrides_dialog.open = false;
        self.show_printer = false;
        self.camera.clear();
        self.obj_offset = (0, 0);
        self.window_offsets = [(0, 0); 2];
        self.osd.clear();
        self.osd_error = None;
        self.gba_gl_error = None;
        self.paused = false;
        self.frames_run = 0;
        self.fps = 0.0;
        self.fps_frames = 0;
        self.fps_since = Instant::now();
        self.frame_accumulator = Duration::ZERO;
        self.last_update = Instant::now();
        self.frame_dirty = true;
        self.frameskip_counter = 0;
        self.start_audio();
        self.load_save_file();
        self.last_autosave = Instant::now();
        if self.settings.load_last_state
            && let Some(base) = self.state_base()
            && states::SlotPaths::for_rom(&base, self.settings.last_state_slot)
                .state
                .is_file()
        {
            self.load_slot(self.settings.last_state_slot);
        }
        self.gdb.stop();
        self.autofire = Autofire::new(self.settings.autofire, self.settings.autofire_period);
        if let Some(script) = self.settings.autorun_script.clone() {
            self.run_script(Path::new(&script));
        }
        if overridden {
            self.notice = format!("{} (cartridge overrides applied)", self.notice);
        }
    }

    /// Applies the persisted solar level and motion readings to a fresh machine.
    ///
    /// A per-cartridge `solar` override wins over the global level, matching the override
    /// dialog's layering.
    fn apply_rom_sensors(&self, emulator: &mut Emulator) {
        let key = emulator.override_key();
        let level = key
            .as_deref()
            .and_then(|key| self.settings.rom_override(key))
            .and_then(|entry| entry.solar_level)
            .unwrap_or(self.settings.solar_level);
        emulator.set_solar_level(level);
        emulator.set_sensor_state(SensorState {
            tilt_x: self.settings.sensor_tilt_x,
            tilt_y: self.settings.sensor_tilt_y,
            gyro_z: self.settings.sensor_gyro_z,
        });
    }

    /// Starts (or restarts) the audio pipeline for the current machine.
    fn start_audio(&mut self) {
        self.audio = None;
        let Some(emulator) = self.emulator.as_ref() else {
            return;
        };
        let native_rate = emulator.borrow().audio_sample_rate();
        let request = audio::Request {
            mode: audio::Mode::Device,
            buffer_ms: self.settings.audio_buffer_ms,
            sample_rate: self.settings.audio_sample_rate,
        };
        match AudioOutput::start(native_rate, request) {
            Ok(mut output) => {
                output.set_volume(self.settings.volume);
                output.set_muted(
                    self.settings.mute || (self.turbo_active && self.settings.fast_forward_mute),
                );
                self.audio = Some(output);
            }
            Err(message) => eprintln!("mgba-ui: audio: {message}; continuing without sound"),
        }
    }

    /// Loads the current write target (normally `<rom>.sav`) into the machine.
    ///
    /// Temporary save mode never reads the file. If an alternate `.sav` was selected earlier,
    /// the save game already names it and it is reused rather than reset.
    fn load_save_file(&mut self) {
        self.last_save_check = Instant::now();
        if self.save_game.path().is_none()
            && let Some(rom) = self.rom_path.as_ref()
        {
            self.save_game
                .set_path(Some(save_path_for(&self.settings, rom)));
        }
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        match self.save_game.load(&mut emulator.borrow_mut()) {
            SaveLoaded::Installed { path, bytes } => {
                self.notice = format!("loaded save: {} ({bytes} bytes)", path.display());
            }
            SaveLoaded::Rejected { path, bytes } => {
                self.notice = format!("ignored save: {} ({bytes} bytes)", path.display());
            }
            SaveLoaded::Error(message) => self.error = Some(message),
            SaveLoaded::Temporary | SaveLoaded::NoPath | SaveLoaded::Missing => {}
        }
    }

    /// `File > Load save game…`: installs a `.sav` into the running game without resetting.
    ///
    /// The chosen file also becomes the write target, so later saves go back to it.
    fn load_alternate_save_dialog(&mut self) {
        if self.emulator.is_none() {
            self.error = Some("open a ROM before loading a save game".to_owned());
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Save game", &["sav", "srm"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        match self
            .save_game
            .load_from(&mut emulator.borrow_mut(), path.clone())
        {
            SaveLoaded::Installed { path, bytes } => self.notify(format!(
                "loaded save game: {} ({bytes} bytes); future saves go there",
                path.display()
            )),
            SaveLoaded::Rejected { path, bytes } => {
                self.error = Some(format!(
                    "the core rejected {} ({bytes} bytes) as a save game",
                    path.display()
                ))
            }
            SaveLoaded::Error(message) => self.error = Some(message),
            SaveLoaded::Temporary | SaveLoaded::NoPath | SaveLoaded::Missing => {
                self.error = Some(format!("cannot read {}", path.display()));
            }
        }
    }

    /// Enters or leaves temporary save mode.
    ///
    /// Entering flushes the current medium to its file first, then stops all `.sav` reads and
    /// writes until the mode is cleared. Clearing reloads the normal save file.
    fn set_temp_save(&mut self, enabled: bool) {
        if enabled == self.save_game.is_temporary() {
            return;
        }
        if enabled {
            self.persist_save();
            self.save_game.set_temporary(true);
            self.notify("temporary save game: the save medium stays in memory");
        } else {
            self.save_game.set_temporary(false);
            self.load_save_file();
            self.notify("temporary save game cleared; saves go to disk again");
        }
    }

    /// Compares the cartridge's save medium against its `.sav` file and writes it when it
    /// changed. Called periodically, when pausing, before a ROM change and on exit.
    fn persist_save(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        match self.save_game.persist(&mut emulator.borrow_mut()) {
            Persisted::Written { path, bytes } => {
                self.notice = format!("wrote save: {} ({bytes} bytes)", path.display());
            }
            Persisted::Error(message) => self.error = Some(message),
            Persisted::Skipped | Persisted::Unchanged => {}
        }
    }

    /// `File > Boot BIOS`: starts the configured GBA BIOS without a cartridge.
    fn boot_bios(&mut self) {
        let Some(path) = self.settings.bios_path_gba.clone() else {
            self.error =
                Some("no GBA BIOS configured; choose File > BIOS > GBA BIOS… first".to_owned());
            return;
        };
        if !Path::new(&path).is_file() {
            self.error = Some(format!("the configured GBA BIOS {} is missing", path));
            return;
        }
        match Emulator::read_bios(Path::new(&path)).and_then(|bios| Emulator::boot_gba_bios(&bios))
        {
            Ok(emulator) => {
                self.install(emulator, None);
                self.notify(format!("booting GBA BIOS: {path}"));
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// `Emulation > Yank game pak`.
    fn yank_game_pak(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        if emulator.borrow_mut().yank_rom() {
            self.notify("yanked the game pak; reset or reload to restore it");
            self.frame_dirty = true;
        } else {
            self.error = Some("the machine has no cartridge to yank".to_owned());
        }
    }

    /// Sets the live solar sensor level and remembers it globally.
    fn set_solar_level(&mut self, level: u8) {
        let level = level.min(10);
        self.settings.solar_level = level;
        self.settings_dirty = true;
        if let Some(emulator) = self.emulator.as_ref() {
            emulator.borrow_mut().set_solar_level(level);
        }
        self.notify(format!("solar level {level}"));
    }

    fn set_obj_offset(&mut self, x: i32, y: i32) {
        self.obj_offset = (x, y);
        if let Some(emulator) = self.emulator.as_ref() {
            emulator.borrow_mut().set_obj_offset(x, y);
        }
        self.frame_dirty = true;
    }

    fn set_window_offset(&mut self, index: usize, x: i32, y: i32) {
        if index < 2 {
            self.window_offsets[index] = (x, y);
        }
        if let Some(emulator) = self.emulator.as_ref() {
            emulator.borrow_mut().set_window_offset(index, x, y);
        }
        self.frame_dirty = true;
    }

    fn reset_layer_offsets(&mut self) {
        self.obj_offset = (0, 0);
        self.window_offsets = [(0, 0); 2];
        if let Some(emulator) = self.emulator.as_ref() {
            emulator.borrow_mut().reset_layer_offsets();
        }
        self.frame_dirty = true;
        self.notify("cleared the GBA layer offsets");
    }

    /// Installs the configured BattleChip Gate and remembers the choice.
    fn attach_battlechip(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        let gate = crate::battlechip::build(&self.settings);
        match emulator.borrow_mut().attach_battlechip(gate) {
            Ok(()) => {
                self.settings.battlechip_attached = true;
                self.settings_dirty = true;
                self.battlechip.status = "attached".to_owned();
                self.notify("BattleChip Gate attached");
            }
            Err(message) => {
                self.battlechip.status = message.clone();
                self.error = Some(message);
            }
        }
    }

    /// Removes the BattleChip Gate driver.
    fn detach_battlechip(&mut self) {
        if let Some(emulator) = self.emulator.as_ref() {
            emulator.borrow_mut().detach_battlechip();
        }
        self.settings.battlechip_attached = false;
        self.settings_dirty = true;
        self.battlechip.status = "detached".to_owned();
        self.notify("BattleChip Gate detached");
    }

    /// `File > Load camera image…`: decodes a PNG/BMP into a Pocket Cam frame.
    fn load_camera_image(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("open a Game Boy ROM before loading a camera image".to_owned());
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Camera image", &["png", "bmp"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        match crate::camera::load(&path) {
            Ok(loaded) => {
                if !crate::camera::apply(&mut emulator.borrow_mut(), &loaded) {
                    self.error = Some(format!(
                        "{} uses the Pocket Cam, which only Game Boy cartridges have",
                        path.display()
                    ));
                    return;
                }
                self.camera.set_loaded(path.clone(), &loaded);
                self.camera.open = true;
                self.notify(format!("loaded camera image: {}", path.display()));
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// Removes the injected camera frame.
    fn clear_camera_image(&mut self) {
        if let Some(emulator) = self.emulator.as_ref() {
            emulator.borrow_mut().clear_camera_image();
        }
        self.camera.clear();
        self.notify("cleared the camera image");
    }

    /// Starts recording the current machine to a `.mvl` file.
    fn start_video_log(&mut self) {
        if self.video_log.is_some() {
            return;
        }
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("open a ROM before recording a video log".to_owned());
            return;
        };
        let path = self.output_path("mvl");
        match VideoLogRecorder::start(&mut emulator.borrow_mut(), path.clone()) {
            Ok(recorder) => {
                self.video_log = Some(recorder);
                self.notify(format!("recording video log: {}", path.display()));
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// Stops the `.mvl` recording and writes its footer.
    fn stop_video_log(&mut self) {
        let Some(recorder) = self.video_log.take() else {
            return;
        };
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        match recorder.stop(&mut emulator.borrow_mut()) {
            Ok(()) => self.notify("video log written"),
            Err(message) => self.error = Some(message),
        }
    }

    /// Moves `path` to the front of the recent list and persists it.
    fn record_recent(&mut self, path: &Path) {
        let before = self.settings.recent_roms.clone();
        self.settings.remember_rom(&path.to_string_lossy());
        if self.settings.recent_roms != before {
            self.settings_dirty = true;
        }
    }

    /// `File > Recent ROMs > Clear`.
    fn clear_recent(&mut self) {
        if self.settings.recent_roms.is_empty() {
            return;
        }
        self.settings.recent_roms.clear();
        self.settings_dirty = true;
        self.notify("cleared the recent ROM list");
    }

    /// `File > Shutdown`: unloads the core, keeping the window and the settings open.
    fn shutdown(&mut self) {
        if self.emulator.is_none() {
            return;
        }
        self.stop_video_log();
        self.stop_link();
        self.stop_recording();
        self.stop_gif();
        self.gdb.stop();
        self.script = None;
        self.script_path = None;
        self.script_errors.borrow_mut().clear();
        self.script_output.borrow_mut().clear();
        self.persist_save();
        self.emulator = None;
        self.cheats = None;
        self.rom_path = None;
        self.save_game = SaveGame::default();
        self.audio = None;
        self.texture = None;
        self.link_texture = None;
        self.frame_buffer.clear();
        self.blend_previous.clear();
        self.preview = None;
        self.state_browser = None;
        self.memory_viewer.reset();
        self.state_history.clear();
        self.frame_history.reset();
        self.overrides_dialog.open = false;
        self.rom_info = None;
        self.printer_preview = None;
        self.show_printer = false;
        self.camera.clear();
        self.obj_offset = (0, 0);
        self.window_offsets = [(0, 0); 2];
        self.rewind = Rewind::new(self.settings.rewind_frames as usize);
        self.rewind_held = false;
        self.paused = false;
        self.turbo_toggle = false;
        self.turbo_active = false;
        self.frames_run = 0;
        self.audio_frames = 0;
        self.fps = 0.0;
        self.frame_dirty = true;
        self.debugger.clear_hit();
        self.notify("cartridge shut down");
    }

    /// `File > ROM info…`: snapshots the header, size and digests for the dialog.
    fn open_rom_info(&mut self) {
        let Some(rom) = self.rom_path.clone() else {
            self.error = Some("open a ROM to inspect its header".to_owned());
            return;
        };
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("open a ROM to inspect its header".to_owned());
            return;
        };
        let info = emulator.borrow_mut().rom_info();
        let save = self
            .save_game
            .path()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| save_path_for(&self.settings, &rom));
        self.rom_info = Some(RomInfoView { info, rom, save });
    }

    /// `File > Replace ROM…`: swaps the cartridge without closing the window.
    fn replace_rom_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Game Boy / Game Boy Advance", &["gb", "gbc", "gba"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        self.open_rom(&path);
    }

    /// `File > Save state file…`: writes the state wherever the user picks.
    fn save_state_file_dialog(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("open a ROM before saving a state".to_owned());
            return;
        };
        let mut dialog = rfd::FileDialog::new()
            .add_filter("mGBA state", &["ss", "savestate", "bin"])
            .add_filter("All files", &["*"]);
        if let Some(rom) = self.rom_path.as_ref() {
            let stem = rom
                .file_stem()
                .map_or_else(|| "state".into(), |stem| stem.to_string_lossy());
            dialog = dialog.set_file_name(format!("{stem}.ss"));
        }
        let Some(path) = dialog.save_file() else {
            return;
        };
        let previous = self.state_snapshot();
        match states::save_file(&path, &mut emulator.borrow_mut()) {
            Ok(bytes) => {
                self.remember_state(previous);
                self.notify(format!(
                    "saved state file: {} ({bytes} bytes)",
                    path.display()
                ));
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// `File > Load state file…`: reads a state image from an arbitrary path.
    fn load_state_file_dialog(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("open a ROM before loading a state".to_owned());
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("mGBA state", &["ss", "savestate", "bin"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let previous = self.state_snapshot();
        match states::load_file(&path, &mut emulator.borrow_mut()) {
            Ok(bytes) => {
                self.remember_state(previous);
                self.rewind
                    .reset(&mut emulator.borrow_mut(), self.frames_run as u32);
                self.reapply_core_toggles();
                self.frame_dirty = true;
                self.notify(format!(
                    "loaded state file: {} ({bytes} bytes)",
                    path.display()
                ));
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// `File > Quick save`: writes the most recently used slot.
    fn quick_save(&mut self) {
        let slot = self.settings.last_state_slot;
        self.save_slot(slot);
    }

    /// `File > Quick load`: restores the most recently used slot.
    fn quick_load(&mut self) {
        let slot = self.settings.last_state_slot;
        self.load_slot(slot);
    }

    /// The fast-forward speed as menu/status text (`unlimited` or `8x`).
    fn fast_forward_label(&self) -> String {
        if self.settings.fast_forward_speed == 0 {
            "unlimited".to_owned()
        } else {
            format!("{}x", self.settings.fast_forward_speed)
        }
    }

    /// `Emulation > Increase/Decrease fast-forward speed`.
    fn adjust_fast_forward_speed(&mut self, increase: bool) {
        let current = self.settings.fast_forward_speed;
        let next = if increase {
            if current == 0 {
                current
            } else {
                (current + 1).min(64)
            }
        } else if current == 0 {
            64
        } else {
            current.saturating_sub(1).max(2)
        };
        if next == current {
            return;
        }
        self.settings.fast_forward_speed = next;
        self.settings_dirty = true;
        let label = self.fast_forward_label();
        self.notify(format!("fast-forward speed: {label}"));
    }

    /// `View > Bilinear filtering`.
    fn set_bilinear(&mut self, enabled: bool) {
        if self.settings.bilinear == enabled {
            return;
        }
        self.settings.bilinear = enabled;
        self.settings_dirty = true;
        self.frame_dirty = true;
    }

    /// `View > Interframe blending`.
    fn set_interframe_blend(&mut self, enabled: bool) {
        if self.settings.interframe_blend == enabled {
            return;
        }
        self.settings.interframe_blend = enabled;
        self.settings_dirty = true;
        if !enabled {
            self.blend_previous.clear();
        }
        self.frame_dirty = true;
    }

    /// `View > Interface > Pause on focus loss / minimize`.
    fn set_pause_on_focus_loss(&mut self, enabled: bool) {
        self.settings.pause_on_focus_loss = enabled;
        self.settings_dirty = true;
        self.notify(if enabled {
            "pausing when the window loses focus or is minimized"
        } else {
            "focus/minimize pause disabled"
        });
    }

    /// `View > Hide menu bar` (also Ctrl+M and Esc out of fullscreen).
    fn set_hide_menu(&mut self, hidden: bool) {
        if self.settings.hide_menu == hidden {
            return;
        }
        self.settings.hide_menu = hidden;
        self.settings_dirty = true;
        if hidden {
            self.notify("menu hidden (Ctrl+M shows it)");
        }
    }

    /// Records a disabled/enabled video layer for the loaded platform and applies it live.
    fn set_video_layer(&mut self, id: usize, enabled: bool) {
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        let disabled = match emulator.borrow().kind() {
            PlatformKind::Gb => &mut self.settings.video_layers_gb,
            PlatformKind::Gba => &mut self.settings.video_layers_gba,
        };
        set_disabled(disabled, id, enabled);
        self.settings_dirty = true;
        emulator.borrow_mut().enable_video_layer(id, enabled);
        self.frame_dirty = true;
    }

    /// Records a disabled/enabled audio channel for the loaded platform and applies it live.
    fn set_audio_channel(&mut self, id: usize, enabled: bool) {
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        let disabled = match emulator.borrow().kind() {
            PlatformKind::Gb => &mut self.settings.audio_channels_gb,
            PlatformKind::Gba => &mut self.settings.audio_channels_gba,
        };
        set_disabled(disabled, id, enabled);
        self.settings_dirty = true;
        emulator.borrow_mut().enable_audio_channel(id, enabled);
    }

    /// `Tools > Convert e-Reader card image to raw…`: decodes a photo and saves the raw blocks.
    fn export_ereader_raw(&mut self) {
        let Some(image) = rfd::FileDialog::new()
            .add_filter("e-Reader dotcode", &["png", "bmp"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let raw = match crate::ereader::scan_image(&image) {
            Ok(raw) => raw,
            Err(message) => {
                self.error = Some(format!("cannot scan {}: {message}", image.display()));
                return;
            }
        };
        let blocks = raw.len() / 104;
        let stem = image
            .file_stem()
            .map_or_else(|| "card".into(), |stem| stem.to_string_lossy());
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Raw e-Reader card", &["bin", "raw"])
            .add_filter("All files", &["*"])
            .set_file_name(format!("{stem}.bin"))
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, &raw) {
            Ok(()) => self.notify(format!(
                "e-Reader: wrote {blocks} raw block(s), {} bytes, to {}",
                raw.len(),
                path.display()
            )),
            Err(error) => self.error = Some(format!("cannot write {}: {error}", path.display())),
        }
    }

    /// `Tools > Apply patch to running game…`: reloads the cartridge with an IPS/UPS/BPS patch.
    fn apply_patch_dialog(&mut self) {
        let Some(rom) = self.rom_path.clone() else {
            self.error = Some("open a ROM before applying a patch".to_owned());
            return;
        };
        let Some(patch) = rfd::FileDialog::new()
            .add_filter("IPS/UPS/BPS patch", &["ips", "ups", "bps"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        self.notify(format!("applying patch {}", patch.display()));
        self.open_rom_with_patch(&rom, Some(&patch));
    }

    /// Re-applies the persisted layer/channel switches after a state restore or reset.
    fn reapply_core_toggles(&mut self) {
        if let Some(emulator) = self.emulator.as_ref() {
            apply_core_toggles(&self.settings, &mut emulator.borrow_mut());
        }
    }

    /// `Tools > Game Boy Printer preview`: shows the last printed PNG.
    fn open_printer_preview(&mut self) {
        let Some(path) = self
            .emulator
            .as_ref()
            .and_then(|emulator| emulator.borrow().printer_status())
            .and_then(|status| status.last_path)
        else {
            self.warn("the Game Boy Printer has not printed anything yet");
            return;
        };
        match Preview::load(&path) {
            Ok(preview) => {
                self.printer_preview = Some(preview);
                self.show_printer = true;
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// Enters or leaves fast-forward, muting audio when configured.
    fn set_turbo(&mut self, active: bool) {
        if active == self.turbo_active {
            return;
        }
        self.turbo_active = active;
        self.update_audio_mute();
    }

    /// Applies the mute switch, including the fast-forward mute rule.
    fn update_audio_mute(&mut self) {
        let muted = self.settings.mute
            || (self.turbo_active && self.settings.fast_forward_mute)
            || (self.settings.mute_unfocused && !self.focused);
        if let Some(audio) = self.audio.as_mut() {
            audio.set_muted(muted);
        }
    }

    /// Settings the pause state, keeping the audio queue and the save file in sync.
    fn set_paused(&mut self, paused: bool) {
        let changed = self.paused != paused;
        self.paused = paused;
        if paused {
            self.fps = 0.0;
            self.persist_save();
            if let Some(audio) = self.audio.as_mut() {
                audio.pause();
            }
        } else {
            self.auto_paused = false;
            self.last_update = Instant::now();
            if let Some(audio) = self.audio.as_mut() {
                audio.resume();
            }
        }
        if changed {
            self.notify(if paused { "paused" } else { "running" });
        }
    }

    /// Shows a transient OSD message and keeps it in the status bar.
    fn notify(&mut self, message: impl Into<String>) {
        let message = message.into();
        if self.settings.show_osd {
            self.osd
                .push(message.clone(), OsdKind::Info, Instant::now());
        }
        self.notice = message;
    }

    /// Shows a transient warning; the machine keeps running.
    fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        if self.settings.show_osd {
            self.osd
                .push(message.clone(), OsdKind::Warning, Instant::now());
        }
        self.notice = message;
    }

    /// Selects a post-processing effect and repaints the current frame with it.
    fn set_shader(&mut self, effect: Effect) {
        if self.settings.shader == effect {
            return;
        }
        self.settings.shader = effect;
        if effect.is_gpu() {
            // Retry the shader path on an explicit selection after an earlier failure.
            self.gpu_error = None;
        }
        self.settings_dirty = true;
        self.frame_dirty = true;
    }

    /// Whether this presentation goes through the GLSL presenter.
    fn gpu_frame(&self) -> bool {
        self.link.is_none()
            && self.settings.shader.is_gpu()
            && self.gpu.is_some()
            && self.gpu_error.is_none()
    }

    /// Creates the GLSL presenter on first use, or records why it is unavailable.
    ///
    /// The failure is shown once as a warning; the selected GPU mode then runs its CPU
    /// fallback through [`effects::Processor`].
    fn ensure_gpu(&mut self) {
        if self.gpu.is_some() || self.gpu_error.is_some() {
            return;
        }
        let Some(gl) = self.gl.as_ref() else {
            self.gpu_error = Some("no OpenGL context (glow renderer unavailable)".to_owned());
            self.warn_gpu_failure();
            return;
        };
        match crate::gpu::Renderer::new(gl) {
            Ok(renderer) => {
                eprintln!(
                    "mgba-ui: GPU shader ready ({}): {}",
                    crate::gpu::profile(gl),
                    self.settings.shader.label()
                );
                self.gpu = Some(renderer);
            }
            Err(error) => {
                self.gpu_error = Some(error);
                self.warn_gpu_failure();
            }
        }
    }

    /// Surfaces the shader failure and names the CPU effect now in use.
    fn warn_gpu_failure(&mut self) {
        let fallback = self.settings.shader.cpu_fallback();
        let error = self.gpu_error.as_deref().unwrap_or("unknown error");
        let message = format!(
            "GPU shader failed ({error}); using the CPU {} fallback",
            fallback.label()
        );
        eprintln!("mgba-ui: {message}");
        self.warn(message);
    }

    /// Sets the effect strength, clamped to the settings range.
    fn set_shader_intensity(&mut self, intensity: u8) {
        let intensity = intensity.min(100);
        if self.settings.shader_intensity == intensity {
            return;
        }
        self.settings.shader_intensity = intensity;
        self.settings_dirty = true;
        self.frame_dirty = true;
    }

    /// Selects the Game Boy Advance renderer (`Video > Renderer`) and installs it live.
    fn set_gba_renderer(&mut self, renderer: GbaRenderer) {
        if self.settings.gba_renderer == renderer {
            return;
        }
        self.settings.gba_renderer = renderer;
        self.settings_dirty = true;
        self.gba_gl_error = None;
        self.apply_gba_renderer();
        self.frame_dirty = true;
    }

    /// Makes the GBA machine's installed sink match the persisted renderer choice.
    ///
    /// Called every UI pass; it returns immediately when the sink already matches. A missing
    /// context or a shader compile/link failure installs the software sink again, warns on the
    /// OSD and persists the software choice so the next run starts without the warning.
    fn apply_gba_renderer(&mut self) {
        let want_gl = self.settings.gba_renderer == GbaRenderer::OpenGl;
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        {
            let machine = emulator.borrow();
            if !matches!(&*machine, Emulator::Gba(_)) || machine.gl_active() == want_gl {
                return;
            }
        }
        let gl = self
            .gl_context
            .as_ref()
            .map(crate::gba_gl::Context::reference);
        if want_gl && gl.is_none() {
            self.settings.gba_renderer = GbaRenderer::Software;
            self.settings_dirty = true;
            self.gba_gl_error =
                Some("no OpenGL context (eframe is not using the glow renderer)".to_owned());
            eprintln!("mgba-ui: OpenGL renderer unavailable: no OpenGL context; using software");
            self.warn("OpenGL renderer unavailable: no OpenGL context; using software");
            return;
        }
        let result = emulator.borrow_mut().set_gba_gl(gl);
        match result {
            Ok(Some(version)) => {
                self.gba_gl_error = None;
                eprintln!("mgba-ui: GBA OpenGL renderer active ({version})");
                self.notify(format!("Video: GBA OpenGL renderer ({version})"));
            }
            Ok(None) => {
                if !want_gl {
                    self.notify("Video: GBA software renderer");
                }
            }
            Err(message) => {
                eprintln!("mgba-ui: GBA OpenGL renderer unavailable: {message}; using software");
                self.gba_gl_error = Some(message.clone());
                self.settings.gba_renderer = GbaRenderer::Software;
                self.settings_dirty = true;
                let _ = emulator.borrow_mut().set_gba_gl(None);
                self.warn(format!(
                    "OpenGL renderer unavailable ({message}); using software"
                ));
            }
        }
    }

    /// Replaces the rewind history depth and rebases the ring at the current frame.
    fn set_rewind_frames(&mut self, frames: u32) {
        let frames = frames.min(crate::settings::MAX_REWIND_FRAMES);
        self.settings.rewind_frames = frames;
        self.settings_dirty = true;
        self.rewind = Rewind::new(frames as usize);
        if let Some(emulator) = self.emulator.as_ref() {
            self.rewind
                .reset(&mut emulator.borrow_mut(), self.frames_run as u32);
        }
    }

    /// Steps the timeline back one frame, redrawing the restored position.
    ///
    /// Returns whether a frame was restored; holding the key calls this every update.
    fn rewind_one(&mut self) -> bool {
        let Some(emulator) = self.emulator.as_ref() else {
            self.warn("open a ROM before rewinding");
            return false;
        };
        if self.script.is_some() {
            self.warn("rewind is unavailable while a Lua script is running");
            return false;
        }
        let emulator = Rc::clone(emulator);
        let position = self.frames_run as u32;
        let result = self.rewind.rewind_one(&mut emulator.borrow_mut(), position);
        match result {
            Ok(restored) => {
                // A recording cannot follow the abandoned timeline; finish the file first.
                self.stop_recording();
                self.stop_gif();
                self.frames_run = u64::from(restored.position);
                self.audio_frames = restored.audio_frames;
                self.frameskip_counter = 0;
                self.reapply_core_toggles();
                self.frame_dirty = true;
                if let Some(audio) = self.audio.as_mut() {
                    audio.rewind();
                }
                self.notify(format!(
                    "rewound to frame {} ({:016x})",
                    restored.position, restored.hash
                ));
                true
            }
            Err(message) => {
                self.warn(message);
                false
            }
        }
    }

    /// Finishes an in-progress recording, writing the container trailer.
    fn stop_recording(&mut self) {
        #[cfg(feature = "ffmpeg")]
        {
            let Some(recorder) = self.recorder.take() else {
                return;
            };
            let frames = recorder.frames();
            match recorder.finish() {
                Ok(path) => {
                    self.notify(format!("recorded {frames} frames: {}", path.display()));
                }
                Err(message) => self.error = Some(message),
            }
        }
    }

    /// Starts recording the current machine to `<rom>-<timestamp>.mkv`.
    #[cfg(feature = "ffmpeg")]
    fn start_recording(&mut self) {
        if self.recorder.is_some() {
            self.stop_recording();
            return;
        }
        let Some(emulator) = self.emulator.as_ref() else {
            self.error = Some("open a ROM before recording".to_owned());
            return;
        };
        let (width, height) = emulator.borrow().screen_size();
        let extension = match self.settings.recording_container.as_str() {
            "avi" => "avi",
            "mp4" => "mp4",
            _ => "mkv",
        };
        let path = self.recording_path(extension);
        match Recorder::start(
            path,
            width,
            height,
            &self.settings.recording_container,
            &self.settings.recording_codec,
        ) {
            Ok(recorder) => {
                self.notify(format!(
                    "recording {width}x{height} at {fps} fps: {path}",
                    fps = crate::recorder::RECORDING_FPS,
                    path = recorder.path().display()
                ));
                self.recorder = Some(recorder);
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// Encodes the frame the machine just produced, if recording.
    fn record_frame(&mut self) {
        #[cfg(feature = "ffmpeg")]
        if let Some(recorder) = self.recorder.as_mut()
            && let Some(emulator) = self.emulator.as_ref()
        {
            let result = {
                let guard = emulator.borrow();
                recorder.write_screen(&guard)
            };
            if let Err(message) = result {
                self.error = Some(message);
                self.stop_recording();
            }
        }
        if self.gif_recorder.is_some() {
            self.gif_accumulator = self.gif_accumulator.saturating_add(1);
            let interval = crate::gif_recorder::frame_interval(self.settings.gif_fps);
            if self.gif_accumulator >= interval {
                self.gif_accumulator = 0;
                let result = {
                    let Some(emulator) = self.emulator.as_ref() else {
                        return;
                    };
                    let guard = emulator.borrow();
                    self.gif_recorder
                        .as_mut()
                        .map_or(Ok(()), |recorder| recorder.write_screen(&guard))
                };
                if let Err(message) = result {
                    self.error = Some(message);
                    self.stop_gif();
                }
            }
        }
    }

    /// Captures the current machine state, if a machine is loaded.
    fn state_snapshot(&self) -> Option<Vec<u8>> {
        let state = self.emulator.as_ref()?.borrow_mut().save_state();
        (!state.is_empty()).then_some(state)
    }

    /// Records the state taken before an accepted state-changing action.
    fn remember_state(&mut self, state: Option<Vec<u8>>) {
        if let Some(state) = state {
            self.state_history.push(state);
        }
    }

    /// Applies a state pulled from the undo/redo history.
    fn apply_history_state(&mut self, state: Vec<u8>) -> bool {
        let Some(emulator) = self.emulator.clone() else {
            self.warn("open a ROM before undoing a state");
            return false;
        };
        if !emulator.borrow_mut().load_state(&state) {
            self.error = Some("the core rejected a history state".to_owned());
            return false;
        }
        self.rewind
            .reset(&mut emulator.borrow_mut(), self.frames_run as u32);
        self.reapply_core_toggles();
        self.frame_dirty = true;
        true
    }

    /// `Tools > Undo state`: restores the machine before the last state action.
    fn undo_state(&mut self) {
        let Some(current) = self.state_snapshot() else {
            self.warn("open a ROM before undoing a state");
            return;
        };
        let Some(state) = self.state_history.undo(current) else {
            self.warn("no state change to undo");
            return;
        };
        if self.apply_history_state(state) {
            self.notify(format!("undid a state ({})", self.state_history.summary()));
        }
    }

    /// `Tools > Redo state`: reapplies a state that was undone.
    fn redo_state(&mut self) {
        let Some(current) = self.state_snapshot() else {
            self.warn("open a ROM before redoing a state");
            return;
        };
        let Some(state) = self.state_history.redo(current) else {
            self.warn("no state change to redo");
            return;
        };
        if self.apply_history_state(state) {
            self.notify(format!("redid a state ({})", self.state_history.summary()));
        }
    }

    /// Finishes an in-progress GIF and reports the path.
    fn stop_gif(&mut self) {
        let Some(recorder) = self.gif_recorder.take() else {
            return;
        };
        let frames = recorder.frames();
        match recorder.finish() {
            Ok(path) => self.notify(format!("GIF: {frames} frames: {}", path.display())),
            Err(message) => self.error = Some(message),
        }
    }

    /// Starts a GIF export next to the cartridge, or stops the current one.
    fn start_gif(&mut self) {
        if self.gif_recorder.is_some() {
            self.stop_gif();
            return;
        }
        let Some(emulator) = self.emulator.as_ref() else {
            self.error = Some("open a ROM before exporting a GIF".to_owned());
            return;
        };
        let (width, height) = emulator.borrow().screen_size();
        let default_path = self.output_path("gif");
        let path = rfd::FileDialog::new()
            .add_filter("GIF", &["gif"])
            .set_file_name(
                default_path
                    .file_name()
                    .map_or("movie.gif", |name| name.to_str().unwrap_or("movie.gif")),
            )
            .save_file();
        let Some(path) = path else {
            return;
        };
        match GifRecorder::start(
            path,
            width,
            height,
            self.settings.gif_scale,
            self.settings.gif_fps,
        ) {
            Ok(recorder) => {
                let scale = recorder.scale();
                self.gif_accumulator = 0;
                self.notify(format!(
                    "GIF {width}x{height} x{scale} at {} fps: {}",
                    self.settings.gif_fps,
                    recorder.path().display()
                ));
                self.gif_recorder = Some(recorder);
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// `<rom>-<unix timestamp>.<extension>` next to the cartridge.
    fn output_path(&self, extension: &str) -> PathBuf {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let stem = self.rom_path.as_ref().map_or_else(
            || "mgba-ui".to_owned(),
            |rom| {
                rom.file_stem()
                    .map_or_else(|| "mgba-ui".into(), |stem| stem.to_string_lossy())
                    .into_owned()
            },
        );
        let directory = self
            .rom_path
            .as_ref()
            .and_then(|rom| rom.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let mut candidate = directory.join(format!("{stem}-{timestamp}.{extension}"));
        let mut suffix = 1u32;
        while candidate.exists() {
            candidate = directory.join(format!("{stem}-{timestamp}-{suffix}.{extension}"));
            suffix += 1;
        }
        candidate
    }

    /// The FFmpeg recorder's output path (kept for the feature-specific call sites).
    #[cfg(feature = "ffmpeg")]
    fn recording_path(&self, extension: &str) -> PathBuf {
        self.output_path(extension)
    }

    /// Stores a forced Game Boy model and reloads the current cartridge with it.
    fn set_model(&mut self, model: Option<&str>) {
        self.settings.model = model.map(str::to_owned);
        self.settings_dirty = true;
        self.reload_current();
    }

    /// Stores a platform's boot ROM path and reloads the current cartridge with it.
    fn set_bios(&mut self, gba: bool, path: Option<PathBuf>) {
        let value = path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        if gba {
            self.settings.bios_path_gba = value;
        } else {
            self.settings.bios_path_gb = value;
        }
        self.settings_dirty = true;
        let platform = if gba { "GBA" } else { "Game Boy" };
        match path {
            Some(path) => self.notice = format!("{platform} BIOS: {}", path.display()),
            None => self.notice = format!("{platform} BIOS cleared; the core skips it"),
        }
        self.reload_current();
    }

    /// Reopens the current cartridge with the persisted model/BIOS/patch settings.
    fn reload_current(&mut self) {
        let Some(path) = self.rom_path.clone() else {
            return;
        };
        let patch = crate::patcher::sidecar_with_dir(&path, patch_dir(&self.settings).as_deref());
        self.open_rom_with_patch(&path, patch.as_deref());
    }

    /// Resizes the window to the framebuffer at `scale` and remembers the choice.
    fn set_scale(&mut self, ctx: &egui::Context, scale: usize) {
        self.settings.scale = Some(scale);
        self.settings_dirty = true;
        let (width, height) = self.image_size;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
            (width * scale) as f32,
            (height * scale + 96) as f32,
        )));
    }

    /// Opens a ROM, applying a sidecar `.ips`/`.ups` from the patch directory or next to it.
    fn open_rom(&mut self, path: &Path) {
        let patch = crate::patcher::sidecar_with_dir(path, patch_dir(&self.settings).as_deref());
        self.open_rom_with_patch(path, patch.as_deref());
    }

    /// Opens a ROM after applying `patch`, if given, and the persisted BIOS.
    fn open_rom_with_patch(&mut self, path: &Path, patch: Option<&Path>) {
        let (mut rom, entry) = match Emulator::read_rom_entry(path) {
            Ok(loaded) => loaded,
            Err(message) => {
                self.error = Some(message);
                return;
            }
        };
        let gba = crate::gba::is_gba_rom(&rom);
        let mut warnings = Vec::new();
        let mut applied = None;
        if let Some(patch_path) = patch {
            match crate::patcher::apply_file(&rom, patch_path) {
                Ok(result) => {
                    applied = Some(format!("{} patch {}", result.label(), patch_path.display()));
                    rom = result.rom;
                }
                Err(message) => warnings.push(message),
            }
        }
        let override_key = crate::overrides_dialog::rom_key(&rom);
        let bios_path = self
            .settings
            .bios_for(override_key.as_deref(), gba)
            .map(str::to_owned);
        let mut bios = match bios_path.as_deref().map(Path::new) {
            Some(path) => match Emulator::read_bios(path) {
                Ok(bios) => Some(bios),
                Err(message) => {
                    warnings.push(message);
                    None
                }
            },
            None => None,
        };
        let model = self.settings.model.clone();
        let mut result = Emulator::from_rom_gui(rom.clone(), model.as_deref(), bios.as_deref());
        if result.is_err() && bios.is_some() {
            let message = result.err().unwrap_or_default();
            warnings.push(format!("{message}; continuing without the BIOS"));
            bios = None;
            result = Emulator::from_rom_gui(rom, model.as_deref(), None);
        }
        match result {
            Ok(emulator) => {
                let bios_note = if bios.is_some() { " with BIOS" } else { "" };
                let patch_note =
                    applied.map_or_else(String::new, |applied| format!(" [{applied}]"));
                let entry_note = entry
                    .as_deref()
                    .map_or_else(String::new, |entry| format!(" [{entry}]"));
                self.notice = format!(
                    "loaded {}{entry_note}{bios_note}{patch_note}",
                    path.display()
                );
                self.error = (!warnings.is_empty()).then(|| warnings.join("; "));
                self.install(emulator, Some(path.to_path_buf()));
            }
            Err(message) => {
                warnings.push(message);
                self.error = Some(warnings.join("; "));
            }
        }
    }

    /// `Tools > Link session…`: picks player 2's ROM and attaches both machines.
    fn start_link(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("load a ROM before starting a link session".to_owned());
            return;
        };
        if self.link.is_some() {
            self.error = Some("a link session is already running".to_owned());
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Game Boy / Game Boy Advance", &["gb", "gbc", "gba"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let rom = match Emulator::read_rom(&path) {
            Ok(rom) => rom,
            Err(message) => {
                self.error = Some(message);
                return;
            }
        };
        let gba = crate::gba::is_gba_rom(&rom);
        let bios = match self.settings.bios_for(None, gba).map(Path::new) {
            Some(path) => Emulator::read_bios(path).ok(),
            None => None,
        };
        let model = self.settings.model.clone();
        let mut result = Emulator::from_rom_gui(rom.clone(), model.as_deref(), bios.as_deref());
        if result.is_err() && bios.is_some() {
            result = Emulator::from_rom_gui(rom, model.as_deref(), None);
        }
        let player2 = match result {
            Ok(player2) => player2,
            Err(message) => {
                self.error = Some(message);
                return;
            }
        };
        let mut player1 = emulator.borrow_mut();
        match LinkSession::new(&mut player1, player2) {
            Ok(session) => {
                let platform = session.platform();
                self.link = Some(session);
                self.link_texture = None;
                self.link_dirty = true;
                self.notice = format!(
                    "link session: {} player 1 / player 2 (player 2: U/O A/B, P Start, Y Select, I/J/K/L d-pad)",
                    platform.label()
                );
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// `Tools > Stop link session`.
    fn stop_link(&mut self) {
        let Some(mut link) = self.link.take() else {
            return;
        };
        if let Some(emulator) = self.emulator.clone() {
            link.stop(&mut emulator.borrow_mut());
        }
        self.link_texture = None;
        self.link_dirty = false;
        self.notice = "link session stopped".to_owned();
    }

    /// `Tools > Dolphin link`: attaches the TCP client with the dialog's host and ports.
    fn connect_dolphin(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("load a GBA ROM before connecting Dolphin".to_owned());
            return;
        };
        let parse = |value: &str, default: u16, name: &str| -> Result<u16, String> {
            if value.trim().is_empty() {
                return Ok(default);
            }
            value
                .trim()
                .parse::<u16>()
                .map_err(|_| format!("invalid {name} port: {value}"))
        };
        let data_port = match parse(
            &self.dolphin_data_port,
            crate::peripherals::DOLPHIN_DATA_PORT,
            "data",
        ) {
            Ok(port) => port,
            Err(message) => {
                self.error = Some(message);
                return;
            }
        };
        let clock_port = match parse(
            &self.dolphin_clock_port,
            crate::peripherals::DOLPHIN_CLOCK_PORT,
            "clock",
        ) {
            Ok(port) => port,
            Err(message) => {
                self.error = Some(message);
                return;
            }
        };
        let host = self.dolphin_host.trim().to_owned();
        match emulator
            .borrow_mut()
            .attach_dolphin(&host, data_port, clock_port)
        {
            Ok(()) => {
                let status = emulator.borrow().dolphin_status();
                self.notice = status
                    .map_or_else(|| "Dolphin: attached".to_owned(), |status| status.summary());
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// `Tools > Dolphin link`: drops the sockets and the serial driver.
    fn disconnect_dolphin(&mut self) {
        if let Some(emulator) = self.emulator.as_ref() {
            emulator.borrow_mut().detach_dolphin();
        }
        self.notice = "Dolphin: disconnected".to_owned();
    }

    /// `Tools > Game Boy Player`: attaches or detaches the player driver.
    fn toggle_gbp(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("load a GBA ROM before attaching the Game Boy Player".to_owned());
            return;
        };
        let attached = emulator.borrow().gbp_status().is_some();
        if attached {
            emulator.borrow_mut().detach_gbp();
            self.notice = "Game Boy Player: detached".to_owned();
            return;
        }
        match emulator.borrow_mut().attach_gbp() {
            Ok(()) => {
                let status = emulator.borrow().gbp_status();
                self.notice = status.map_or_else(
                    || "Game Boy Player: attached".to_owned(),
                    |status| status.summary(),
                );
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// `Tools > Game Boy Printer`: attaches or detaches the printer.
    fn toggle_printer(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("load a Game Boy ROM before attaching the printer".to_owned());
            return;
        };
        let attached = emulator.borrow().printer_status().is_some();
        if attached {
            emulator.borrow_mut().detach_printer();
            self.notice = "printer: detached".to_owned();
            return;
        }
        let base = crate::peripherals::rom_stem(self.rom_path.as_deref());
        match emulator.borrow_mut().attach_printer(base) {
            Ok(()) => self.notice = "printer: attached".to_owned(),
            Err(message) => self.error = Some(message),
        }
    }

    fn open_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Game Boy / Game Boy Advance", &["gb", "gbc", "gba"])
            .add_filter("All files", &["*"])
            .pick_file()
        {
            self.open_rom(&path);
        }
    }

    /// `File > Open ROM with Patch…`: pick the cartridge, then the `.ips`/`.ups` file.
    fn open_patch_dialog(&mut self) {
        let Some(rom) = rfd::FileDialog::new()
            .add_filter("Game Boy / Game Boy Advance", &["gb", "gbc", "gba"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let Some(patch) = rfd::FileDialog::new()
            .add_filter("IPS/UPS patch", &["ips", "ups", "bps"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        self.open_rom_with_patch(&rom, Some(&patch));
    }

    fn bios_dialog(&mut self, gba: bool) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Boot ROM", &["bin", "rom", "bios"])
            .add_filter("All files", &["*"])
            .pick_file()
        {
            self.set_bios(gba, Some(path));
        }
    }

    fn script_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Lua script", &["lua"])
            .pick_file()
        {
            self.run_script(&path);
        }
    }

    fn run_script(&mut self, path: &Path) {
        let Some(emulator) = self.emulator.as_ref() else {
            self.error = Some("open a ROM before running a script".to_owned());
            return;
        };
        let Some(path_text) = path.to_str() else {
            self.error = Some(format!("{} is not valid UTF-8", path.display()));
            return;
        };
        let core = Rc::clone(emulator);
        let (width, height) = core.borrow().screen_size();
        let screenshot = script_screenshot(&core);
        let errors = Rc::clone(&self.script_errors);
        let output = Rc::new(RefCell::new(Vec::new()));
        self.script_output = Rc::clone(&output);
        match Runtime::start(
            core,
            path_text,
            screenshot,
            (width as u32, height as u32),
            Rc::clone(&errors),
            Rc::clone(&output),
        ) {
            Ok(runtime) => {
                self.script = Some(runtime);
                self.script_path = Some(path.to_path_buf());
                self.notice = format!("script: {}", path.display());
                self.frame_dirty = true;
                self.error = None;
            }
            Err(ScriptError::Reported) => {
                self.script = None;
                let message = errors
                    .borrow()
                    .last()
                    .cloned()
                    .unwrap_or_else(|| format!("the Lua script {} failed", path.display()));
                self.error = Some(message.clone());
                self.script_error(message);
            }
            Err(ScriptError::Message(message)) => {
                self.script = None;
                self.error = Some(message.clone());
                self.script_error(message);
            }
        }
    }

    /// Creates an empty Lua console for the open machine, if none is running.
    fn ensure_script(&mut self) -> bool {
        if self.script.is_some() {
            return true;
        }
        let Some(emulator) = self.emulator.as_ref() else {
            self.error = Some("open a ROM before using the scripting console".to_owned());
            return false;
        };
        let core = Rc::clone(emulator);
        let (width, height) = core.borrow().screen_size();
        let screenshot = script_screenshot(emulator);
        let output = Rc::new(RefCell::new(self.script_output.borrow().clone()));
        match Runtime::console(
            core,
            screenshot,
            (width as u32, height as u32),
            Rc::clone(&self.script_errors),
            Rc::clone(&output),
        ) {
            Ok(runtime) => {
                self.script = Some(runtime);
                self.script_output = output;
                true
            }
            Err(ScriptError::Message(message)) => {
                self.script_error(message);
                false
            }
            Err(ScriptError::Reported) => false,
        }
    }

    /// Reports a script failure inline, in the status bar and as an error OSD.
    fn script_error(&mut self, message: String) {
        self.notice = message.clone();
        self.osd
            .push(message.clone(), OsdKind::Error, Instant::now());
        let line = format!("error: {message}");
        let mut output = self.script_output.borrow_mut();
        if output.last() == Some(&line) {
            return;
        }
        if output.len() >= 400 {
            output.remove(0);
        }
        output.push(line);
    }

    /// Stops the running script, keeping the console output for inspection.
    fn stop_script(&mut self) {
        let Some(script) = self.script.take() else {
            self.notice = "no script is running".to_owned();
            return;
        };
        script.stop();
        self.notice = "script stopped".to_owned();
        self.frame_dirty = true;
    }

    /// Stops and starts the current script (or the autorun script) again.
    fn restart_script(&mut self) {
        let path = self
            .script_path
            .clone()
            .or_else(|| self.settings.autorun_script.clone().map(PathBuf::from));
        let Some(path) = path else {
            self.notice = "no script path to restart".to_owned();
            return;
        };
        self.stop_script();
        self.run_script(&path);
    }

    /// Evaluates one Lua console line and shows the result or error.
    fn eval_script(&mut self, line: &str) {
        if !self.ensure_script() {
            return;
        }
        let Some(script) = self.script.as_ref() else {
            return;
        };
        let output = Rc::clone(&self.script_output);
        match script.eval(line) {
            Ok(()) => self.script_errors.borrow_mut().clear(),
            Err(message) => {
                if output.borrow().last().map(String::as_str) != Some(message.as_str()) {
                    let mut output = output.borrow_mut();
                    if output.len() >= 400 {
                        output.remove(0);
                    }
                    output.push(format!("error: {message}"));
                }
                self.notice = message.clone();
                self.osd.push(message, OsdKind::Error, Instant::now());
            }
        }
    }

    fn script_history_prev(&mut self) {
        if self.script_history.is_empty() {
            return;
        }
        let index = match self.script_history_index {
            Some(0) => 0,
            Some(index) => index - 1,
            None => self.script_history.len() - 1,
        };
        self.script_history_index = Some(index);
        self.script_input = self.script_history[index].clone();
    }

    fn script_history_next(&mut self) {
        let Some(index) = self.script_history_index else {
            return;
        };
        if index + 1 < self.script_history.len() {
            self.script_history_index = Some(index + 1);
            self.script_input = self.script_history[index + 1].clone();
        } else {
            self.script_history_index = None;
            self.script_input.clear();
        }
    }

    fn script_history_push(&mut self, line: &str) {
        if self.script_history.last().map(String::as_str) != Some(line) {
            self.script_history.push(line.to_owned());
            if self.script_history.len() > 100 {
                self.script_history.remove(0);
            }
        }
        self.script_history_index = None;
    }

    /// Opens the slot browser in `mode`, listing the configured state directory.
    fn open_state_browser(&mut self, mode: StateMode) {
        let Some(rom) = self.state_base() else {
            self.error = Some("the ROM was not loaded from a file".to_owned());
            return;
        };
        self.state_browser = Some(StateBrowser::open(rom, mode));
    }

    /// The path slot files are derived from: the ROM, or its name inside the state directory.
    fn state_base(&self) -> Option<PathBuf> {
        self.rom_path
            .as_ref()
            .map(|rom| state_base_for(&self.settings, rom))
    }

    /// Re-reads the open browser after a save, load or delete changed a slot.
    fn refresh_state_browser(&mut self) {
        if let Some(browser) = self.state_browser.as_mut() {
            browser.reload();
        }
    }

    /// Writes state, thumbnail and sidecar for `slot`; returns whether it succeeded.
    fn save_slot(&mut self, slot: u8) -> bool {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("open a ROM before saving a state".to_owned());
            return false;
        };
        let Some(rom) = self.state_base() else {
            self.error = Some("the ROM was not loaded from a file".to_owned());
            return false;
        };
        ensure_parent(&rom);
        let previous = self.state_snapshot();
        match states::save(&rom, slot, &mut emulator.borrow_mut()) {
            Ok(info) => {
                self.remember_state(previous);
                self.settings.last_state_slot = slot;
                self.settings_dirty = true;
                self.notify(format!(
                    "saved slot {slot}: {} (+ thumbnail)",
                    info.paths.state.display()
                ));
                self.refresh_state_browser();
                true
            }
            Err(message) => {
                self.error = Some(message);
                self.refresh_state_browser();
                false
            }
        }
    }

    /// Restores `slot` into the machine; returns whether it succeeded.
    fn load_slot(&mut self, slot: u8) -> bool {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("open a ROM before loading a state".to_owned());
            return false;
        };
        let Some(rom) = self.state_base() else {
            self.error = Some("the ROM was not loaded from a file".to_owned());
            return false;
        };
        let previous = self.state_snapshot();
        match states::load(&rom, slot, &mut emulator.borrow_mut()) {
            Ok(_) => {
                self.remember_state(previous);
                // The machine jumped to a different timeline; rebase the ring so new captures
                // stay contiguous and the pre-load future cannot be rewound into.
                self.rewind
                    .reset(&mut emulator.borrow_mut(), self.frames_run as u32);
                self.reapply_core_toggles();
                let path = states::SlotPaths::for_rom(&rom, slot).state;
                self.settings.last_state_slot = slot;
                self.settings_dirty = true;
                self.notify(format!("loaded slot {slot}: {}", path.display()));
                self.frame_dirty = true;
                self.refresh_state_browser();
                true
            }
            Err(message) => {
                self.error = Some(message);
                false
            }
        }
    }

    /// Writes the quick-save slot on the configured autosave interval.
    fn autosave(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        let Some(rom) = self.state_base() else {
            return;
        };
        let slot = self.settings.last_state_slot;
        ensure_parent(&rom);
        match states::save(&rom, slot, &mut emulator.borrow_mut()) {
            Ok(info) => {
                self.last_autosave = Instant::now();
                self.notify(format!(
                    "autosaved slot {slot}: {}",
                    info.paths.state.display()
                ));
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// Removes a slot's state, thumbnail and sidecar; returns whether anything was removed.
    fn delete_slot(&mut self, slot: u8) -> bool {
        let Some(rom) = self.state_base() else {
            self.error = Some("the ROM was not loaded from a file".to_owned());
            return false;
        };
        match states::delete(&rom, slot) {
            Ok(()) => {
                self.notify(format!("deleted slot {slot}"));
                self.refresh_state_browser();
                true
            }
            Err(message) => {
                self.error = Some(message);
                self.refresh_state_browser();
                false
            }
        }
    }

    fn screenshot(&mut self) {
        let Some(emulator) = self.emulator.as_ref() else {
            self.error = Some("open a ROM before taking a screenshot".to_owned());
            return;
        };
        let (width, height) = emulator.borrow().screen_size();
        let mut frame = vec![0u32; width * height];
        if !emulator.borrow().copy_screen(&mut frame, width, height) {
            self.error = Some("the renderer produced no framebuffer".to_owned());
            return;
        }
        let path = self.screenshot_path();
        ensure_parent(&path);
        match write_image(&path, &frame, width, height) {
            Ok(()) => {
                self.notify(format!("screenshot: {}", path.display()));
                match Preview::load(&path) {
                    Ok(preview) => self.preview = Some(preview),
                    Err(message) => self.error = Some(message),
                }
            }
            Err(message) => self.error = Some(message),
        }
    }

    /// `Tools > Scan e-Reader dotcodes…`: decodes a card image and queues it on the e-Reader.
    fn scan_ereader(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            self.error = Some("load an e-Reader Game Boy Advance ROM first".to_owned());
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("e-Reader dotcode", &["png", "bmp"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        match crate::ereader::scan_image(&path) {
            Ok(raw) => {
                let blocks = raw.len() / 104;
                match emulator.borrow_mut().queue_ereader_card(&raw) {
                    Ok(()) => {
                        self.notice = format!(
                            "e-Reader: queued {blocks}-block card from {}",
                            path.display()
                        );
                    }
                    Err(message) => self.error = Some(message),
                }
            }
            Err(message) => {
                self.error = Some(format!("cannot scan {}: {message}", path.display()));
            }
        }
    }

    /// `<rom>-<unix timestamp>.png`, in the screenshot directory or next to the cartridge.
    fn screenshot_path(&self) -> PathBuf {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let Some(rom) = self.rom_path.as_ref() else {
            return PathBuf::from(format!("mgba-ui-{timestamp}.png"));
        };
        let stem = rom
            .file_stem()
            .map_or_else(|| "mgba-ui".into(), |stem| stem.to_string_lossy());
        let name = format!("{stem}-{timestamp}.png");
        match self.settings.screenshot_directory.as_deref().map(Path::new) {
            Some(directory) if !directory.as_os_str().is_empty() => directory.join(name),
            _ => rom.with_file_name(name),
        }
    }

    fn add_cheat_code(&mut self, code: &str) {
        let Some(cheats) = self.cheats.as_mut() else {
            self.cheat_error = Some("open a ROM before adding cheats".to_owned());
            return;
        };
        let Some(emulator) = self.emulator.as_ref() else {
            self.cheat_error = Some("open a ROM before adding cheats".to_owned());
            return;
        };
        let result = cheats.add(&mut emulator.borrow_mut(), code);
        match result {
            Ok(()) => {
                self.cheat_error = None;
                self.notify(format!("cheat applied: {code}"));
            }
            Err(message) => {
                self.osd
                    .push(message.clone(), OsdKind::Error, Instant::now());
                self.cheat_error = Some(message);
            }
        }
    }

    fn remove_cheat(&mut self, index: usize) {
        let Some(cheats) = self.cheats.as_mut() else {
            return;
        };
        let Some(emulator) = self.emulator.as_ref() else {
            return;
        };
        if let Err(message) = cheats.remove(&mut emulator.borrow_mut(), index) {
            self.cheat_error = Some(message);
        }
    }

    fn handle_actions(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                // Pause, reset, screenshot, fullscreen and rewind are menu actions with
                // rebindable shortcuts; the ported hotkey classifier also reports them, so
                // they are ignored here to avoid firing twice.
                Action::TogglePause
                | Action::Reset
                | Action::Screenshot
                | Action::ToggleFullscreen
                | Action::Rewind(_) => {}
                Action::Pause => self.set_paused(true),
                Action::SaveState(slot) => {
                    self.save_slot(slot);
                }
                Action::LoadState(slot) => {
                    self.load_slot(slot);
                }
                Action::FrameAdvance => {
                    // Ctrl+N steps exactly one frame while paused.
                    if self.paused {
                        self.step_frame();
                    }
                }
                Action::AudioWait(_) | Action::None => {}
                Action::Debugger => self.debugger.open = true,
                Action::Emulated { .. } => {}
            }
        }
    }

    /// Resets the machine and rebases the rewind ring and state history.
    fn reset_machine(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        let previous = self.state_snapshot();
        emulator.borrow_mut().reset();
        self.obj_offset = (0, 0);
        self.window_offsets = [(0, 0); 2];
        self.rewind.reset(&mut emulator.borrow_mut(), 0);
        self.reapply_core_toggles();
        self.audio_frames = 0;
        self.frames_run = 0;
        self.frame_dirty = true;
        self.debugger.clear_hit();
        self.remember_state(previous);
    }

    /// Runs the menu actions whose configured shortcut was pressed this frame.
    fn handle_menu_actions(&mut self, ctx: &egui::Context, actions: Vec<&'static str>) {
        for id in actions {
            match id {
                "open_rom" => self.open_dialog(),
                "open_rom_patch" => self.open_patch_dialog(),
                "pause" => {
                    if self.emulator.is_some() {
                        self.set_paused(!self.paused);
                    }
                }
                "reset" => self.reset_machine(),
                "fast_forward" => {
                    self.turbo_toggle = !self.turbo_toggle;
                    self.set_turbo(self.turbo_toggle && self.emulator.is_some() && !self.paused);
                }
                "quick_save" => self.quick_save(),
                "quick_load" => self.quick_load(),
                "save_state" => self.open_state_browser(StateMode::Save),
                "load_state" => self.open_state_browser(StateMode::Load),
                "undo_state" => self.undo_state(),
                "redo_state" => self.redo_state(),
                "screenshot" => self.screenshot(),
                "fullscreen" => {
                    let fullscreen =
                        ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
                }
                "hide_menu" => {
                    let hidden = self.settings.hide_menu;
                    self.set_hide_menu(!hidden);
                }
                "mute" => {
                    self.settings.mute = !self.settings.mute;
                    self.settings_dirty = true;
                    self.update_audio_mute();
                    let label = if self.settings.mute {
                        "muted"
                    } else {
                        "unmuted"
                    };
                    self.notify(format!("audio {label}"));
                }
                "increase_speed" => self.adjust_fast_forward_speed(true),
                "decrease_speed" => self.adjust_fast_forward_speed(false),
                // "rewind" is a held action, handled by the update loop.
                _ => {}
            }
        }
    }

    fn step_frame(&mut self) {
        let Some(emulator) = self.emulator.clone() else {
            return;
        };
        let keys = self.input.keys() | self.pad_keys | self.autofire.advance();
        emulator.borrow_mut().set_keys(keys);
        let before = emulator.borrow().frame_counter();
        let frame_started = Instant::now();
        let hooked = self.debugger.has_run_hooks();
        let link_keys = self.link_keys;
        let hit = if let Some(link) = self.link.as_mut() {
            link.step(&mut emulator.borrow_mut(), keys, link_keys);
            self.link_dirty = true;
            None
        } else if let Some(script) = self.script.as_ref() {
            script.run_frame();
            None
        } else {
            let mut guard = emulator.borrow_mut();
            let hit = self.debugger.run_frame(&mut guard);
            if hooked {
                // The instruction-stepping path never reaches the session's `run_frame`, so
                // drain the audio the stepped instructions produced before it accumulates.
                guard.drain_audio();
            }
            hit
        };
        if let Some(cheats) = self.cheats.as_mut() {
            cheats.apply(&mut emulator.borrow_mut());
        }
        let samples = {
            let guard = emulator.borrow();
            if let Some(audio) = self.audio.as_mut() {
                audio.push(guard.audio_samples());
            }
            guard.audio_samples().len()
        };
        if let Some(audio) = self.audio.as_mut() {
            audio.tick();
        }
        if emulator.borrow().frame_counter() != before {
            self.frames_run += 1;
            if let Some(recorder) = self.video_log.as_mut() {
                recorder.note_frame();
            }
            self.audio_frames += samples as u64;
            self.frame_history
                .record(frame_started.elapsed(), emulator.borrow().frame_cycles());
            if self.rewind.is_enabled() && self.link.is_none() && !self.turbo_active {
                self.rewind.capture(
                    &mut emulator.borrow_mut(),
                    self.frames_run as u32,
                    self.audio_frames,
                );
            }
            self.record_frame();
            // Frameskip: present one frame out of `frameskip + 1`; the machine still runs all.
            self.frameskip_counter += 1;
            if self.frameskip_counter > self.settings.frameskip {
                self.frameskip_counter = 0;
                self.frame_dirty = true;
            }
            self.fps_frames += 1;
            let elapsed = self.fps_since.elapsed();
            if elapsed >= Duration::from_millis(500) {
                self.fps = self.fps_frames as f32 / elapsed.as_secs_f32();
                self.fps_frames = 0;
                self.fps_since = Instant::now();
            }
        } else {
            self.frame_dirty = true;
        }
        if let Some(hit) = hit {
            self.debugger.set_hit(hit);
            self.set_paused(true);
        }
    }

    fn update_texture(&mut self, ctx: &egui::Context) {
        if self.link_dirty {
            self.link_dirty = false;
            if let Some(link) = self.link.as_ref()
                && let Some(size) = link.update_texture(ctx, &mut self.link_texture)
            {
                self.link_size = size;
            }
        }
        let Some(emulator) = self.emulator.as_ref() else {
            self.texture = None;
            return;
        };
        if !self.frame_dirty {
            return;
        }
        let (width, height) = emulator.borrow().screen_size();
        if width == 0 || height == 0 {
            self.texture = None;
            return;
        }
        // Copy the visible frame into the reused staging buffer, then either upload it to the
        // GL texture for the GLSL presenter or run the CPU shader on it and build the egui
        // texture. GPU modes fall back to their CPU effect when the shader path failed.
        self.frame_buffer.resize(width * height, 0);
        let copied = emulator.borrow().with_pixels(|stride, source| {
            if source.len() < stride * height || stride < width {
                return false;
            }
            for y in 0..height {
                self.frame_buffer[y * width..(y + 1) * width]
                    .copy_from_slice(&source[y * stride..y * stride + width]);
            }
            true
        });
        if !copied {
            return;
        }
        let pixels = width * height;
        if self.settings.interframe_blend {
            if self.blend_previous.len() == pixels {
                // Qt draws the previous raw frame, then the current one at 50% over it; the
                // stored frame stays unblended so trails do not accumulate.
                for index in 0..pixels {
                    let current = self.frame_buffer[index];
                    let previous = self.blend_previous[index];
                    self.blend_previous[index] = current;
                    self.frame_buffer[index] = blend_pixel(current, previous);
                }
            } else {
                self.blend_previous.clear();
                self.blend_previous
                    .extend_from_slice(&self.frame_buffer[..pixels]);
            }
        }
        let gl_error = emulator.borrow().take_gl_error();
        if let Some(message) = gl_error
            && self.gba_gl_error.as_deref() != Some(message.as_str())
        {
            eprintln!("mgba-ui: {message}");
            self.gba_gl_error = Some(message.clone());
            self.warn(format!("{message}; showing the last frame"));
        }
        if self.settings.shader.is_gpu() && self.link.is_none() {
            self.ensure_gpu();
        }
        if self.gpu_frame() {
            let pixels = &self.frame_buffer[..width * height];
            if let (Some(gl), Some(gpu)) = (self.gl.as_ref(), self.gpu.as_ref()) {
                gpu.upload(gl, pixels, width, height);
            }
            self.image_size = (width, height);
            self.frame_dirty = false;
            return;
        }
        let effect = self.settings.shader.cpu_fallback();
        self.shader_processor.apply(
            effect,
            self.settings.shader_intensity,
            &mut self.frame_buffer[..width * height],
            width,
            height,
        );
        let pixels: Vec<egui::Color32> = self.frame_buffer[..width * height]
            .iter()
            .map(|&pixel| {
                egui::Color32::from_rgb(
                    (pixel & 0xFF) as u8,
                    ((pixel >> 8) & 0xFF) as u8,
                    ((pixel >> 16) & 0xFF) as u8,
                )
            })
            .collect();
        self.image_size = (width, height);
        let image = egui::ColorImage::new([width, height], pixels);
        let options = if self.settings.bilinear {
            egui::TextureOptions::LINEAR
        } else {
            egui::TextureOptions::NEAREST
        };
        match self.texture.as_mut() {
            Some(texture) => texture.set(image, options),
            None => {
                self.texture = Some(ctx.load_texture("framebuffer", image, options));
            }
        }
        self.frame_dirty = false;
    }

    fn view(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let rect = ui.available_rect_before_wrap();
            if self.link.is_some() {
                let gap = 4.0;
                let half = ((rect.width() - gap) / 2.0).max(1.0);
                let left = egui::Rect::from_min_size(rect.min, egui::vec2(half, rect.height()));
                let right = egui::Rect::from_min_size(
                    egui::pos2(rect.min.x + half + gap, rect.min.y),
                    egui::vec2(half, rect.height()),
                );
                self.paint_buffer(ui, left, true);
                self.paint_buffer(ui, right, false);
                let painter = ui.painter();
                painter.text(
                    left.min + egui::vec2(6.0, 4.0),
                    egui::Align2::LEFT_TOP,
                    "Player 1",
                    egui::TextStyle::Body.resolve(ui.style()),
                    egui::Color32::WHITE,
                );
                painter.text(
                    right.min + egui::vec2(6.0, 4.0),
                    egui::Align2::LEFT_TOP,
                    "Player 2",
                    egui::TextStyle::Body.resolve(ui.style()),
                    egui::Color32::WHITE,
                );
                self.paint_osd(ui, rect);
                return;
            }
            if self.texture.is_none() && !self.gpu_frame() {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "No ROM loaded — File > Open ROM…",
                    egui::TextStyle::Heading.resolve(ui.style()),
                    egui::Color32::GRAY,
                );
                self.paint_osd(ui, rect);
                return;
            }
            self.paint_buffer(ui, rect, true);
            self.paint_osd(ui, rect);
        });
    }

    /// Draws the live OSD stack over the bottom-left corner of the framebuffer.
    fn paint_osd(&self, ui: &egui::Ui, rect: egui::Rect) {
        if !self.settings.show_osd || self.osd.is_empty() {
            return;
        }
        let painter = ui.painter();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let padding = egui::vec2(8.0, 4.0);
        let mut bottom = rect.bottom() - 8.0;
        for message in self.osd.messages().iter().rev() {
            let color = match message.kind {
                OsdKind::Info => egui::Color32::WHITE,
                OsdKind::Warning => egui::Color32::from_rgb(0xF0, 0xC0, 0x50),
                OsdKind::Error => egui::Color32::from_rgb(0xFF, 0x70, 0x70),
            };
            let galley = painter.layout_no_wrap(message.text.clone(), font.clone(), color);
            let size = galley.size();
            let background = egui::Rect::from_min_size(
                egui::pos2(rect.left() + 8.0, bottom - size.y - padding.y * 2.0),
                size + padding * 2.0,
            );
            painter.rect_filled(background, 4.0, egui::Color32::from_black_alpha(170));
            painter.galley(background.min + padding, galley, color);
            bottom = background.top() - 4.0;
        }
    }

    /// Draws one machine's framebuffer centred inside `rect`.
    fn paint_buffer(&self, ui: &egui::Ui, rect: egui::Rect, player1: bool) {
        let (width, height) = if player1 {
            self.image_size
        } else {
            self.link_size
        };
        if width == 0 || height == 0 {
            return;
        }
        let gpu = if player1 && self.gpu_frame() {
            self.gpu.as_ref()
        } else {
            None
        };
        let texture = if player1 {
            self.texture.as_ref()
        } else {
            self.link_texture.as_ref()
        };
        if gpu.is_none() && texture.is_none() {
            let label = if player1 {
                "player 1"
            } else {
                "player 2 starting…"
            };
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::TextStyle::Body.resolve(ui.style()),
                egui::Color32::GRAY,
            );
            return;
        }
        let available = rect.size();
        let size = if self.settings.lock_aspect_ratio {
            let fit = (available.x / width as f32).min(available.y / height as f32);
            let scale = if self.integer_scale {
                fit.floor().max(1.0)
            } else {
                fit
            };
            egui::vec2(width as f32 * scale, height as f32 * scale)
        } else {
            available
        };
        let image_rect = egui::Rect::from_center_size(rect.center(), size);
        if let Some(gpu) = gpu {
            let time = ui.input(|input| input.time) as f32;
            gpu.set_uniforms(self.settings.shader, self.settings.shader_intensity, time);
            ui.painter().add(egui::PaintCallback {
                rect: image_rect,
                callback: gpu.callback(),
            });
            return;
        }
        let Some(texture) = texture else {
            return;
        };
        ui.painter().image(
            texture.id(),
            image_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    }

    fn menus(&mut self, ui: &mut egui::Ui) {
        if self.settings.hide_menu {
            return;
        }
        let ctx = ui.ctx().clone();
        egui::Panel::top("menubar").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui
                        .add(
                            egui::Button::new("Open ROM…")
                                .shortcut_text(shortcuts::text(&self.settings, "open_rom")),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.open_dialog();
                    }
                    if ui
                        .add(
                            egui::Button::new("Open ROM with Patch…")
                                .shortcut_text(shortcuts::text(&self.settings, "open_rom_patch")),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.open_patch_dialog();
                    }
                    if ui.button("ROM library…").clicked() {
                        ui.close();
                        self.library.open_window();
                    }
                    ui.menu_button("Recent ROMs", |ui| {
                        if self.settings.recent_roms.is_empty() {
                            ui.label("No recent ROMs");
                        }
                        let mut open = None;
                        for path in self.settings.recent_roms.clone() {
                            let candidate = PathBuf::from(&path);
                            let label = candidate.file_name().map_or_else(
                                || path.clone(),
                                |name| name.to_string_lossy().into_owned(),
                            );
                            if ui
                                .add_enabled(candidate.is_file(), egui::Button::new(label))
                                .on_hover_text(&path)
                                .clicked()
                            {
                                open = Some(candidate);
                            }
                        }
                        ui.separator();
                        if ui
                            .add_enabled(
                                !self.settings.recent_roms.is_empty(),
                                egui::Button::new("Clear recent ROMs"),
                            )
                            .clicked()
                        {
                            self.clear_recent();
                        }
                        if let Some(path) = open {
                            ui.close();
                            self.open_rom(&path);
                        }
                    });
                    ui.separator();
                    let loaded = self.emulator.is_some();
                    if ui
                        .add_enabled(loaded, egui::Button::new("ROM info…"))
                        .clicked()
                    {
                        ui.close();
                        self.open_rom_info();
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Replace ROM…"))
                        .clicked()
                    {
                        ui.close();
                        self.replace_rom_dialog();
                    }
                    ui.separator();
                    ui.add_enabled_ui(loaded, |ui| {
                        if ui.button("Save state file…").clicked() {
                            ui.close();
                            self.save_state_file_dialog();
                        }
                        if ui.button("Load state file…").clicked() {
                            ui.close();
                            self.load_state_file_dialog();
                        }
                    });
                    let slot = self.settings.last_state_slot;
                    if ui
                        .add_enabled(
                            loaded,
                            egui::Button::new(format!("Quick save (slot {slot})")),
                        )
                        .on_hover_text("Save the state slot used most recently")
                        .clicked()
                    {
                        ui.close();
                        self.quick_save();
                    }
                    if ui
                        .add_enabled(
                            loaded,
                            egui::Button::new(format!("Quick load (slot {slot})"))
                                .shortcut_text(shortcuts::text(&self.settings, "quick_load")),
                        )
                        .on_hover_text("Load the state slot used most recently")
                        .clicked()
                    {
                        ui.close();
                        self.quick_load();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(loaded, egui::Button::new("Load save game…"))
                        .on_hover_text("Install a .sav into the running game and save there")
                        .clicked()
                    {
                        ui.close();
                        self.load_alternate_save_dialog();
                    }
                    let mut temporary = self.save_game.is_temporary();
                    if ui
                        .add_enabled(
                            loaded,
                            egui::Checkbox::new(&mut temporary, "Temporary save game"),
                        )
                        .on_hover_text("Keep the save medium in memory; never read or write .sav")
                        .changed()
                    {
                        self.set_temp_save(temporary);
                    }
                    ui.separator();
                    ui.menu_button("BIOS", |ui| {
                        for (gba, label, path) in [
                            (false, "Game Boy BIOS…", self.settings.bios_path_gb.clone()),
                            (true, "GBA BIOS…", self.settings.bios_path_gba.clone()),
                        ] {
                            if ui.button(label).clicked() {
                                ui.close();
                                self.bios_dialog(gba);
                            }
                            if ui
                                .add_enabled(
                                    path.is_some(),
                                    egui::Button::new(format!(
                                        "Clear {} BIOS",
                                        if gba { "GBA" } else { "Game Boy" }
                                    )),
                                )
                                .clicked()
                            {
                                ui.close();
                                self.set_bios(gba, None);
                            }
                            ui.small(path.map_or_else(
                                || format!("{}: not selected", if gba { "GBA" } else { "GB" }),
                                |path| format!("{}: {path}", if gba { "GBA" } else { "GB" }),
                            ));
                        }
                    });
                    if ui
                        .button("Boot BIOS (no cartridge)")
                        .on_hover_text(
                            self.settings
                                .bios_path_gba
                                .as_deref()
                                .map_or("Configure File > BIOS > GBA BIOS… first", |path| path),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.boot_bios();
                    }
                    let gb = self
                        .emulator
                        .as_ref()
                        .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gb);
                    if ui
                        .add_enabled(gb, egui::Button::new("Load camera image…"))
                        .on_disabled_hover_text("the Pocket Cam is a Game Boy cartridge")
                        .clicked()
                    {
                        ui.close();
                        self.load_camera_image();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(loaded, egui::Button::new("Shutdown"))
                        .on_hover_text("Unload the cartridge and stop the core")
                        .clicked()
                    {
                        ui.close();
                        self.shutdown();
                    }
                    if ui.button("Quit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("Emulation", |ui| {
                    let loaded = self.emulator.is_some();
                    let pause_label = if self.paused { "Resume" } else { "Pause" };
                    if ui
                        .add_enabled(
                            loaded,
                            egui::Button::new(pause_label)
                                .shortcut_text(shortcuts::text(&self.settings, "pause")),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.set_paused(!self.paused);
                    }
                    if ui
                        .add_enabled(
                            loaded,
                            egui::Button::new("Reset")
                                .shortcut_text(shortcuts::text(&self.settings, "reset")),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.reset_machine();
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Yank game pak"))
                        .on_hover_text("Hide the cartridge; reset or reload to restore it")
                        .clicked()
                    {
                        ui.close();
                        self.yank_game_pak();
                    }
                    let solar = self
                        .emulator
                        .as_ref()
                        .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gba);
                    ui.menu_button(
                        format!("Solar sensor: level {}", self.settings.solar_level),
                        |ui| {
                            if ui
                                .add_enabled(solar, egui::Button::new("Increase level"))
                                .clicked()
                            {
                                ui.close();
                                self.set_solar_level(self.settings.solar_level.saturating_add(1));
                            }
                            if ui
                                .add_enabled(solar, egui::Button::new("Decrease level"))
                                .clicked()
                            {
                                ui.close();
                                self.set_solar_level(self.settings.solar_level.saturating_sub(1));
                            }
                            ui.separator();
                            for level in 0u8..=10 {
                                let label = format!(
                                    "Brightness {level} ({:#04X})",
                                    crate::sensors::luminance_for_level(level)
                                );
                                if ui
                                    .add_enabled(
                                        solar,
                                        egui::RadioButton::new(
                                            self.settings.solar_level == level,
                                            label,
                                        ),
                                    )
                                    .clicked()
                                {
                                    ui.close();
                                    self.set_solar_level(level);
                                }
                            }
                            if !solar {
                                ui.separator();
                                ui.small("The solar sensor is a Game Boy Advance feature.");
                            }
                        },
                    );
                    ui.menu_button(
                        format!("FPS target: {}", self.settings.fps_target.label()),
                        |ui| {
                            for target in std::iter::once(FpsTarget::Native)
                                .chain(FpsTarget::FIXED.into_iter().map(FpsTarget::Fixed))
                            {
                                if ui
                                    .radio(self.settings.fps_target == target, target.label())
                                    .clicked()
                                {
                                    ui.close();
                                    self.settings.fps_target = target;
                                    self.settings_dirty = true;
                                    self.notify(format!("FPS target: {}", target.label()));
                                }
                            }
                            ui.separator();
                            ui.small("Native is the core's 59.7275 Hz hardware rate.");
                            ui.small(
                                "Fixed rates pace the UI clock; fast-forward multiplies them.",
                            );
                        },
                    );
                    ui.separator();
                    if ui
                        .add_enabled(
                            loaded,
                            egui::Button::new("Increase fast-forward speed")
                                .shortcut_text(shortcuts::text(&self.settings, "increase_speed")),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.adjust_fast_forward_speed(true);
                    }
                    if ui
                        .add_enabled(
                            loaded,
                            egui::Button::new("Decrease fast-forward speed")
                                .shortcut_text(shortcuts::text(&self.settings, "decrease_speed")),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.adjust_fast_forward_speed(false);
                    }
                    let is_gba = self
                        .emulator
                        .as_ref()
                        .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gba);
                    let mut game_shark = self.game_shark;
                    if ui
                        .add_enabled(
                            loaded && is_gba,
                            egui::Checkbox::new(&mut game_shark, "GameShark button (hold Ctrl+G)"),
                        )
                        .on_disabled_hover_text(
                            "the GameShark button is a Game Boy Advance feature",
                        )
                        .on_hover_text(
                            "Presses the synthetic GameShark button cheat conditions test",
                        )
                        .changed()
                    {
                        self.game_shark = game_shark;
                    }
                    ui.separator();
                    let mut turbo = self.turbo_toggle;
                    if ui
                        .add_enabled(
                            loaded,
                            egui::Checkbox::new(
                                &mut turbo,
                                format!(
                                    "Fast-forward ({})",
                                    shortcuts::text(&self.settings, "fast_forward")
                                ),
                            ),
                        )
                        .changed()
                    {
                        self.turbo_toggle = turbo;
                        self.set_turbo(turbo && loaded && !self.paused);
                    }
                    let speed_label = format!("Fast-forward speed: {}", self.fast_forward_label());
                    ui.menu_button(speed_label, |ui| {
                        for (speed, label) in [
                            (2u32, "2x"),
                            (4, "4x"),
                            (8, "8x"),
                            (16, "16x"),
                            (32, "32x"),
                            (64, "64x"),
                            (0, "Unlimited"),
                        ] {
                            if ui
                                .radio(self.settings.fast_forward_speed == speed, label)
                                .clicked()
                            {
                                self.settings.fast_forward_speed = speed;
                                self.settings_dirty = true;
                            }
                        }
                    });
                    let mut fast_forward_mute = self.settings.fast_forward_mute;
                    if ui
                        .checkbox(&mut fast_forward_mute, "Mute while fast-forwarding")
                        .changed()
                    {
                        self.settings.fast_forward_mute = fast_forward_mute;
                        self.settings_dirty = true;
                        self.update_audio_mute();
                    }
                    ui.small("Hold Tab for temporary fast-forward");
                    ui.separator();
                    let mut muted = self.settings.mute;
                    if ui.checkbox(&mut muted, "Mute").changed() {
                        self.settings.mute = muted;
                        self.settings_dirty = true;
                        self.update_audio_mute();
                    }
                    let mut volume = self.settings.volume;
                    if ui
                        .add(egui::Slider::new(&mut volume, 0.0..=1.0).text("Volume"))
                        .changed()
                    {
                        self.settings.volume = volume;
                        self.settings_dirty = true;
                        if let Some(audio) = self.audio.as_mut() {
                            audio.set_volume(volume);
                        }
                    }
                    ui.menu_button("Model", |ui| {
                        let current = self.settings.model.clone();
                        for (label, value) in [
                            ("Auto", None),
                            ("DMG", Some("DMG")),
                            ("MGB", Some("MGB")),
                            ("SGB", Some("SGB")),
                            ("SGB2", Some("SGB2")),
                            ("CGB", Some("CGB")),
                            ("SCGB", Some("SCGB")),
                            ("AGB", Some("AGB")),
                        ] {
                            if ui.radio(current.as_deref() == value, label).clicked() {
                                ui.close();
                                self.set_model(value);
                            }
                        }
                        ui.separator();
                        ui.small("Game Boy only; reloads the current ROM.");
                    });
                    ui.separator();
                    ui.add_enabled_ui(loaded, |ui| {
                        if ui
                            .add(
                                egui::Button::new("Save state…")
                                    .shortcut_text(shortcuts::text(&self.settings, "save_state")),
                            )
                            .on_hover_text("F1–F9 load a slot; Shift+F1–F9 save one")
                            .clicked()
                        {
                            ui.close();
                            self.open_state_browser(StateMode::Save);
                        }
                        if ui
                            .add(
                                egui::Button::new("Load state…")
                                    .shortcut_text(shortcuts::text(&self.settings, "load_state")),
                            )
                            .clicked()
                        {
                            ui.close();
                            self.open_state_browser(StateMode::Load);
                        }
                    });
                    ui.separator();
                    let can_rewind = loaded
                        && self.frames_run > 0
                        && self.rewind.len() > 1
                        && self.script.is_none();
                    if ui
                        .add_enabled(
                            can_rewind,
                            egui::Button::new("Rewind one frame").shortcut_text("Ctrl+Z"),
                        )
                        .on_disabled_hover_text(
                            "No captured frame to step back to (Emulation > Rewind depth)",
                        )
                        .clicked()
                    {
                        ui.close();
                        self.rewind_one();
                    }
                    ui.menu_button("Rewind depth", |ui| {
                        let current = self.settings.rewind_frames;
                        for (label, frames) in [
                            ("Off", 0u32),
                            ("1 second (60)", 60),
                            ("5 seconds (300)", 300),
                            ("10 seconds (600)", 600),
                            ("20 seconds (1200)", 1200),
                        ] {
                            if ui.radio(current == frames, label).clicked() {
                                ui.close();
                                self.set_rewind_frames(frames);
                            }
                        }
                        ui.separator();
                        ui.small(format!(
                            "history: {} frames, {:.1} MiB",
                            self.rewind.max_frames(),
                            self.rewind.bytes() as f64 / (1024.0 * 1024.0)
                        ));
                    });
                });
                ui.menu_button("View", |ui| {
                    ui.checkbox(&mut self.integer_scale, "Integer scale");
                    let mut lock_aspect = self.settings.lock_aspect_ratio;
                    if ui
                        .checkbox(&mut lock_aspect, "Lock aspect ratio")
                        .on_hover_text(
                            "Keep the native 3:2/10:9 aspect instead of filling the panel",
                        )
                        .changed()
                    {
                        self.settings.lock_aspect_ratio = lock_aspect;
                        self.settings_dirty = true;
                    }
                    ui.menu_button("Scale", |ui| {
                        let current = self.settings.scale;
                        for scale in 1..=8usize {
                            if ui
                                .radio(current == Some(scale), format!("{scale}x"))
                                .clicked()
                            {
                                ui.close();
                                self.set_scale(&ctx, scale);
                            }
                        }
                    });
                    let mut frameskip = self.settings.frameskip;
                    if ui
                        .add(egui::Slider::new(&mut frameskip, 0..=10).text("Frameskip"))
                        .changed()
                    {
                        self.settings.frameskip = frameskip;
                        self.settings_dirty = true;
                        self.frameskip_counter = 0;
                    }
                    let sgb = self
                        .emulator
                        .as_ref()
                        .is_some_and(|emulator| emulator.borrow().supports_sgb_border());
                    let mut border = self.sgb_border;
                    if ui
                        .add_enabled(sgb, egui::Checkbox::new(&mut border, "SGB border"))
                        .changed()
                    {
                        self.sgb_border = border;
                        self.settings.sgb_border = border;
                        self.settings_dirty = true;
                        if let Some(emulator) = self.emulator.as_ref() {
                            emulator.borrow_mut().set_sgb_border(border);
                        }
                        self.frame_dirty = true;
                    }
                    let mut bilinear = self.settings.bilinear;
                    if ui
                        .checkbox(&mut bilinear, "Bilinear filtering")
                        .on_hover_text("Linear texture filtering for the framebuffer")
                        .changed()
                    {
                        self.set_bilinear(bilinear);
                    }
                    let mut interframe = self.settings.interframe_blend;
                    if ui
                        .checkbox(&mut interframe, "Interframe blending")
                        .on_hover_text("Blend each presented frame with the previous one")
                        .changed()
                    {
                        self.set_interframe_blend(interframe);
                    }
                    let mut hidden = self.settings.hide_menu;
                    if ui
                        .checkbox(&mut hidden, "Hide menu bar")
                        .on_hover_text("Ctrl+M shows the menu again; Esc leaves fullscreen")
                        .changed()
                    {
                        self.set_hide_menu(hidden);
                    }
                    ui.menu_button("Interface", |ui| {
                        let mut pause = self.settings.pause_on_focus_loss;
                        if ui
                            .checkbox(&mut pause, "Pause on focus loss / minimize")
                            .changed()
                        {
                            self.set_pause_on_focus_loss(pause);
                        }
                        let mut pause_menu = self.settings.pause_on_menu_open;
                        if ui
                            .checkbox(&mut pause_menu, "Pause when a menu or dialog opens")
                            .changed()
                        {
                            self.settings.pause_on_menu_open = pause_menu;
                            self.settings_dirty = true;
                        }
                        let mut mute_unfocused = self.settings.mute_unfocused;
                        if ui
                            .checkbox(&mut mute_unfocused, "Mute while unfocused")
                            .changed()
                        {
                            self.settings.mute_unfocused = mute_unfocused;
                            self.settings_dirty = true;
                            self.update_audio_mute();
                        }
                        let mut show_osd = self.settings.show_osd;
                        if ui.checkbox(&mut show_osd, "Show OSD messages").changed() {
                            self.settings.show_osd = show_osd;
                            self.settings_dirty = true;
                        }
                        let mut show_title = self.settings.show_title;
                        if ui
                            .checkbox(&mut show_title, "Show ROM title in the window title")
                            .changed()
                        {
                            self.settings.show_title = show_title;
                            self.settings_dirty = true;
                        }
                        ui.small("Pauses when the window is unfocused or minimized.");
                    });
                    ui.menu_button("Shader", |ui| {
                        let current = self.settings.shader;
                        for effect in Effect::ALL {
                            if effect == Effect::GpuNone {
                                ui.separator();
                            }
                            if ui.radio(current == effect, effect.label()).clicked() {
                                ui.close();
                                self.set_shader(effect);
                            }
                        }
                        ui.separator();
                        let mut intensity = self.settings.shader_intensity;
                        if ui
                            .add_enabled(
                                !current.is_noop(),
                                egui::Slider::new(&mut intensity, 0..=100).text("Intensity"),
                            )
                            .on_disabled_hover_text("select an effect first")
                            .changed()
                        {
                            self.set_shader_intensity(intensity);
                        }
                        ui.separator();
                        ui.small("GPU modes run a GLSL fragment shader; if it cannot be");
                        ui.small("created they fall back to the matching CPU effect.");
                        if let Some(error) = self.gpu_error.as_deref() {
                            ui.small(format!("GPU unavailable: {error}"));
                        }
                    });
                    ui.separator();
                    if ui.button("Toggle fullscreen").clicked() {
                        ui.close();
                        let fullscreen =
                            ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
                    }
                });
                ui.menu_button("Video", |ui| {
                    let is_gba = self
                        .emulator
                        .as_ref()
                        .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gba);
                    ui.menu_button("Renderer", |ui| {
                        let current = self.settings.gba_renderer;
                        for renderer in [GbaRenderer::Software, GbaRenderer::OpenGl] {
                            let enabled = renderer == GbaRenderer::Software || is_gba;
                            let label = if renderer == GbaRenderer::OpenGl && !is_gba {
                                "OpenGL (GBA only)"
                            } else {
                                renderer.label()
                            };
                            if ui
                                .add_enabled(
                                    enabled,
                                    egui::RadioButton::new(current == renderer, label),
                                )
                                .clicked()
                            {
                                ui.close();
                                self.set_gba_renderer(renderer);
                            }
                        }
                        if !is_gba {
                            ui.small("Game Boy / Game Boy Color always use software.");
                        }
                    });
                    ui.separator();
                    ui.menu_button("Video layers", |ui| {
                        let Some(emulator) = self.emulator.clone() else {
                            ui.label("open a ROM to toggle its video layers");
                            return;
                        };
                        let layers = emulator.borrow().video_layers();
                        let disabled = match emulator.borrow().kind() {
                            PlatformKind::Gb => self.settings.video_layers_gb.clone(),
                            PlatformKind::Gba => self.settings.video_layers_gba.clone(),
                        };
                        for layer in layers {
                            let mut enabled = !disabled.contains(&(layer.id as u32));
                            let label = match layer.detail {
                                Some(detail) => format!("{} ({detail})", layer.name),
                                None => layer.name.to_owned(),
                            };
                            if ui.checkbox(&mut enabled, label).changed() {
                                self.set_video_layer(layer.id, enabled);
                            }
                        }
                    });
                    ui.separator();
                    let active = match self.emulator.as_ref() {
                        Some(emulator) => match emulator.borrow().gl_version() {
                            Some(version) => format!("active: OpenGL ({version})"),
                            None => "active: Software".to_owned(),
                        },
                        None => "active: Software (no ROM)".to_owned(),
                    };
                    ui.small(active);
                    if let Some(error) = self.gba_gl_error.as_deref() {
                        ui.small(format!("OpenGL: {error}"));
                    }
                });
                ui.menu_button("Audio", |ui| {
                    let Some(emulator) = self.emulator.clone() else {
                        ui.label("open a ROM to toggle its audio channels");
                        return;
                    };
                    let channels = emulator.borrow().audio_channels();
                    let disabled = match emulator.borrow().kind() {
                        PlatformKind::Gb => self.settings.audio_channels_gb.clone(),
                        PlatformKind::Gba => self.settings.audio_channels_gba.clone(),
                    };
                    for channel in channels {
                        let mut enabled = !disabled.contains(&(channel.id as u32));
                        let label = match channel.detail {
                            Some(detail) => format!("{} ({detail})", channel.name),
                            None => channel.name.to_owned(),
                        };
                        if ui.checkbox(&mut enabled, label).changed() {
                            self.set_audio_channel(channel.id, enabled);
                        }
                    }
                    ui.separator();
                    let mut muted = self.settings.mute;
                    if ui.checkbox(&mut muted, "Mute").changed() {
                        self.settings.mute = muted;
                        self.settings_dirty = true;
                        self.update_audio_mute();
                    }
                });
                ui.menu_button("Tools", |ui| {
                    let loaded = self.emulator.is_some();
                    if ui
                        .add_enabled(
                            loaded && self.state_history.can_undo(),
                            egui::Button::new("Undo state").shortcut_text("Ctrl+Alt+Z"),
                        )
                        .on_disabled_hover_text("No state change to undo")
                        .clicked()
                    {
                        ui.close();
                        self.undo_state();
                    }
                    if ui
                        .add_enabled(
                            loaded && self.state_history.can_redo(),
                            egui::Button::new("Redo state").shortcut_text("Ctrl+Alt+Y"),
                        )
                        .on_disabled_hover_text("No state change to redo")
                        .clicked()
                    {
                        ui.close();
                        self.redo_state();
                    }
                    ui.menu_button(
                        format!("State history depth: {}", self.state_history.depth()),
                        |ui| {
                            for depth in [1u32, 2, 4, 8, 16, 32] {
                                if ui
                                    .radio(self.settings.state_history == depth, depth.to_string())
                                    .clicked()
                                {
                                    self.settings.state_history = depth;
                                    self.state_history.set_depth(depth);
                                    self.settings_dirty = true;
                                }
                            }
                            ui.separator();
                            let mut depth = self.settings.state_history;
                            ui.horizontal(|ui| {
                                ui.label("Depth:");
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut depth)
                                            .range(1..=crate::state_history::MAX_DEPTH),
                                    )
                                    .changed()
                                {
                                    self.settings.state_history = depth;
                                    self.state_history.set_depth(depth);
                                    self.settings_dirty = true;
                                }
                            });
                            ui.small("In-memory undo/redo states (1–32).");
                        },
                    );
                    ui.separator();
                    if ui
                        .add_enabled(loaded, egui::Button::new("Debugger").shortcut_text("F11"))
                        .clicked()
                    {
                        ui.close();
                        self.debugger.open = true;
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Debugger console…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.debugger.console_open = true;
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("GDB stub…"))
                        .on_disabled_hover_text("open a Game Boy Advance ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.gdb.open = true;
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Cheats…"))
                        .clicked()
                    {
                        ui.close();
                        self.show_cheats = true;
                    }
                    if ui.button("Input remapping…").clicked() {
                        ui.close();
                        self.show_remap = true;
                        self.remap_message.clear();
                        self.build_remap_menu();
                    }
                    if ui.button("Shortcuts…").clicked() {
                        ui.close();
                        self.shortcuts_editor.open = true;
                    }
                    ui.separator();
                    if ui.button("Settings…").clicked() {
                        ui.close();
                        self.settings_dialog.open(&self.settings);
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Overrides…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.overrides_dialog
                            .open(self.emulator.as_ref(), &self.settings);
                    }
                    ui.separator();
                    if ui
                        .add_enabled(loaded, egui::Button::new("Memory viewer…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.memory_viewer.open_memory();
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("I/O registers…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.memory_viewer.open_io();
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Memory access log…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.memory_viewer.open_access();
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Palette viewer…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.palette_viewer.open = true;
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Tile viewer…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.tile_viewer.open = true;
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Map viewer…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.map_viewer.open = true;
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("OAM viewer…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.oam_viewer.open = true;
                    }
                    let is_gba = self
                        .emulator
                        .as_ref()
                        .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gba);
                    if ui
                        .add_enabled(is_gba, egui::Button::new("Game Pak sensors…"))
                        .on_disabled_hover_text(
                            "the light/tilt sensors are Game Boy Advance features",
                        )
                        .clicked()
                    {
                        ui.close();
                        self.sensors.open = true;
                    }
                    if ui
                        .add_enabled(is_gba, egui::Button::new("BattleChip Gate…"))
                        .on_disabled_hover_text("the BattleChip Gate is a Game Boy Advance device")
                        .clicked()
                    {
                        ui.close();
                        self.battlechip.open = true;
                    }
                    if ui
                        .add_enabled(is_gba, egui::Button::new("GBA layer placement…"))
                        .on_disabled_hover_text("layer offsets are a Game Boy Advance feature")
                        .clicked()
                    {
                        ui.close();
                        self.show_layers = true;
                    }
                    if ui.button("Log viewer…").clicked() {
                        ui.close();
                        self.log_viewer.open = true;
                    }
                    if ui.button("Frame viewer…").clicked() {
                        ui.close();
                        self.frame_history.open = true;
                    }
                    if ui.button("ROM library…").clicked() {
                        ui.close();
                        self.library.open_window();
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Save converter / GameShark…"))
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.save_tools.open = true;
                    }
                    ui.separator();
                    let gif_frames = self.gif_recorder.as_ref().map(GifRecorder::frames);
                    let gif_scale = self.settings.gif_scale;
                    let gif_fps = self.settings.gif_fps;
                    match crate::gif_recorder::controls(
                        ui,
                        &mut self.settings.gif_scale,
                        &mut self.settings.gif_fps,
                        gif_frames,
                    ) {
                        GifAction::Start | GifAction::Stop => {
                            ui.close();
                            self.start_gif();
                        }
                        GifAction::None => {}
                    }
                    if self.settings.gif_scale != gif_scale || self.settings.gif_fps != gif_fps {
                        self.settings_dirty = true;
                    }
                    ui.menu_button("Autofire", |ui| {
                        let mut mask = self.settings.autofire;
                        let mut changed = false;
                        egui::Grid::new("autofire_buttons")
                            .num_columns(2)
                            .spacing([12.0, 2.0])
                            .show(ui, |ui| {
                                for (slot, name) in frontend_input::gba::NAMES.iter().enumerate() {
                                    let mut enabled = mask & (1 << slot) != 0;
                                    if ui.checkbox(&mut enabled, *name).changed() {
                                        if enabled {
                                            mask |= 1 << slot;
                                        } else {
                                            mask &= !(1 << slot);
                                        }
                                        changed = true;
                                    }
                                    if slot % 2 == 1 {
                                        ui.end_row();
                                    }
                                }
                            });
                        if changed {
                            self.settings.autofire = mask;
                            self.autofire.set_mask(mask);
                            self.settings_dirty = true;
                        }
                        ui.separator();
                        let mut period = self.settings.autofire_period;
                        ui.horizontal(|ui| {
                            ui.label("Period:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut period)
                                        .range(1..=60)
                                        .suffix(" frames"),
                                )
                                .changed()
                            {
                                self.settings.autofire_period = period;
                                self.autofire.set_period(period);
                                self.settings_dirty = true;
                            }
                        });
                        ui.small("Each enabled button pulses for one period, then rests.");
                    });
                    ui.separator();
                    if ui
                        .add_enabled(loaded, egui::Button::new("Run Lua script…"))
                        .clicked()
                    {
                        ui.close();
                        self.script_dialog();
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Scripting console…"))
                        .clicked()
                    {
                        ui.close();
                        self.script_console_open = true;
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Screenshot"))
                        .clicked()
                    {
                        ui.close();
                        self.screenshot();
                    }
                    let ereader = self
                        .emulator
                        .as_ref()
                        .is_some_and(|emulator| emulator.borrow().has_ereader());
                    if ui
                        .add_enabled(ereader, egui::Button::new("Scan e-Reader dotcodes…"))
                        .on_disabled_hover_text("load an e-Reader Game Boy Advance cartridge")
                        .clicked()
                    {
                        ui.close();
                        self.scan_ereader();
                    }
                    if ui
                        .add_enabled(
                            loaded,
                            egui::Button::new("Convert e-Reader card image to raw…"),
                        )
                        .on_disabled_hover_text("open a ROM first")
                        .clicked()
                    {
                        ui.close();
                        self.export_ereader_raw();
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Apply patch to running game…"))
                        .on_hover_text("Reloads the open cartridge with an IPS, UPS or BPS patch")
                        .clicked()
                    {
                        ui.close();
                        self.apply_patch_dialog();
                    }
                    let printed = self
                        .emulator
                        .as_ref()
                        .and_then(|emulator| emulator.borrow().printer_status())
                        .and_then(|status| status.last_path)
                        .is_some();
                    if ui
                        .add_enabled(printed, egui::Button::new("Game Boy Printer preview…"))
                        .on_disabled_hover_text("attach the printer and print something first")
                        .clicked()
                    {
                        ui.close();
                        self.open_printer_preview();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            loaded && self.link.is_none(),
                            egui::Button::new("Link session…"),
                        )
                        .on_disabled_hover_text("load a ROM, then pick player 2's ROM")
                        .clicked()
                    {
                        ui.close();
                        self.start_link();
                    }
                    if ui
                        .add_enabled(self.link.is_some(), egui::Button::new("Stop link session"))
                        .clicked()
                    {
                        ui.close();
                        self.stop_link();
                    }
                    if let Some(link) = self.link.as_ref() {
                        ui.small(link.status());
                    }
                    ui.separator();
                    let kind = self
                        .emulator
                        .as_ref()
                        .map(|emulator| emulator.borrow().kind());
                    let gba = kind == Some(PlatformKind::Gba);
                    let gb = kind == Some(PlatformKind::Gb);
                    if ui
                        .add_enabled(gba, egui::Button::new("Dolphin link…"))
                        .on_disabled_hover_text("load a Game Boy Advance ROM")
                        .clicked()
                    {
                        ui.close();
                        self.show_dolphin = true;
                    }
                    if gba {
                        let attached = self
                            .emulator
                            .as_ref()
                            .is_some_and(|emulator| emulator.borrow().gbp_status().is_some());
                        let label = if attached {
                            "Detach Game Boy Player"
                        } else {
                            "Attach Game Boy Player"
                        };
                        if ui.button(label).clicked() {
                            ui.close();
                            self.toggle_gbp();
                        }
                        if let Some(status) = self
                            .emulator
                            .as_ref()
                            .and_then(|emulator| emulator.borrow().gbp_status())
                        {
                            ui.small(status.summary());
                        }
                    }
                    if gb {
                        let attached = self
                            .emulator
                            .as_ref()
                            .is_some_and(|emulator| emulator.borrow().printer_status().is_some());
                        let label = if attached {
                            "Detach Game Boy Printer"
                        } else {
                            "Attach Game Boy Printer"
                        };
                        if ui.button(label).clicked() {
                            ui.close();
                            self.toggle_printer();
                        }
                        if let Some(status) = self
                            .emulator
                            .as_ref()
                            .and_then(|emulator| emulator.borrow().printer_status())
                        {
                            ui.small(status.summary());
                        }
                    }
                    ui.separator();
                    let mvl = self.video_log.is_some();
                    let mvl_label = if mvl {
                        "Stop video log (mVL)"
                    } else {
                        "Record video log (mVL)"
                    };
                    if ui
                        .add_enabled(loaded, egui::Button::new(mvl_label))
                        .on_hover_text("Record the renderer stream to a .mvl file")
                        .clicked()
                    {
                        ui.close();
                        if mvl {
                            self.stop_video_log();
                        } else {
                            self.start_video_log();
                        }
                    }
                    if let Some(recorder) = self.video_log.as_ref() {
                        ui.small(format!(
                            "{}: {} frames",
                            recorder.path().file_name().map_or_else(
                                || std::borrow::Cow::Borrowed("recording"),
                                |name| name.to_string_lossy(),
                            ),
                            recorder.frames()
                        ));
                    }
                    #[cfg(feature = "ffmpeg")]
                    {
                        let recording = self.recorder.is_some();
                        let label = if recording {
                            "Stop recording"
                        } else {
                            "Record video"
                        };
                        if ui.add_enabled(loaded, egui::Button::new(label)).clicked() {
                            ui.close();
                            self.start_recording();
                        }
                        if let Some(recorder) = self.recorder.as_ref() {
                            ui.small(format!(
                                "FFV1/Matroska, 60 fps, {} frames so far",
                                recorder.frames()
                            ));
                        }
                    }
                    #[cfg(not(feature = "ffmpeg"))]
                    ui.add_enabled(false, egui::Button::new("Record video"))
                        .on_disabled_hover_text(
                            "build with --features ffmpeg to enable video recording",
                        );
                });
                ui.menu_button("Help", |ui| {
                    if ui.button("About mgba-ui").clicked() {
                        ui.close();
                        self.show_about = true;
                    }
                });
            });
        });
    }

    /// Pushes the cartridge title to the window manager when the setting or game changes.
    fn update_window_title(&mut self, ctx: &egui::Context) {
        let mut title = String::from("mgba-ui");
        if self.settings.show_title
            && let Some(emulator) = self.emulator.as_ref()
        {
            let emulator = emulator.borrow();
            let name = emulator.title();
            if !name.is_empty() {
                title = format!("{name} - mgba-ui");
            } else if let Some(rom) = self.rom_path.as_ref()
                && let Some(name) = rom.file_name()
            {
                title = format!("{} - mgba-ui", name.to_string_lossy());
            }
        }
        if title != self.window_title {
            self.window_title.clone_from(&title);
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                let (title, platform) = match &self.emulator {
                    Some(emulator) => {
                        let emulator = emulator.borrow();
                        let title = emulator.title();
                        (
                            if title.is_empty() {
                                self.rom_path
                                    .as_ref()
                                    .and_then(|rom| rom.file_name())
                                    .map_or_else(
                                        || "unknown".to_owned(),
                                        |name| name.to_string_lossy().into_owned(),
                                    )
                            } else {
                                title
                            },
                            format!("{} ({})", emulator.kind().label(), emulator.model_label()),
                        )
                    }
                    None => ("no ROM".to_owned(), "—".to_owned()),
                };
                ui.label(egui::RichText::new(title).strong());
                ui.separator();
                ui.label(platform);
                ui.separator();
                if self.emulator.is_none() {
                    ui.label("stopped");
                } else if self.paused {
                    ui.colored_label(egui::Color32::from_rgb(0xE0, 0xA0, 0x30), "paused");
                } else {
                    ui.label(egui::RichText::new("running").color(egui::Color32::LIGHT_GREEN));
                }
                ui.separator();
                ui.label(format!("{:.1} fps", self.fps));
                if self.turbo_active {
                    ui.separator();
                    ui.label(format!("turbo: {}", self.fast_forward_label()));
                }
                ui.separator();
                ui.label(format!("frames: {}", self.frames_run));
                if self.save_game.is_temporary() {
                    ui.separator();
                    ui.colored_label(
                        egui::Color32::from_rgb(0xE0, 0xA0, 0x30),
                        "save: temporary (memory only)",
                    );
                }
                if self.emulator.is_some() {
                    ui.separator();
                    ui.label(self.state_history.summary());
                }
                if let Some(recorder) = self.gif_recorder.as_ref() {
                    ui.separator();
                    ui.colored_label(
                        egui::Color32::from_rgb(0x60, 0xC8, 0xFF),
                        format!("GIF: {} frames", recorder.frames()),
                    );
                }
                if !self.settings.shader.is_noop() {
                    ui.separator();
                    let shader = if self.settings.shader.is_gpu() {
                        if self.gpu_frame() {
                            format!("shader: {} (GLSL)", self.settings.shader.label())
                        } else {
                            format!(
                                "shader: {} (CPU fallback)",
                                self.settings.shader.cpu_fallback().label()
                            )
                        }
                    } else {
                        format!("shader: {}", self.settings.shader.label())
                    };
                    ui.label(shader);
                }
                ui.separator();
                let audio = match self.audio.as_ref() {
                    Some(output) if self.settings.mute || output.is_muted() => {
                        "audio: muted".to_owned()
                    }
                    Some(output) => format!("audio: {} Hz", output.output_rate()),
                    None => "audio: off".to_owned(),
                };
                ui.label(audio);
                #[cfg(feature = "ffmpeg")]
                if let Some(recorder) = self.recorder.as_ref() {
                    ui.separator();
                    let name = recorder.path().file_name().map_or_else(
                        || std::borrow::Cow::Borrowed("recording"),
                        |name| name.to_string_lossy(),
                    );
                    ui.colored_label(
                        egui::Color32::from_rgb(0xE0, 0x50, 0x50),
                        format!("recording: {name} ({} frames)", recorder.frames()),
                    );
                }
                if let Some(name) = self.gamepad.as_ref().and_then(Gamepad::name) {
                    ui.separator();
                    ui.label(format!("pad: {name}"));
                }
                if let PlatformKind::Gb = self
                    .emulator
                    .as_ref()
                    .map_or(PlatformKind::Gb, |emulator| emulator.borrow().kind())
                    && self.sgb_border
                {
                    ui.separator();
                    ui.label("SGB border");
                }
                if let Some(link) = self.link.as_ref() {
                    ui.separator();
                    ui.colored_label(
                        if link.connected() {
                            egui::Color32::LIGHT_GREEN
                        } else {
                            egui::Color32::from_rgb(0xE0, 0xA0, 0x30)
                        },
                        link.status(),
                    );
                }
                if let Some(status) = self
                    .emulator
                    .as_ref()
                    .and_then(|emulator| emulator.borrow().dolphin_status())
                {
                    ui.separator();
                    ui.colored_label(
                        if status.connected {
                            egui::Color32::LIGHT_GREEN
                        } else {
                            egui::Color32::from_rgb(0xE0, 0xA0, 0x30)
                        },
                        status.summary(),
                    );
                }
                if let Some(status) = self
                    .emulator
                    .as_ref()
                    .and_then(|emulator| emulator.borrow().gbp_status())
                {
                    ui.separator();
                    ui.label(status.summary());
                }
                if let Some(status) = self
                    .emulator
                    .as_ref()
                    .and_then(|emulator| emulator.borrow().printer_status())
                {
                    ui.separator();
                    ui.label(status.summary());
                }
                if let Some(status) = self
                    .emulator
                    .as_ref()
                    .and_then(|emulator| emulator.borrow().battlechip_status())
                {
                    ui.separator();
                    ui.label(format!(
                        "battlechip: {} (0x{:04X})",
                        crate::battlechip::FLAVORS
                            .iter()
                            .find(|(flavor, _)| *flavor == status.0)
                            .map_or("gate", |(_, label)| label),
                        status.1
                    ));
                }
                if let Some(level) = self
                    .emulator
                    .as_ref()
                    .and_then(|emulator| emulator.borrow().solar_level())
                {
                    ui.separator();
                    ui.label(format!("solar: {level}"));
                }
                if self.camera.has_frame() {
                    ui.separator();
                    ui.label("camera: image loaded");
                }
                if let Some(recorder) = self.video_log.as_ref() {
                    ui.separator();
                    let name = recorder.path().file_name().map_or_else(
                        || std::borrow::Cow::Borrowed("video log"),
                        |name| name.to_string_lossy(),
                    );
                    ui.colored_label(
                        egui::Color32::from_rgb(0xE0, 0x50, 0x50),
                        format!("mvl: {name} ({} frames)", recorder.frames()),
                    );
                }
                if !self.notice.is_empty() {
                    ui.separator();
                    ui.label(egui::RichText::new(&self.notice).italics());
                }
            });
        });
    }

    /// Applies a settings draft returned by the settings dialog.
    fn apply_settings(&mut self, ctx: &egui::Context, settings: Settings) {
        let previous = std::mem::replace(&mut self.settings, settings);
        let reload = previous.model != self.settings.model
            || previous.bios_path_gb != self.settings.bios_path_gb
            || previous.bios_path_gba != self.settings.bios_path_gba
            || previous.save_directory != self.settings.save_directory
            || previous.patch_directory != self.settings.patch_directory
            || previous.idle_loop != self.settings.idle_loop
            || previous.vba_bug != self.settings.vba_bug
            // The ported cores expose no preload API; reloading keeps the toggle's effect
            // consistent even though only the settings file stores it for now.
            || previous.preload != self.settings.preload;
        let renderer_changed = previous.gba_renderer != self.settings.gba_renderer;
        let rewind_changed = previous.rewind_frames != self.settings.rewind_frames;
        let scale_changed = previous.scale != self.settings.scale;
        let audio_changed = previous.audio_buffer_ms != self.settings.audio_buffer_ms
            || previous.audio_sample_rate != self.settings.audio_sample_rate;
        self.settings_dirty = true;
        self.frame_dirty = true;
        if audio_changed {
            self.start_audio();
        } else if let Some(audio) = self.audio.as_mut() {
            audio.set_volume(self.settings.volume);
        }
        crate::log_view::configure(
            self.settings.log_level.bits(),
            self.settings.log_file.as_deref().map(Path::new),
        );
        self.update_audio_mute();
        if renderer_changed {
            self.apply_gba_renderer();
        }
        if rewind_changed {
            self.rewind = Rewind::new(self.settings.rewind_frames as usize);
            if let Some(emulator) = self.emulator.as_ref() {
                self.rewind
                    .reset(&mut emulator.borrow_mut(), self.frames_run as u32);
            }
        }
        if scale_changed && let Some(scale) = self.settings.scale {
            self.set_scale(ctx, scale);
        }
        self.state_history.set_depth(self.settings.state_history);
        self.memory_viewer.refresh_after_frames = self.settings.memory_refresh;
        self.memory_viewer.refresh_frames = self.settings.memory_refresh_frames;
        self.library.root = self.settings.library_root.clone().map(PathBuf::from);
        self.library.grid = self.settings.library_grid;
        self.autofire.set_mask(self.settings.autofire);
        self.autofire.set_period(self.settings.autofire_period);
        if !self.settings.pause_on_menu_open && self.auto_paused {
            self.auto_paused = false;
            self.set_paused(false);
        }
        if reload {
            self.reload_current();
        }
        self.notify("settings applied");
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if let SettingsAction::Apply(settings) = self.settings_dialog.window(ctx) {
            self.apply_settings(ctx, *settings);
        }
    }

    fn overrides_window(&mut self, ctx: &egui::Context) {
        if self
            .overrides_dialog
            .window(ctx, &mut self.settings, self.emulator.as_ref())
        {
            self.settings_dirty = true;
            self.reload_current();
        }
    }

    fn tools_windows(&mut self, ctx: &egui::Context) {
        self.memory_viewer.window(ctx, self.emulator.as_ref());
        if self.memory_viewer.refresh_after_frames != self.settings.memory_refresh
            || self.memory_viewer.refresh_frames != self.settings.memory_refresh_frames
        {
            self.settings.memory_refresh = self.memory_viewer.refresh_after_frames;
            self.settings.memory_refresh_frames = self.memory_viewer.refresh_frames;
            self.settings_dirty = true;
        }
        if self.library.root.is_none() {
            self.library.root = self.settings.library_root.clone().map(PathBuf::from);
        }
        self.library.grid = self.settings.library_grid;
        if let Some(path) = self.library.window(ctx) {
            self.open_rom(&path);
        }
        let root = self
            .library
            .root
            .as_ref()
            .map(|root| root.to_string_lossy().into_owned());
        if root != self.settings.library_root {
            self.settings.library_root = root;
            self.settings_dirty = true;
        }
        if self.library.grid != self.settings.library_grid {
            self.settings.library_grid = self.library.grid;
            self.settings_dirty = true;
        }
        self.frame_history.window(ctx);
        self.palette_viewer.window(ctx, self.emulator.as_ref());
        self.tile_viewer.window(ctx, self.emulator.as_ref());
        self.map_viewer.window(ctx, self.emulator.as_ref());
        self.oam_viewer.window(ctx, self.emulator.as_ref());
        self.sensors_window(ctx);
        self.battlechip_window(ctx);
        self.camera_window(ctx);
        self.layer_window(ctx);
        self.log_viewer.window(ctx);
        self.save_tools
            .window(ctx, self.emulator.as_ref(), &mut self.cheats);
    }

    /// `Tools > Game Pak sensors…`: live solar/tilt/gyro values.
    fn sensors_window(&mut self, ctx: &egui::Context) {
        if !self.sensors.open {
            return;
        }
        let gba = self
            .emulator
            .as_ref()
            .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gba);
        let SensorChanges { solar, rotation } = self.sensors.window(ctx, &mut self.settings, gba);
        if solar {
            self.settings_dirty = true;
            let level = self.settings.solar_level;
            if let Some(emulator) = self.emulator.as_ref() {
                emulator.borrow_mut().set_solar_level(level);
            }
        }
        if rotation {
            self.settings_dirty = true;
            let state = SensorState {
                tilt_x: self.settings.sensor_tilt_x,
                tilt_y: self.settings.sensor_tilt_y,
                gyro_z: self.settings.sensor_gyro_z,
            };
            if let Some(emulator) = self.emulator.as_ref() {
                emulator.borrow_mut().set_sensor_state(state);
            }
        }
    }

    /// `Tools > BattleChip Gate…`.
    fn battlechip_window(&mut self, ctx: &egui::Context) {
        if !self.battlechip.open {
            return;
        }
        let gba = self
            .emulator
            .as_ref()
            .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gba);
        let attached = self
            .emulator
            .as_ref()
            .is_some_and(|emulator| emulator.borrow().battlechip_status().is_some());
        match self
            .battlechip
            .window(ctx, gba, &mut self.settings, attached)
        {
            BattlechipCommand::None => {}
            BattlechipCommand::Attach => {
                self.attach_battlechip();
                self.settings_dirty = true;
            }
            BattlechipCommand::Detach => {
                self.detach_battlechip();
                self.settings_dirty = true;
            }
        }
    }

    /// `File > Load camera image…` preview window.
    fn camera_window(&mut self, ctx: &egui::Context) {
        let gb = self
            .emulator
            .as_ref()
            .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gb);
        match self.camera.window(ctx, gb) {
            CameraCommand::None => {}
            CameraCommand::Load => self.load_camera_image(),
            CameraCommand::Clear => self.clear_camera_image(),
        }
    }

    /// `Tools > GBA layer placement…`.
    fn layer_window(&mut self, ctx: &egui::Context) {
        if !self.show_layers {
            return;
        }
        let gba = self
            .emulator
            .as_ref()
            .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gba);
        let mut open = self.show_layers;
        egui::Window::new("GBA layer placement")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add_enabled_ui(gba, |ui| {
                    ui.label("Object (OBJ) offset");
                    let mut obj = self.obj_offset;
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut obj.0)
                                    .range(-240..=240)
                                    .prefix("X "),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut obj.1)
                                    .range(-160..=160)
                                    .prefix("Y "),
                            )
                            .changed();
                    });
                    if changed {
                        self.set_obj_offset(obj.0, obj.1);
                    }
                    ui.separator();
                    for index in 0..2 {
                        ui.label(format!("Window {}", index));
                        let mut window = self.window_offsets[index];
                        let mut changed = false;
                        ui.horizontal(|ui| {
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut window.0)
                                        .range(-240..=240)
                                        .prefix("X "),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut window.1)
                                        .range(-160..=160)
                                        .prefix("Y "),
                                )
                                .changed();
                        });
                        if changed {
                            self.set_window_offset(index, window.0, window.1);
                        }
                    }
                    ui.separator();
                    if ui.button("Reset offsets").clicked() {
                        self.reset_layer_offsets();
                    }
                    ui.small("Offsets apply to the software and OpenGL sinks live.");
                    ui.small("A machine reset clears them.");
                });
                if !gba {
                    ui.separator();
                    ui.label("Layer offsets are a Game Boy Advance feature.");
                }
            });
        self.show_layers = open;
    }

    /// Whether a menu, popup or one of the tool dialogs is open.
    fn dialog_open(&self, ctx: &egui::Context) -> bool {
        egui::Popup::is_any_open(ctx)
            || self.debugger.open
            || self.debugger.console_open
            || self.script_console_open
            || self.gdb.open
            || self.show_cheats
            || self.show_remap
            || self.show_dolphin
            || self.show_about
            || self.settings_dialog.open
            || self.shortcuts_editor.open
            || self.overrides_dialog.open
            || self.memory_viewer.open
            || self.palette_viewer.open
            || self.tile_viewer.open
            || self.map_viewer.open
            || self.oam_viewer.open
            || self.sensors.open
            || self.battlechip.open
            || self.camera.open
            || self.show_layers
            || self.log_viewer.open
            || self.library.open
            || self.frame_history.open
            || self.save_tools.open
            || self.state_browser.is_some()
            || self.preview.is_some()
            || self.show_printer
            || self.rom_info.is_some()
            || self.remap_capture.is_some()
    }

    /// Saves the window size and position, skipping fullscreen and maximized states.
    fn capture_geometry(&mut self, ctx: &egui::Context) {
        let geometry = ctx.input(|input| {
            let viewport = input.viewport();
            if viewport.fullscreen.unwrap_or(false)
                || viewport.maximized.unwrap_or(false)
                || viewport.minimized.unwrap_or(false)
            {
                return (None, None);
            }
            (
                viewport
                    .inner_rect
                    .map(|rect| (rect.width().round(), rect.height().round())),
                viewport
                    .outer_rect
                    .map(|rect| (rect.min.x.round(), rect.min.y.round())),
            )
        });
        if let Some(size) = geometry.0
            && self.settings.window_size != Some(size)
        {
            self.settings.window_size = Some(size);
            self.settings_dirty = true;
        }
        if let Some(position) = geometry.1
            && self.settings.window_position != Some(position)
        {
            self.settings.window_position = Some(position);
            self.settings_dirty = true;
        }
    }

    fn debugger_window(&mut self, ctx: &egui::Context) {
        let mut request = self
            .debugger
            .window(ctx, self.emulator.as_ref(), &mut self.paused);
        let console = self
            .debugger
            .console_window(ctx, self.emulator.as_ref(), &mut self.paused);
        if request == DebugRequest::None {
            request = console;
        }
        match request {
            DebugRequest::None => {}
            DebugRequest::Pause(paused) => {
                if paused != self.paused {
                    self.set_paused(paused);
                }
            }
            DebugRequest::StepFrame => {
                if self.paused {
                    self.step_frame();
                }
            }
            DebugRequest::Reset => {
                self.reset_machine();
                self.debugger.clear_hit();
            }
        }
    }

    /// The Lua console: per-line evaluation, script picker/run, restart/stop and autorun.
    fn scripting_window(&mut self, ctx: &egui::Context) {
        if !self.script_console_open {
            return;
        }
        let mut open = self.script_console_open;
        egui::Window::new("Scripting console")
            .open(&mut open)
            .default_size([720.0, 520.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Run script…").clicked() {
                        self.script_dialog();
                    }
                    let running = self.script.is_some();
                    if ui.add_enabled(running, egui::Button::new("Stop")).clicked() {
                        self.stop_script();
                    }
                    let restartable =
                        self.script_path.is_some() || self.settings.autorun_script.is_some();
                    if ui
                        .add_enabled(restartable, egui::Button::new("Restart"))
                        .clicked()
                    {
                        self.restart_script();
                    }
                    ui.separator();
                    let mut autorun = self.settings.autorun_script.is_some();
                    if ui
                        .checkbox(&mut autorun, "Run on ROM load")
                        .on_hover_text(
                            "Executes the autorun script whenever a cartridge is installed",
                        )
                        .changed()
                    {
                        if autorun {
                            let path = self
                                .script_path
                                .clone()
                                .or_else(|| self.settings.autorun_script.clone().map(PathBuf::from))
                                .or_else(|| {
                                    rfd::FileDialog::new()
                                        .add_filter("Lua script", &["lua"])
                                        .pick_file()
                                });
                            if let Some(path) = path {
                                self.settings.autorun_script =
                                    Some(path.to_string_lossy().into_owned());
                                self.settings_dirty = true;
                            }
                        } else {
                            self.settings.autorun_script = None;
                            self.settings_dirty = true;
                        }
                    }
                    if ui.button("Set autorun file…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("Lua script", &["lua"])
                            .pick_file()
                    {
                        self.settings.autorun_script = Some(path.to_string_lossy().into_owned());
                        self.settings_dirty = true;
                    }
                });
                let running = self
                    .script
                    .as_ref()
                    .and_then(Runtime::loaded_name)
                    .or_else(|| {
                        self.script_path
                            .as_ref()
                            .map(|path| path.display().to_string())
                    });
                ui.horizontal(|ui| {
                    match running.as_deref() {
                        Some(name) => {
                            ui.label(format!("script: {name}"));
                        }
                        None => {
                            ui.small("no script loaded; enter Lua below to evaluate it");
                        }
                    }
                    if let Some(autorun) = self.settings.autorun_script.as_deref() {
                        ui.separator();
                        ui.small(format!("autorun: {autorun}"));
                    }
                });
                ui.separator();
                let output = self.script_output.borrow().join("\n");
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .stick_to_bottom(true)
                    .id_salt("script_console_output")
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(output).monospace())
                                .selectable(true),
                        );
                    });
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.script_input)
                        .desired_width(f32::INFINITY)
                        .hint_text("=2 + 2, print(\"hi\"), emu:read8(0x02000000)"),
                );
                if response.has_focus() {
                    if ui.input(|input| input.key_pressed(egui::Key::ArrowUp)) {
                        self.script_history_prev();
                    }
                    if ui.input(|input| input.key_pressed(egui::Key::ArrowDown)) {
                        self.script_history_next();
                    }
                }
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                let submit = ui.button("Evaluate").clicked()
                    || (enter && response.has_focus())
                    || (response.lost_focus() && enter);
                if submit {
                    let line = std::mem::take(&mut self.script_input);
                    if !line.trim().is_empty() {
                        self.script_history_push(line.trim());
                        {
                            let mut output = self.script_output.borrow_mut();
                            if output.len() >= 400 {
                                output.remove(0);
                            }
                            output.push(format!("> {}", line.trim()));
                        }
                        self.eval_script(&line);
                    }
                }
                if let Some(message) = self.script_errors.borrow().last() {
                    ui.colored_label(egui::Color32::LIGHT_RED, message);
                }
            });
        self.script_console_open = open;
    }

    fn cheats_window(&mut self, ctx: &egui::Context) {
        if !self.show_cheats {
            return;
        }
        let mut open = self.show_cheats;
        let mut remove = None;
        let mut toggle = None;
        let mut add = false;
        egui::Window::new("Cheats")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                let Some(cheats) = self.cheats.as_ref() else {
                    ui.label("Open a ROM to edit its cheat list.");
                    return;
                };
                if cheats.is_empty() {
                    ui.label("No cheats. Add a GameShark, Game Genie or Code Breaker line.");
                }
                for (index, entry) in cheats.entries().iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut enabled = entry.enabled;
                        if ui.checkbox(&mut enabled, "").changed() {
                            toggle = Some((index, enabled));
                        }
                        ui.monospace(&entry.code);
                        if ui.small_button("Remove").clicked() {
                            remove = Some(index);
                        }
                    });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Code:");
                    let response = ui.text_edit_singleline(&mut self.cheat_input);
                    if response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter))
                    {
                        add = true;
                    }
                    if ui.button("Add").clicked() {
                        add = true;
                    }
                });
                if let Some(message) = &self.cheat_error {
                    ui.colored_label(egui::Color32::LIGHT_RED, message);
                }
            });
        self.show_cheats = open;
        if let Some((index, enabled)) = toggle
            && let Some(cheats) = self.cheats.as_mut()
        {
            cheats.set_enabled(index, enabled);
        }
        if let Some(index) = remove {
            self.remove_cheat(index);
        }
        if add {
            let mut code = std::mem::take(&mut self.cheat_input);
            self.add_cheat_code(&code);
            if self.cheat_error.is_none() {
                code.clear();
            } else {
                self.cheat_input = code;
            }
        }
    }

    /// Builds the remap menu for the selected input source from the live key map.
    fn build_remap_menu(&mut self) {
        let sources = frontend_input::input_key_sources();
        let source = sources[self.remap_source.min(sources.len() - 1)].clone();
        let keys = GuiInputKeys {
            name: source.name,
            id: source.id,
            key_names: source.key_names,
        };
        let interface = empty_interface_map();
        self.remap_menu = Some(RemapMenu::new(self.input.map(), &interface, &keys));
    }

    /// Feeds the key or controller button pressed while the remap window waits into its row.
    fn capture_remap(&mut self, ctx: &egui::Context) {
        let Some(index) = self.remap_capture else {
            return;
        };
        if self.remap_source == 0 {
            let mut cancelled = false;
            let captured = ctx.input(|input| {
                for event in &input.events {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        ..
                    } = event
                    {
                        if *key == egui::Key::Escape {
                            cancelled = true;
                            return None;
                        }
                        return map_key(*key).map(|key| key.index());
                    }
                }
                None
            });
            if cancelled {
                self.remap_capture = None;
                self.remap_message = "Remap cancelled".to_owned();
                return;
            }
            if let Some(binding) = captured {
                self.set_remap_binding(index, binding);
            }
        } else if let Some(binding) = self.gamepad.as_mut().and_then(Gamepad::take_capture) {
            self.set_remap_binding(index, binding);
        }
    }

    fn set_remap_binding(&mut self, index: usize, binding: i32) {
        self.remap_capture = None;
        let Some(menu) = self.remap_menu.as_mut() else {
            return;
        };
        let Some(item) = menu.items.get_mut(index) else {
            return;
        };
        item.state = (binding + 1) as u32;
        self.remap_message = format!("{}: {:?}", item.title, binding);
    }

    /// Writes the menu's bindings into the live mapper and the settings file.
    fn apply_remap(&mut self, mut menu: RemapMenu) {
        let mut interface = empty_interface_map();
        let report = menu.apply(self.input.map_mut(), &mut interface);
        let keyboard = crate::input::bindings(self.input.map(), BINDING_KEY);
        let controller = crate::input::bindings(self.input.map(), BINDING_CONTROLLER);
        self.settings.keyboard_bindings.clone_from(&keyboard);
        self.settings.controller_bindings.clone_from(&controller);
        self.settings_dirty = true;
        if let Some(gamepad) = self.gamepad.as_mut() {
            gamepad.apply_bindings(&keyboard, &controller);
        }
        let sources = frontend_input::input_key_sources();
        let names = &sources[self.remap_source.min(sources.len() - 1)].key_names;
        let mut conflicts = Vec::new();
        for conflict in report.game_conflicts {
            let name = names
                .get(conflict.key as usize)
                .and_then(Option::as_deref)
                .unwrap_or("Unmapped");
            conflicts.push(format!(
                "{name} is bound to {} actions",
                conflict.slots.len()
            ));
        }
        self.remap_message = if conflicts.is_empty() {
            "Bindings saved".to_owned()
        } else {
            format!("Bindings saved with conflicts: {}", conflicts.join("; "))
        };
        self.notice = self.remap_message.clone();
        self.remap_menu = Some(menu);
    }

    fn remap_window(&mut self, ctx: &egui::Context) {
        if !self.show_remap {
            if self.remap_capture.take().is_some() {
                self.input.release_all();
                self.pad_keys = 0;
                if let Some(gamepad) = self.gamepad.as_mut() {
                    gamepad.release();
                }
            }
            return;
        }
        if self.remap_menu.is_none() {
            self.build_remap_menu();
        }
        self.capture_remap(ctx);
        let Some(menu) = self.remap_menu.take() else {
            return;
        };
        let mut open = self.show_remap;
        let mut switch_source = None;
        let mut capture_request = None;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("Input remapping")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (index, source) in frontend_input::input_key_sources().iter().enumerate() {
                        if ui.radio(self.remap_source == index, &source.name).clicked()
                            && self.remap_source != index
                        {
                            switch_source = Some(index);
                        }
                    }
                });
                ui.small("Click an action, then press the new key or controller button.");
                ui.separator();
                for (index, item) in menu.items.iter().enumerate() {
                    if item.readonly {
                        ui.label(egui::RichText::new(&item.title).strong());
                        continue;
                    }
                    match item.data {
                        RemapData::Save => {
                            if ui.button(&item.title).clicked() {
                                save = true;
                            }
                        }
                        RemapData::Cancel => {
                            if ui.button(&item.title).clicked() {
                                cancel = true;
                            }
                        }
                        RemapData::GameKey(_) | RemapData::InterfaceKey(_) => {
                            let binding = item
                                .valid_states
                                .as_ref()
                                .and_then(|states| states.get(item.state as usize))
                                .and_then(Option::as_deref)
                                .unwrap_or("Unmapped");
                            let label = format!("{}: {binding}", item.title);
                            let waiting = self.remap_capture == Some(index);
                            let text = if waiting { "Press…" } else { label.as_str() };
                            if ui
                                .add_enabled(self.remap_capture.is_none(), egui::Button::new(text))
                                .clicked()
                            {
                                capture_request = Some(index);
                            }
                        }
                        RemapData::None => {}
                    }
                }
                if !self.remap_message.is_empty() {
                    ui.separator();
                    ui.label(&self.remap_message);
                }
            });
        self.remap_menu = Some(menu);
        if let Some(index) = switch_source {
            self.remap_source = index;
            self.remap_capture = None;
            self.build_remap_menu();
        }
        if let Some(index) = capture_request {
            self.input.release_all();
            self.pad_keys = 0;
            if let Some(gamepad) = self.gamepad.as_mut() {
                gamepad.release();
            }
            if self.remap_source == 0 {
                self.remap_capture = Some(index);
                self.remap_message = "Press a keyboard key (Escape cancels)".to_owned();
            } else if self.gamepad.is_some() {
                if let Some(gamepad) = self.gamepad.as_mut() {
                    gamepad.start_capture();
                }
                self.remap_capture = Some(index);
                self.remap_message = "Press a controller button".to_owned();
            } else {
                self.remap_message = "No controller connected".to_owned();
            }
        }
        if save {
            let Some(menu) = self.remap_menu.take() else {
                return;
            };
            self.apply_remap(menu);
        }
        if cancel {
            open = false;
        }
        self.show_remap = open;
        if !open {
            self.remap_capture = None;
        }
    }

    /// The `Save state…` / `Load state…` window: a 5x2 grid of slots with thumbnails.
    fn state_window(&mut self, ctx: &egui::Context) {
        let Some(mut browser) = self.state_browser.take() else {
            return;
        };
        let title = browser.title();
        let mode = browser.mode;
        let mut open = true;
        let mut action = None;
        egui::Window::new(title)
            .open(&mut open)
            .resizable(true)
            .default_width(660.0)
            .show(ctx, |ui| {
                ui.small(match mode {
                    StateMode::Save => {
                        "Pick a slot to write; an occupied slot asks before it is replaced. \
                         Shift+F1–F9 save slots 1–9."
                    }
                    StateMode::Load => {
                        "Load or delete a slot. F1–F9 load slots 1–9. Missing or corrupt \
                         thumbnails are listed without one."
                    }
                });
                egui::Grid::new("state-slots")
                    .num_columns(5)
                    .spacing([8.0, 8.0])
                    .show(ui, |ui| {
                        for (index, view) in browser.slots.iter_mut().enumerate() {
                            state_slot_card(ui, view, mode, &mut browser.confirm, &mut action);
                            if index % 5 == 4 {
                                ui.end_row();
                            }
                        }
                    });
                if let Some(pending) = browser.confirm {
                    ui.separator();
                    let (text, label) = match pending {
                        StateConfirm::Overwrite(slot) => (
                            format!("Overwrite slot {slot}? Its state and thumbnail are replaced."),
                            "Overwrite",
                        ),
                        StateConfirm::Delete(slot) => (
                            format!("Delete slot {slot}? Its state and thumbnail are removed."),
                            "Delete",
                        ),
                    };
                    ui.horizontal(|ui| {
                        ui.colored_label(egui::Color32::from_rgb(0xE0, 0xB0, 0x40), text);
                        if ui.button(label).clicked() {
                            action = Some(match pending {
                                StateConfirm::Overwrite(slot) => StateAction::Save(slot),
                                StateConfirm::Delete(slot) => StateAction::Delete(slot),
                            });
                            browser.confirm = None;
                        }
                        if ui.button("Cancel").clicked() {
                            browser.confirm = None;
                        }
                    });
                }
            });
        if let Some(action) = action {
            let succeeded = match action {
                StateAction::Save(slot) => self.save_slot(slot),
                StateAction::Load(slot) => self.load_slot(slot),
                StateAction::Delete(slot) => self.delete_slot(slot),
            };
            if succeeded {
                open = false;
            }
        }
        if open {
            // A failed action may still have changed files (a saved state with a failed
            // thumbnail); refresh so the grid always matches the disk.
            browser.reload();
            self.state_browser = Some(browser);
        }
    }

    /// The screenshot preview window: shows the PNG F12 just wrote and offers Save as….
    fn preview_window(&mut self, ctx: &egui::Context) {
        let Some(preview) = self.preview.as_mut() else {
            return;
        };
        let mut open = true;
        let mut save_as = false;
        egui::Window::new("Screenshot")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                let (width, height) = preview.size();
                ui.horizontal(|ui| {
                    ui.label(format!("{width}x{height}"));
                    if ui.button("Save as…").clicked() {
                        save_as = true;
                    }
                });
                ui.small(preview.path().display().to_string());
                let texture = preview.texture(ctx).id();
                let available = ui.available_size();
                let scale = (available.x / width as f32)
                    .min(available.y / height as f32)
                    .clamp(0.25, 4.0);
                let size = egui::vec2(width as f32 * scale, height as f32 * scale);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().image(
                    texture,
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            });
        if save_as {
            let default_name = self.preview.as_ref().and_then(|preview| {
                preview
                    .path()
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            });
            let mut dialog = rfd::FileDialog::new().add_filter("PNG image", &["png"]);
            if let Some(name) = default_name {
                dialog = dialog.set_file_name(name);
            }
            let result = dialog.save_file().and_then(|target| {
                self.preview
                    .as_ref()
                    .map(|preview| preview.save_as(&target))
            });
            match result {
                Some(Ok(())) => self.notify("saved screenshot copy"),
                Some(Err(message)) => self.error = Some(message),
                None => {}
            }
        }
        if !open {
            self.preview = None;
        }
    }

    fn error_window(&mut self, ctx: &egui::Context) {
        let Some(message) = self.error.clone() else {
            self.osd_error = None;
            return;
        };
        if self.osd_error.as_deref() != Some(message.as_str()) {
            self.osd
                .push(message.clone(), OsdKind::Error, Instant::now());
            self.osd_error = Some(message.clone());
        }
        egui::Window::new("Error")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(message).color(egui::Color32::LIGHT_RED));
                if ui.button("Close").clicked() {
                    self.error = None;
                }
            });
    }

    fn dolphin_window(&mut self, ctx: &egui::Context) {
        if !self.show_dolphin {
            return;
        }
        let mut open = true;
        egui::Window::new("Dolphin link")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label("GameCube Dolphin TCP bridge (GBA Joybus).");
                egui::Grid::new("dolphin-address")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("Host");
                        ui.text_edit_singleline(&mut self.dolphin_host);
                        ui.end_row();
                        ui.label("Data port");
                        ui.text_edit_singleline(&mut self.dolphin_data_port);
                        ui.end_row();
                        ui.label("Clock port");
                        ui.text_edit_singleline(&mut self.dolphin_clock_port);
                        ui.end_row();
                    });
                let loaded = self
                    .emulator
                    .as_ref()
                    .is_some_and(|emulator| emulator.borrow().kind() == PlatformKind::Gba);
                let attached = self
                    .emulator
                    .as_ref()
                    .is_some_and(|emulator| emulator.borrow().dolphin_status().is_some());
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(loaded, egui::Button::new("Connect"))
                        .on_disabled_hover_text("load a Game Boy Advance ROM")
                        .clicked()
                    {
                        self.connect_dolphin();
                    }
                    if ui
                        .add_enabled(attached, egui::Button::new("Disconnect"))
                        .clicked()
                    {
                        self.disconnect_dolphin();
                    }
                });
                if let Some(status) = self
                    .emulator
                    .as_ref()
                    .and_then(|emulator| emulator.borrow().dolphin_status())
                {
                    ui.separator();
                    ui.label(status.summary());
                    ui.small(format!(
                        "{} clock slice(s), {} Joybus command(s), {} reply byte(s)",
                        status.clocks, status.commands, status.replies
                    ));
                }
                ui.small(
                    "Set MGBA_DOLPHIN_HOST / MGBA_DOLPHIN_DATA_PORT / \
                     MGBA_DOLPHIN_CLOCK_PORT before starting to change the defaults.",
                );
            });
        self.show_dolphin = open;
    }

    /// The `File > ROM info…` dialog: header, size, digests and save path.
    fn rom_info_window(&mut self, ctx: &egui::Context) {
        if self.rom_info.is_none() {
            return;
        }
        let mut open = true;
        if let Some(view) = self.rom_info.as_ref() {
            egui::Window::new("ROM info")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    egui::Grid::new("rom-info")
                        .num_columns(2)
                        .spacing([16.0, 4.0])
                        .show(ui, |ui| {
                            let unknown = |value: &str| {
                                if value.is_empty() {
                                    "(unknown)".to_owned()
                                } else {
                                    value.to_owned()
                                }
                            };
                            info_row(ui, "Title", unknown(&view.info.title));
                            info_row(ui, "Code", unknown(&view.info.code));
                            info_row(ui, "Maker", unknown(&view.info.maker));
                            info_row(ui, "Version", view.info.version.to_string());
                            info_row(ui, "Size", format!("{} bytes", view.info.size));
                            info_row(
                                ui,
                                "CRC32",
                                view.info.crc32.map_or_else(
                                    || "(unknown)".to_owned(),
                                    |crc| format!("{crc:08x}"),
                                ),
                            );
                            info_row(
                                ui,
                                "MD5",
                                view.info.md5.as_ref().map_or_else(
                                    || "(unknown)".to_owned(),
                                    |digest| hex_digest(digest),
                                ),
                            );
                            info_row(
                                ui,
                                "SHA1",
                                view.info.sha1.as_ref().map_or_else(
                                    || "(unknown)".to_owned(),
                                    |digest| hex_digest(digest),
                                ),
                            );
                            info_row(ui, "ROM", view.rom.display().to_string());
                            info_row(ui, "Save", view.save.display().to_string());
                        });
                });
        }
        if !open {
            self.rom_info = None;
        }
    }

    /// The `Tools > Game Boy Printer preview…` window: the last printed PNG.
    ///
    /// Reloads the image when a newer print lands while the window is open.
    fn printer_window(&mut self, ctx: &egui::Context) {
        if !self.show_printer {
            return;
        }
        let last = self
            .emulator
            .as_ref()
            .and_then(|emulator| emulator.borrow().printer_status())
            .and_then(|status| status.last_path);
        if let Some(path) = last.as_ref() {
            let stale = self
                .printer_preview
                .as_ref()
                .is_none_or(|preview| preview.path() != path);
            if stale {
                match Preview::load(path) {
                    Ok(preview) => self.printer_preview = Some(preview),
                    Err(message) => {
                        self.error = Some(message);
                        self.show_printer = false;
                        self.printer_preview = None;
                        return;
                    }
                }
            }
        }
        let Some(preview) = self.printer_preview.as_mut() else {
            self.show_printer = false;
            return;
        };
        let mut open = true;
        let mut save_as = false;
        egui::Window::new("Game Boy Printer")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                let (width, height) = preview.size();
                ui.horizontal(|ui| {
                    ui.label(format!("{width}x{height}"));
                    ui.small(preview.path().display().to_string());
                    if ui.button("Save as…").clicked() {
                        save_as = true;
                    }
                });
                let texture = preview.texture(ctx).id();
                let available = ui.available_size();
                let scale = (available.x / width as f32)
                    .min(available.y / height as f32)
                    .clamp(0.25, 8.0);
                let size = egui::vec2(width as f32 * scale, height as f32 * scale);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().image(
                    texture,
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            });
        if save_as {
            let default_name = self.printer_preview.as_ref().and_then(|preview| {
                preview
                    .path()
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            });
            let mut dialog = rfd::FileDialog::new().add_filter("PNG image", &["png"]);
            if let Some(name) = default_name {
                dialog = dialog.set_file_name(name);
            }
            let result = dialog.save_file().and_then(|target| {
                self.printer_preview
                    .as_ref()
                    .map(|preview| preview.save_as(&target))
            });
            match result {
                Some(Ok(())) => self.notify("saved printer image copy"),
                Some(Err(message)) => self.error = Some(message),
                None => {}
            }
        }
        if !open {
            self.show_printer = false;
            self.printer_preview = None;
        }
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let mut open = true;
        egui::Window::new("About mgba-ui")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.heading("mgba-ui");
                ui.label(env!("CARGO_PKG_VERSION"));
                ui.label("Rust frontend for the ported mGBA cores.");
                ui.label("Game Boy, Game Boy Color and Game Boy Advance, no C core.");
                ui.separator();
                ui.monospace("X / Z: A / B      A / S: L / R");
                ui.monospace("Enter / Backspace: Start / Select");
                ui.monospace("Ctrl+P: pause      Ctrl+R: reset      Tab: hold fast-forward");
                ui.monospace(
                    "Ctrl+Tab: toggle fast-forward (speed in Emulation > Fast-forward speed)",
                );
                ui.monospace(
                    "Tools > Shortcuts… rebinds every menu action, with conflicts refused",
                );
                ui.monospace("Arrows: d-pad      F1-F9 / Shift+F1-F9: load/save slot");
                ui.monospace("Emulation > Save/Load state…: slot browser with PNG thumbnails");
                ui.monospace("Ctrl+Z: hold to rewind continuously (rebindable)");
                ui.monospace("Ctrl+G: hold the GameShark button");
                ui.monospace("Ctrl+M: show/hide the menu bar      Esc: leave fullscreen");
                ui.monospace("F11: debugger window");
                ui.monospace("F12: screenshot (PNG) with preview and Save as…");
                ui.monospace("View > Shader: GPU GLSL (None/scanlines/LCD/CRT) or CPU effects");
                ui.monospace(
                    "Video > Renderer: GBA OpenGL (RGBA readback) or software; GB always software",
                );
                ui.monospace(
                    "Tools > Debugger console: CLI debugger commands with history and help",
                );
                ui.monospace("Tools > GDB stub: GDB remote protocol on a host and port");
                ui.monospace("Tools > Scripting console: Lua evaluation, script files and autorun");
                ui.monospace("Tools > Autofire: per-button pulses with a configurable period");
                ui.monospace("Tools > Input remapping: rebind keyboard/controller actions");
                ui.monospace(
                    "Tools > Scan e-Reader dotcodes: decode a card image onto the e-Reader",
                );
                ui.monospace("Tools > Record video: FFV1/Matroska, 60 fps, no audio");

                let (width, height) = self.image_size;
                ui.label(format!("framebuffer {width}x{height}"));
            });
        self.show_about = open;
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        // Delete the shader program, buffers and GBA renderer while the context is current.
        if let Some(emulator) = self.emulator.clone()
            && let Emulator::Gba(session) = &mut *emulator.borrow_mut()
        {
            session.disable_gl();
        }
        if let (Some(gpu), Some(gl)) = (self.gpu.take(), gl) {
            gpu.destroy(gl);
        }
    }

    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        self.capture_geometry(&ctx);
        let capturing = self.remap_capture.is_some() || self.shortcuts_editor.capturing();
        if !ctx.input(|input| input.focused) {
            // Keyboards release through `Input::events`; the pad has to do it itself.
            self.pad_keys = 0;
            if let Some(gamepad) = self.gamepad.as_mut() {
                gamepad.release();
            }
        } else if let Some(gamepad) = self.gamepad.as_mut() {
            let keys = gamepad.poll();
            self.pad_keys = if capturing { 0 } else { keys };
        }
        let actions = if capturing {
            Vec::new()
        } else {
            self.input.events(&ctx)
        };
        self.link_keys = if capturing || self.link.is_none() {
            0
        } else {
            player2_keys(&ctx)
        };
        self.handle_actions(actions);

        let typing = ctx.egui_wants_keyboard_input();
        let (escape, shark_held, focused, minimized) = ctx.input(|input| {
            let ctrl = input.modifiers.ctrl || input.modifiers.command;
            (
                input.key_pressed(egui::Key::Escape),
                !typing && input.key_down(egui::Key::G) && ctrl,
                input.focused,
                input.viewport().minimized.unwrap_or(false),
            )
        });
        if self.focused != focused {
            self.focused = focused;
            self.update_audio_mute();
        }
        self.rewind_held =
            !typing && !capturing && shortcuts::held(&ctx, &self.settings, "rewind", false);
        if escape && self.remap_capture.is_none() && !typing {
            let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
            if fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            if self.settings.hide_menu {
                self.set_hide_menu(false);
            }
        }
        let menu_actions = shortcuts::poll(&ctx, &self.settings, capturing);
        if !menu_actions.is_empty() {
            self.handle_menu_actions(&ctx, menu_actions);
        }
        if self.settings.pause_on_focus_loss
            && self.emulator.is_some()
            && (!focused || minimized)
            && !self.paused
        {
            self.set_paused(true);
        }
        if self.settings.pause_on_menu_open && self.emulator.is_some() {
            let open = self.dialog_open(&ctx);
            if open && !self.dialog_was_open && !self.paused {
                self.set_paused(true);
                self.auto_paused = true;
            } else if !open && self.dialog_was_open && self.auto_paused {
                self.auto_paused = false;
                self.set_paused(false);
            }
            self.dialog_was_open = open;
        } else {
            self.dialog_was_open = false;
        }
        self.gdb.pump(self.emulator.as_ref());
        let shark_down = self.game_shark || shark_held;
        if shark_down != self.game_shark_down {
            if let Some(cheats) = self.cheats.as_mut() {
                cheats.press_button(shark_down);
            }
            self.game_shark_down = shark_down;
        }

        // Tab holds fast-forward; the configurable chord (Ctrl+Tab by default) latches it.
        let turbo_held = !capturing
            && ctx.input(|input| {
                input.key_down(egui::Key::Tab) && !(input.modifiers.ctrl || input.modifiers.command)
            });

        let now = Instant::now();
        self.osd.expire(now);
        // Install or remove the GL sink before any frame runs, and after a live menu switch.
        self.apply_gba_renderer();
        let running = !self.paused && self.emulator.is_some();
        let turboing = running && (self.turbo_toggle || turbo_held);
        self.set_turbo(turboing);
        let rewinding = self.rewind_held
            && self.emulator.is_some()
            && self.frames_run > 0
            && self.rewind.len() > 1
            && self.script.is_none()
            && self.state_browser.is_none()
            && self.remap_capture.is_none()
            && !turboing;
        if rewinding {
            // Holding the rewind key steps back every update instead of once per press.
            self.rewind_one();
            self.last_update = now;
            self.frame_accumulator = Duration::ZERO;
            self.update_texture(&ctx);
            ctx.request_repaint();
        } else if running {
            let speed = self.settings.fast_forward_speed;
            let mut advanced = 0;
            if turboing && speed == 0 {
                // Unthrottled: fill the update budget instead of following wall-clock time.
                let burst = Instant::now();
                while advanced < TURBO_MAX_FRAMES && burst.elapsed() < TURBO_BUDGET {
                    self.step_frame();
                    advanced += 1;
                    if self.paused {
                        break;
                    }
                }
                self.frame_accumulator = Duration::ZERO;
            } else {
                let multiplier = if turboing { speed.max(1) } else { 1 };
                let mut step = self.settings.fps_target.frame_duration() / multiplier;
                if !turboing
                    && self.settings.audio_video_sync
                    && let Some(audio) = self.audio.as_ref()
                    && !audio.is_muted()
                {
                    // Nudge the clock against how much audio is queued: run ahead when the
                    // device is starving, and slow down before the queue grows too long.
                    let queued = audio.queued_ms();
                    let buffer = audio.buffer_ms().max(8) as f32;
                    if queued > buffer * 0.75 {
                        step = step.saturating_mul(2);
                    } else if queued < buffer * 0.25 {
                        step /= 2;
                    }
                }
                let catch_up = MAX_CATCH_UP.saturating_mul(multiplier);
                self.frame_accumulator += now
                    .saturating_duration_since(self.last_update)
                    .min(Duration::from_millis(250));
                while self.frame_accumulator >= step && advanced < catch_up {
                    self.step_frame();
                    self.frame_accumulator -= step;
                    advanced += 1;
                    if self.paused {
                        // A breakpoint (or Ctrl+P) stopped the run mid-frame.
                        self.frame_accumulator = Duration::ZERO;
                        break;
                    }
                }
            }
            self.last_update = now;
            self.update_texture(&ctx);
            ctx.request_repaint();
        } else {
            // Refresh the dialogs and the status bar while paused.
            self.last_update = now;
            self.update_texture(&ctx);
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        if self.last_save_check.elapsed() >= SAVE_INTERVAL {
            self.last_save_check = Instant::now();
            self.persist_save();
        }
        let autosave = Duration::from_secs(u64::from(self.settings.autosave_interval));
        if !autosave.is_zero() && self.last_autosave.elapsed() >= autosave {
            self.last_autosave = Instant::now();
            self.autosave();
        }
        self.update_window_title(&ctx);

        // Panels must be added before the central panel consumes the remaining space.
        self.menus(root);
        self.status_bar(root);
        self.view(root);
        self.cheats_window(&ctx);
        self.settings_window(&ctx);
        self.overrides_window(&ctx);
        self.tools_windows(&ctx);
        self.remap_window(&ctx);
        self.dolphin_window(&ctx);
        self.debugger_window(&ctx);
        self.scripting_window(&ctx);
        self.gdb.window(&ctx, self.emulator.as_ref());
        self.preview_window(&ctx);
        self.printer_window(&ctx);
        self.rom_info_window(&ctx);
        self.state_window(&ctx);
        if self.shortcuts_editor.window(&ctx, &mut self.settings) {
            self.settings_dirty = true;
        }
        self.error_window(&ctx);
        self.about_window(&ctx);

        if self.settings_dirty {
            self.settings_dirty = false;
            if let Err(message) = self.settings.save_to(&self.settings_path) {
                self.error = Some(message);
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop_video_log();
        self.stop_recording();
        self.stop_gif();
        self.gdb.stop();
        self.script = None;
        self.persist_save();
        if self.settings_dirty {
            let _ = self.settings.save_to(&self.settings_path);
        }
    }
}
