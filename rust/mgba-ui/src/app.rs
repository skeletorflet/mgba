//! The eframe application: framebuffer, menus, status bar and the cheat/script dialogs.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use frontend_input::Action;

use crate::audio::{self, Output as AudioOutput};
use crate::cheats::Cheats;
use crate::emulator::{Emulator, PlatformKind, write_image};
use crate::gamepad::Gamepad;
use crate::input::Input;
use crate::lua::{Error as ScriptError, Runtime, Screenshot};
use crate::settings::Settings;

/// One 60 Hz emulated frame.
const FRAME_TIME: Duration = Duration::from_nanos(16_666_667);
/// Never run more than this many frames in one UI update (avoids a spiral after a stall).
const MAX_CATCH_UP: u32 = 4;
/// How often an in-memory save medium is compared against its `.sav` file.
const SAVE_INTERVAL: Duration = Duration::from_secs(10);

/// The main window state.
pub struct App {
    emulator: Option<Rc<RefCell<Emulator>>>,
    rom_path: Option<PathBuf>,
    cheats: Option<Cheats>,
    script: Option<Runtime>,
    script_errors: Rc<RefCell<Vec<String>>>,
    input: Input,
    gamepad: Option<Gamepad>,
    pad_keys: u32,
    settings: Settings,
    settings_path: PathBuf,
    settings_dirty: bool,
    audio: Option<AudioOutput>,
    save_path: Option<PathBuf>,
    last_save: Option<Vec<u8>>,
    last_save_check: Instant,
    texture: Option<egui::TextureHandle>,
    image_size: (usize, usize),
    paused: bool,
    integer_scale: bool,
    sgb_border: bool,
    error: Option<String>,
    show_about: bool,
    show_cheats: bool,
    cheat_input: String,
    cheat_error: Option<String>,
    notice: String,
    frames_run: u64,
    fps: f32,
    fps_frames: u32,
    fps_since: Instant,
    frame_accumulator: Duration,
    last_update: Instant,
    frame_dirty: bool,
    frameskip_counter: u32,
}

impl App {
    /// Builds the window state; `initial` is the ROM loaded from the command line, if any.
    #[must_use]
    pub fn new(
        initial: Option<Emulator>,
        rom_path: Option<PathBuf>,
        cheats: Vec<String>,
        script: Option<PathBuf>,
        startup_error: Option<String>,
        settings: Settings,
    ) -> Self {
        let (kind, width, height) = initial.as_ref().map_or((None, 160, 144), |emulator| {
            let (width, height) = emulator.screen_size();
            (Some(emulator.kind()), width, height)
        });
        let settings_path = Settings::path();
        let mut app = Self {
            emulator: None,
            rom_path: None,
            cheats: kind.map(Cheats::new),
            script: None,
            script_errors: Rc::new(RefCell::new(Vec::new())),
            input: Input::new(),
            gamepad: Gamepad::open().ok(),
            pad_keys: 0,
            settings,
            settings_path,
            settings_dirty: false,
            audio: None,
            save_path: None,
            last_save: None,
            last_save_check: Instant::now(),
            texture: None,
            image_size: (width, height),
            paused: false,
            integer_scale: true,
            sgb_border: false,
            error: startup_error,
            show_about: false,
            show_cheats: false,
            cheat_input: String::new(),
            cheat_error: None,
            notice: String::new(),
            frames_run: 0,
            fps: 0.0,
            fps_frames: 0,
            fps_since: Instant::now(),
            frame_accumulator: Duration::ZERO,
            last_update: Instant::now(),
            frame_dirty: true,
            frameskip_counter: 0,
        };
        if let Some(emulator) = initial {
            app.install(emulator, rom_path);
        }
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
        self.persist_save();
        self.save_path = None;
        self.last_save = None;
        let (width, height) = emulator.screen_size();
        self.sgb_border = self.settings.sgb_border && emulator.supports_sgb_border();
        if self.sgb_border {
            emulator.set_sgb_border(true);
        }
        self.cheats = Some(Cheats::new(emulator.kind()));
        self.rom_path = rom_path;
        self.emulator = Some(Rc::new(RefCell::new(emulator)));
        self.script = None;
        self.script_errors.borrow_mut().clear();
        self.image_size = (width, height);
        self.texture = None;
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
        };
        match AudioOutput::start(native_rate, request) {
            Ok(mut output) => {
                output.set_volume(self.settings.volume);
                output.set_muted(self.settings.mute);
                self.audio = Some(output);
            }
            Err(message) => eprintln!("mgba-ui: audio: {message}; continuing without sound"),
        }
    }

    /// Loads `<rom>.sav`, if it exists, into the freshly installed machine.
    fn load_save_file(&mut self) {
        self.last_save = None;
        self.save_path = self.rom_path.as_ref().map(|rom| rom.with_extension("sav"));
        self.last_save_check = Instant::now();
        let Some(path) = self.save_path.clone() else {
            return;
        };
        let Ok(data) = std::fs::read(&path) else {
            return;
        };
        let Some(emulator) = self.emulator.as_ref() else {
            return;
        };
        if emulator.borrow_mut().load_save_media(&data) {
            self.notice = format!("loaded save: {} ({} bytes)", path.display(), data.len());
            self.last_save = Some(data);
        } else {
            self.notice = format!("ignored save: {} ({} bytes)", path.display(), data.len());
        }
    }

    /// Compares the cartridge's save medium against its `.sav` file and writes it when it
    /// changed. Called periodically, when pausing, before a ROM change and on exit.
    fn persist_save(&mut self) {
        let Some(path) = self.save_path.clone() else {
            return;
        };
        let Some(emulator) = self.emulator.as_ref() else {
            return;
        };
        let Some(bytes) = emulator.borrow_mut().save_media() else {
            return;
        };
        if self.last_save.as_ref() == Some(&bytes) {
            return;
        }
        match std::fs::write(&path, &bytes) {
            Ok(()) => {
                self.notice = format!("wrote save: {} ({} bytes)", path.display(), bytes.len());
                self.last_save = Some(bytes);
            }
            Err(error) => self.error = Some(format!("cannot write {}: {error}", path.display())),
        }
    }

    /// Settings the pause state, keeping the audio queue and the save file in sync.
    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.fps = 0.0;
            self.persist_save();
            if let Some(audio) = self.audio.as_mut() {
                audio.pause();
            }
        } else {
            self.last_update = Instant::now();
            if let Some(audio) = self.audio.as_mut() {
                audio.resume();
            }
        }
    }

    /// Stores a forced Game Boy model and reloads the current cartridge with it.
    fn set_model(&mut self, model: Option<&str>) {
        self.settings.model = model.map(str::to_owned);
        self.settings_dirty = true;
        let Some(path) = self.rom_path.clone() else {
            return;
        };
        match Emulator::open_gui(&path, model) {
            Ok(emulator) => self.install(emulator, Some(path)),
            Err(message) => self.error = Some(message),
        }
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

    fn open_rom(&mut self, path: &Path) {
        match Emulator::open_gui(path, self.settings.model.as_deref()) {
            Ok(emulator) => {
                self.notice = format!("loaded {}", path.display());
                self.error = None;
                self.install(emulator, Some(path.to_path_buf()));
            }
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
        let screenshot: Screenshot = {
            let core = Rc::clone(&core);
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
        };
        let errors = Rc::clone(&self.script_errors);
        match Runtime::start(
            core,
            path_text,
            screenshot,
            (width as u32, height as u32),
            Rc::clone(&errors),
        ) {
            Ok(runtime) => {
                self.script = Some(runtime);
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
                self.error = Some(message);
            }
            Err(ScriptError::Message(message)) => {
                self.script = None;
                self.error = Some(message);
            }
        }
    }

    fn state_path(&self, slot: u8) -> Option<PathBuf> {
        let rom = self.rom_path.as_ref()?;
        Some(rom.with_extension(format!("ss{slot}")))
    }

    fn save_slot(&mut self, slot: u8) {
        let Some(emulator) = self.emulator.as_ref() else {
            self.error = Some("open a ROM before saving a state".to_owned());
            return;
        };
        let Some(path) = self.state_path(slot) else {
            self.error = Some("the ROM was not loaded from a file".to_owned());
            return;
        };
        let state = emulator.borrow_mut().save_state();
        if state.is_empty() {
            self.error = Some("the core produced an empty save state".to_owned());
            return;
        }
        match std::fs::write(&path, &state) {
            Ok(()) => self.notice = format!("saved slot {slot}: {}", path.display()),
            Err(error) => self.error = Some(format!("cannot write {}: {error}", path.display())),
        }
    }

    fn load_slot(&mut self, slot: u8) {
        let Some(emulator) = self.emulator.as_ref() else {
            self.error = Some("open a ROM before loading a state".to_owned());
            return;
        };
        let Some(path) = self.state_path(slot) else {
            self.error = Some("the ROM was not loaded from a file".to_owned());
            return;
        };
        let state = match std::fs::read(&path) {
            Ok(state) => state,
            Err(error) => {
                self.error = Some(format!("cannot read {}: {error}", path.display()));
                return;
            }
        };
        if emulator.borrow_mut().load_state(&state) {
            self.notice = format!("loaded slot {slot}: {}", path.display());
            self.frame_dirty = true;
        } else {
            self.error = Some(format!(
                "{} is not a valid save state ({} bytes)",
                path.display(),
                state.len()
            ));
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
        match write_image(&path, &frame, width, height) {
            Ok(()) => self.notice = format!("screenshot: {}", path.display()),
            Err(message) => self.error = Some(message),
        }
    }

    /// `<rom>-<unix timestamp>.png` next to the cartridge, like mGBA's Qt frontend.
    fn screenshot_path(&self) -> PathBuf {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        match &self.rom_path {
            Some(rom) => {
                let stem = rom
                    .file_stem()
                    .map_or_else(|| "mgba-ui".into(), |stem| stem.to_string_lossy());
                rom.with_file_name(format!("{stem}-{timestamp}.png"))
            }
            None => PathBuf::from(format!("mgba-ui-{timestamp}.png")),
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
        match cheats.add(&mut emulator.borrow_mut(), code) {
            Ok(()) => self.cheat_error = None,
            Err(message) => self.cheat_error = Some(message),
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

    fn handle_actions(&mut self, ctx: &egui::Context, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::TogglePause => self.set_paused(!self.paused),
                Action::Pause => self.set_paused(true),
                Action::Reset => {
                    if let Some(emulator) = self.emulator.as_ref() {
                        emulator.borrow_mut().reset();
                        self.frames_run = 0;
                        self.frame_dirty = true;
                    }
                }
                Action::SaveState(slot) => self.save_slot(slot),
                Action::LoadState(slot) => self.load_slot(slot),
                Action::Screenshot => self.screenshot(),
                Action::ToggleFullscreen => {
                    let fullscreen =
                        ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
                }
                Action::FrameAdvance => {
                    // Ctrl+N steps exactly one frame while paused.
                    if self.paused {
                        self.step_frame();
                    }
                }
                Action::AudioWait(_) | Action::Rewind(_) | Action::Debugger | Action::None => {}
                Action::Emulated { .. } => {}
            }
        }
    }

    fn step_frame(&mut self) {
        let Some(emulator) = self.emulator.as_ref() else {
            return;
        };
        let keys = self.input.keys() | self.pad_keys;
        emulator.borrow_mut().set_keys(keys);
        if let Some(script) = self.script.as_ref() {
            script.run_frame();
        } else {
            emulator.borrow_mut().run_frame();
        }
        if let Some(cheats) = self.cheats.as_mut() {
            cheats.apply(&mut emulator.borrow_mut());
        }
        if let Some(audio) = self.audio.as_mut() {
            let guard = emulator.borrow();
            audio.push(guard.audio_samples());
        }
        if let Some(audio) = self.audio.as_mut() {
            audio.tick();
        }
        self.frames_run += 1;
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
    }

    fn update_texture(&mut self, ctx: &egui::Context) {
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
        let mut pixels = vec![egui::Color32::BLACK; width * height];
        let mut copied = false;
        emulator.borrow().with_pixels(|stride, source| {
            if source.len() < stride * height || stride < width {
                return;
            }
            for y in 0..height {
                let row = &source[y * stride..y * stride + width];
                for (target, &pixel) in pixels[y * width..(y + 1) * width].iter_mut().zip(row) {
                    *target = egui::Color32::from_rgb(
                        (pixel & 0xFF) as u8,
                        ((pixel >> 8) & 0xFF) as u8,
                        ((pixel >> 16) & 0xFF) as u8,
                    );
                }
            }
            copied = true;
        });
        if !copied {
            return;
        }
        self.image_size = (width, height);
        let image = egui::ColorImage::new([width, height], pixels);
        match self.texture.as_mut() {
            Some(texture) => texture.set(image, egui::TextureOptions::NEAREST),
            None => {
                self.texture =
                    Some(ctx.load_texture("framebuffer", image, egui::TextureOptions::NEAREST));
            }
        }
        self.frame_dirty = false;
    }

    fn view(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let rect = ui.available_rect_before_wrap();
            let Some(texture) = self.texture.as_ref() else {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "No ROM loaded — File > Open ROM…",
                    egui::TextStyle::Heading.resolve(ui.style()),
                    egui::Color32::GRAY,
                );
                return;
            };
            let (width, height) = self.image_size;
            if width == 0 || height == 0 {
                return;
            }
            let available = rect.size();
            let fit = (available.x / width as f32).min(available.y / height as f32);
            let scale = if self.integer_scale {
                fit.floor().max(1.0)
            } else {
                fit
            };
            let size = egui::vec2(width as f32 * scale, height as f32 * scale);
            let image_rect = egui::Rect::from_center_size(rect.center(), size);
            ui.painter().image(
                texture.id(),
                image_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        });
    }

    fn menus(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("menubar").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("Open ROM…").clicked() {
                        ui.close();
                        self.open_dialog();
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("Emulation", |ui| {
                    let loaded = self.emulator.is_some();
                    let pause_label = if self.paused { "Resume" } else { "Pause" };
                    if ui
                        .add_enabled(loaded, egui::Button::new(pause_label))
                        .clicked()
                    {
                        ui.close();
                        self.set_paused(!self.paused);
                    }
                    if ui.add_enabled(loaded, egui::Button::new("Reset")).clicked() {
                        ui.close();
                        self.handle_actions(&ctx, vec![Action::Reset]);
                    }
                    ui.separator();
                    let mut muted = self.settings.mute;
                    if ui.checkbox(&mut muted, "Mute").changed() {
                        self.settings.mute = muted;
                        self.settings_dirty = true;
                        if let Some(audio) = self.audio.as_mut() {
                            audio.set_muted(muted);
                        }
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
                            ("CGB", Some("CGB")),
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
                        ui.menu_button("Save State", |ui| {
                            for slot in 0..10u8 {
                                if ui.button(format!("Slot {slot}")).clicked() {
                                    ui.close();
                                    self.save_slot(slot);
                                }
                            }
                        });
                        ui.menu_button("Load State", |ui| {
                            for slot in 0..10u8 {
                                if ui.button(format!("Slot {slot}")).clicked() {
                                    ui.close();
                                    self.load_slot(slot);
                                }
                            }
                        });
                    });
                });
                ui.menu_button("View", |ui| {
                    ui.checkbox(&mut self.integer_scale, "Integer scale");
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
                    ui.separator();
                    if ui.button("Toggle fullscreen").clicked() {
                        ui.close();
                        let fullscreen =
                            ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
                    }
                });
                ui.menu_button("Tools", |ui| {
                    let loaded = self.emulator.is_some();
                    if ui
                        .add_enabled(loaded, egui::Button::new("Cheats…"))
                        .clicked()
                    {
                        ui.close();
                        self.show_cheats = true;
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Run Lua script…"))
                        .clicked()
                    {
                        ui.close();
                        self.script_dialog();
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Screenshot"))
                        .clicked()
                    {
                        ui.close();
                        self.screenshot();
                    }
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
                ui.separator();
                ui.label(format!("frames: {}", self.frames_run));
                ui.separator();
                let audio = match self.audio.as_ref() {
                    Some(output) if self.settings.mute || output.is_muted() => {
                        "audio: muted".to_owned()
                    }
                    Some(output) => format!("audio: {} Hz", output.output_rate()),
                    None => "audio: off".to_owned(),
                };
                ui.label(audio);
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
                if !self.notice.is_empty() {
                    ui.separator();
                    ui.label(egui::RichText::new(&self.notice).italics());
                }
            });
        });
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

    fn error_window(&mut self, ctx: &egui::Context) {
        let Some(message) = self.error.clone() else {
            return;
        };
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
                ui.monospace("Arrows: d-pad      Ctrl+P: pause");
                ui.monospace("Ctrl+R: reset      F1-F9 / Shift+F1-F9: load/save slot");
                ui.monospace("F12: screenshot (PNG)");

                let (width, height) = self.image_size;
                ui.label(format!("framebuffer {width}x{height}"));
            });
        self.show_about = open;
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        if !ctx.input(|input| input.focused) {
            // Keyboards release through `Input::events`; the pad has to do it itself.
            self.pad_keys = 0;
            if let Some(gamepad) = self.gamepad.as_mut() {
                gamepad.release();
            }
        } else if let Some(gamepad) = self.gamepad.as_mut() {
            self.pad_keys = gamepad.poll();
        }
        let actions = self.input.events(&ctx);
        self.handle_actions(&ctx, actions);

        let now = Instant::now();
        if !self.paused && self.emulator.is_some() {
            // Fixed 60 Hz step driven by wall-clock time, so a 30 Hz UI update still runs two
            // emulated frames and a 144 Hz one still runs exactly sixty.
            self.frame_accumulator += now
                .saturating_duration_since(self.last_update)
                .min(Duration::from_millis(250));
            self.last_update = now;
            let mut advanced = 0;
            while self.frame_accumulator >= FRAME_TIME && advanced < MAX_CATCH_UP {
                self.step_frame();
                self.frame_accumulator -= FRAME_TIME;
                advanced += 1;
            }
            self.update_texture(&ctx);
            ctx.request_repaint();
        } else {
            // Refresh the dialogs and the status bar while paused.
            self.update_texture(&ctx);
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        if self.last_save_check.elapsed() >= SAVE_INTERVAL {
            self.last_save_check = Instant::now();
            self.persist_save();
        }

        // Panels must be added before the central panel consumes the remaining space.
        self.menus(root);
        self.status_bar(root);
        self.view(root);
        self.cheats_window(&ctx);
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
        self.persist_save();
        if self.settings_dirty {
            let _ = self.settings.save_to(&self.settings_path);
        }
    }
}
