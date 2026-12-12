//! The tabbed settings dialog.
//!
//! The dialog edits a copy of [`Settings`] and returns it on *Apply*, so the application can run
//! the live side effects (renderer switch, audio volume, reload for model/BIOS changes) exactly
//! once. *Reset* restores the defaults and applies them through the same path.

use eframe::egui;

use crate::effects::Effect;
use crate::settings::{GbaRenderer, MAX_REWIND_FRAMES, Settings};

/// What the dialog asks the application to do after this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Nothing changed.
    None,
    /// Apply this settings object.
    Apply(Box<Settings>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    General,
    Video,
    Audio,
    Input,
    Emulation,
}

/// The open settings dialog.
pub struct SettingsDialog {
    /// Whether the window is open.
    pub open: bool,
    draft: Settings,
    tab: Tab,
    status: Option<String>,
}

impl SettingsDialog {
    /// A closed dialog.
    #[must_use]
    pub fn new() -> Self {
        Self {
            open: false,
            draft: Settings::default(),
            tab: Tab::General,
            status: None,
        }
    }

    /// Opens the dialog with `settings` as the draft.
    pub fn open(&mut self, settings: &Settings) {
        self.draft = settings.clone();
        self.status = None;
        self.open = true;
    }

    fn reset(&mut self) {
        self.draft = Settings::default();
        self.status = Some("Defaults restored; press Apply to persist them".to_owned());
    }

    fn general(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("settings_general")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label("Window scale");
                egui::ComboBox::from_id_salt("settings_scale")
                    .selected_text(match self.draft.scale {
                        Some(scale) => format!("{scale}x"),
                        None => "Auto".to_owned(),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.draft.scale, None, "Auto");
                        for scale in 1..=8 {
                            ui.selectable_value(
                                &mut self.draft.scale,
                                Some(scale),
                                format!("{scale}x"),
                            );
                        }
                    });
                ui.end_row();

                ui.label("Game Boy model");
                egui::ComboBox::from_id_salt("settings_model")
                    .selected_text(self.draft.model.as_deref().unwrap_or("Auto"))
                    .show_ui(ui, |ui| {
                        for model in [
                            None,
                            Some("DMG"),
                            Some("MGB"),
                            Some("SGB"),
                            Some("SGB2"),
                            Some("CGB"),
                            Some("SCGB"),
                            Some("AGB"),
                        ] {
                            ui.selectable_value(
                                &mut self.draft.model,
                                model.map(str::to_owned),
                                model.unwrap_or("Auto"),
                            );
                        }
                    });
                ui.end_row();

                ui.label("Game Boy BIOS");
                bios_row(ui, &mut self.draft.bios_path_gb);
                ui.end_row();

                ui.label("GBA BIOS");
                bios_row(ui, &mut self.draft.bios_path_gba);
                ui.end_row();

                for (label, value, hint) in [
                    (
                        "Save directory",
                        &mut self.draft.save_directory,
                        "next to each ROM",
                    ),
                    (
                        "State directory",
                        &mut self.draft.state_directory,
                        "next to each ROM",
                    ),
                    (
                        "Screenshot directory",
                        &mut self.draft.screenshot_directory,
                        "next to each ROM",
                    ),
                    (
                        "Patch directory",
                        &mut self.draft.patch_directory,
                        "searched before the ROM folder",
                    ),
                ] {
                    ui.label(label);
                    directory_row(ui, value, hint);
                    ui.end_row();
                }
            });
        ui.separator();
        ui.checkbox(&mut self.draft.sgb_border, "Compose SGB border");
        ui.checkbox(&mut self.draft.bilinear, "Bilinear filtering");
        ui.checkbox(&mut self.draft.interframe_blend, "Interframe blending");
        ui.checkbox(&mut self.draft.lock_aspect_ratio, "Lock aspect ratio");
        ui.checkbox(&mut self.draft.hide_menu, "Hide menu bar (Ctrl+M)");
        ui.checkbox(&mut self.draft.show_osd, "Show OSD messages");
        ui.checkbox(
            &mut self.draft.show_title,
            "Show the ROM title in the window title",
        );
        ui.checkbox(
            &mut self.draft.pause_on_focus_loss,
            "Pause when the window loses focus or is minimized",
        );
    }

    fn video(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Game Boy Advance renderer");
            egui::ComboBox::from_id_salt("settings_renderer")
                .selected_text(self.draft.gba_renderer.label())
                .show_ui(ui, |ui| {
                    for renderer in [GbaRenderer::Software, GbaRenderer::OpenGl] {
                        ui.selectable_value(
                            &mut self.draft.gba_renderer,
                            renderer,
                            renderer.label(),
                        );
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Shader");
            egui::ComboBox::from_id_salt("settings_shader")
                .selected_text(self.draft.shader.label())
                .show_ui(ui, |ui| {
                    for effect in Effect::ALL {
                        ui.selectable_value(&mut self.draft.shader, effect, effect.label());
                    }
                });
        });
        ui.add(
            egui::Slider::new(&mut self.draft.shader_intensity, 0..=100)
                .text("Shader intensity")
                .suffix("%"),
        );
        ui.add(egui::Slider::new(&mut self.draft.frameskip, 0..=10).text("Frameskip"));
        ui.small("Frameskip 0 presents every frame; higher values trade smoothness for speed.");
    }

    fn audio(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.draft.mute, "Mute audio");
        ui.add(
            egui::Slider::new(&mut self.draft.volume, 0.0..=2.0)
                .text("Volume")
                .fixed_decimals(2),
        );
        ui.checkbox(
            &mut self.draft.fast_forward_mute,
            "Mute while fast-forwarding",
        );
        ui.checkbox(
            &mut self.draft.mute_unfocused,
            "Mute while the window is unfocused",
        );
        ui.checkbox(
            &mut self.draft.audio_video_sync,
            "Sync the frame clock to the audio queue",
        );
        ui.add(
            egui::Slider::new(&mut self.draft.audio_buffer_ms, 8..=500)
                .text("Queue length")
                .suffix(" ms"),
        );
        ui.horizontal(|ui| {
            ui.label("Sample rate");
            egui::ComboBox::from_id_salt("settings_audio_rate")
                .selected_text(if self.draft.audio_sample_rate == 0 {
                    "Device default".to_owned()
                } else {
                    format!("{} Hz", self.draft.audio_sample_rate)
                })
                .show_ui(ui, |ui| {
                    for rate in [0u32, 32_000, 44_100, 48_000, 96_000] {
                        let label = if rate == 0 {
                            "Device default".to_owned()
                        } else {
                            format!("{rate} Hz")
                        };
                        ui.selectable_value(&mut self.draft.audio_sample_rate, rate, label);
                    }
                });
        });
        ui.separator();
        ui.label("Per-channel toggles live in the Audio menu; disabled channel ids are kept here.");
        ui.monospace(format!("GBA channels: {:?}", self.draft.audio_channels_gba));
        ui.monospace(format!("GB channels: {:?}", self.draft.audio_channels_gb));
    }

    fn input(&mut self, ui: &mut egui::Ui) {
        ui.label(format!(
            "Keyboard bindings: {} · controller bindings: {}",
            self.draft.keyboard_bindings.len(),
            self.draft.controller_bindings.len()
        ));
        ui.small("Open Tools > Input remapping… to change individual bindings.");
        ui.horizontal(|ui| {
            if ui.button("Clear keyboard bindings").clicked() {
                self.draft.keyboard_bindings.clear();
            }
            if ui.button("Clear controller bindings").clicked() {
                self.draft.controller_bindings.clear();
            }
        });
        ui.separator();
        ui.monospace(format!("keyboard: {:?}", self.draft.keyboard_bindings));
        ui.monospace(format!("controller: {:?}", self.draft.controller_bindings));
        ui.separator();
        ui.label("Menu-action shortcuts");
        ui.small("Open Tools > Shortcuts… to rebind them; conflicts are refused there.");
        egui::Grid::new("settings_shortcuts")
            .num_columns(2)
            .spacing([16.0, 2.0])
            .show(ui, |ui| {
                for spec in crate::shortcuts::ACTIONS {
                    ui.label(spec.label);
                    ui.monospace(crate::shortcuts::text(&self.draft, spec.id));
                    ui.end_row();
                }
            });
    }

    fn emulation(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("FPS target");
            egui::ComboBox::from_id_salt("settings_fps")
                .selected_text(self.draft.fps_target.label())
                .show_ui(ui, |ui| {
                    for target in std::iter::once(crate::settings::FpsTarget::Native).chain(
                        crate::settings::FpsTarget::FIXED
                            .into_iter()
                            .map(crate::settings::FpsTarget::Fixed),
                    ) {
                        ui.selectable_value(&mut self.draft.fps_target, target, target.label());
                    }
                });
        });
        ui.checkbox(
            &mut self.draft.load_last_state,
            "Load the most recent save state when a cartridge is installed",
        );
        ui.horizontal(|ui| {
            ui.label("Autosave interval");
            ui.add(
                egui::DragValue::new(&mut self.draft.autosave_interval)
                    .range(0..=3600)
                    .suffix(" s"),
            );
            ui.small("0 disables automatic save states");
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("GBA idle loop");
            ui.add(
                egui::DragValue::new(&mut self.draft.idle_loop)
                    .speed(1)
                    .hexadecimal(8, false, true),
            );
            if ui.button("Clear").clicked() {
                self.draft.idle_loop = 0;
            }
            ui.small("0 keeps the database value");
        });
        ui.checkbox(
            &mut self.draft.vba_bug,
            "Enable the VBA compatibility bug (GBA)",
        );
        ui.checkbox(
            &mut self.draft.preload,
            "Preload ROM (stored only; the ported cores expose no API)",
        );
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Rewind depth");
            egui::ComboBox::from_id_salt("settings_rewind")
                .selected_text(format!("{} frames", self.draft.rewind_frames))
                .show_ui(ui, |ui| {
                    for frames in [0u32, 60, 300, 600, MAX_REWIND_FRAMES] {
                        let label = if frames == 0 {
                            "Off".to_owned()
                        } else {
                            format!("{frames} frames")
                        };
                        ui.selectable_value(&mut self.draft.rewind_frames, frames, label);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Fast-forward speed");
            egui::ComboBox::from_id_salt("settings_speed")
                .selected_text(match self.draft.fast_forward_speed {
                    0 => "Unlimited".to_owned(),
                    speed => format!("{speed}x"),
                })
                .show_ui(ui, |ui| {
                    for speed in [2u32, 4, 8, 16, 32, 64, 0] {
                        let label = if speed == 0 {
                            "Unlimited".to_owned()
                        } else {
                            format!("{speed}x")
                        };
                        ui.selectable_value(&mut self.draft.fast_forward_speed, speed, label);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Quick-save slot");
            egui::ComboBox::from_id_salt("settings_slot")
                .selected_text(format!("{}", self.draft.last_state_slot))
                .show_ui(ui, |ui| {
                    for slot in 0..=9 {
                        ui.selectable_value(
                            &mut self.draft.last_state_slot,
                            slot,
                            format!("{slot}"),
                        );
                    }
                });
        });
        ui.separator();
        ui.label("Core log");
        ui.horizontal(|ui| {
            ui.label("Minimum level");
            egui::ComboBox::from_id_salt("settings_log_level")
                .selected_text(
                    crate::settings::LogLevelSetting::ALL
                        .iter()
                        .find(|(level, _)| *level == self.draft.log_level)
                        .map_or("Info", |(_, label)| *label),
                )
                .show_ui(ui, |ui| {
                    for (level, label) in crate::settings::LogLevelSetting::ALL {
                        ui.selectable_value(&mut self.draft.log_level, level, label);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Log file");
            file_row(ui, &mut self.draft.log_file, "memory only");
        });
        ui.separator();
        ui.label("Video recording");
        ui.horizontal(|ui| {
            ui.label("Container");
            egui::ComboBox::from_id_salt("settings_recording_container")
                .selected_text(match self.draft.recording_container.as_str() {
                    "avi" => "AVI",
                    "mp4" => "MP4",
                    _ => "Matroska",
                })
                .show_ui(ui, |ui| {
                    for (value, label) in [
                        ("matroska", "Matroska (.mkv)"),
                        ("avi", "AVI"),
                        ("mp4", "MP4"),
                    ] {
                        ui.selectable_value(
                            &mut self.draft.recording_container,
                            value.to_owned(),
                            label,
                        );
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Codec");
            egui::ComboBox::from_id_salt("settings_recording_codec")
                .selected_text(self.draft.recording_codec.to_ascii_uppercase())
                .show_ui(ui, |ui| {
                    for codec in ["ffv1", "huffyuv", "mjpeg"] {
                        ui.selectable_value(
                            &mut self.draft.recording_codec,
                            codec.to_owned(),
                            codec.to_ascii_uppercase(),
                        );
                    }
                });
        });
        ui.small("Built with --features ffmpeg; the container/codec must be in the SDK.");
        ui.separator();
        ui.label("Recent ROMs");
        if self.draft.recent_roms.is_empty() {
            ui.small("none");
        }
        for path in &self.draft.recent_roms {
            ui.small(path);
        }
        if !self.draft.recent_roms.is_empty() && ui.button("Clear recent ROMs").clicked() {
            self.draft.recent_roms.clear();
        }
    }

    /// Draws the window and returns the pending action.
    pub fn window(&mut self, ctx: &egui::Context) -> Action {
        if !self.open {
            return Action::None;
        }
        let mut open = self.open;
        let mut close = false;
        let mut action = Action::None;
        egui::Window::new("Settings")
            .open(&mut open)
            .default_size([600.0, 480.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::General, "General");
                    ui.selectable_value(&mut self.tab, Tab::Video, "Video");
                    ui.selectable_value(&mut self.tab, Tab::Audio, "Audio");
                    ui.selectable_value(&mut self.tab, Tab::Input, "Input");
                    ui.selectable_value(&mut self.tab, Tab::Emulation, "Emulation");
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| match self.tab {
                        Tab::General => self.general(ui),
                        Tab::Video => self.video(ui),
                        Tab::Audio => self.audio(ui),
                        Tab::Input => self.input(ui),
                        Tab::Emulation => self.emulation(ui),
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        action = Action::Apply(Box::new(self.draft.clone()));
                        self.status = Some("Applied".to_owned());
                    }
                    if ui.button("Reset to defaults").clicked() {
                        self.reset();
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
                if let Some(status) = self.status.as_deref() {
                    ui.small(status);
                }
            });
        if close {
            open = false;
        }
        self.open = open;
        action
    }
}

/// A directory text field with a folder picker and a clear button.
fn directory_row(ui: &mut egui::Ui, value: &mut Option<String>, hint: &str) {
    let mut text = value.clone().unwrap_or_default();
    if ui
        .add(egui::TextEdit::singleline(&mut text).hint_text(hint))
        .changed()
    {
        *value = (!text.trim().is_empty()).then(|| text.clone());
    }
    if ui.button("Browse…").clicked()
        && let Some(path) = rfd::FileDialog::new().pick_folder()
    {
        *value = Some(path.to_string_lossy().into_owned());
    }
    if ui.button("Clear").clicked() {
        *value = None;
    }
}

/// A log-file text field with a save picker and a clear button.
fn file_row(ui: &mut egui::Ui, value: &mut Option<String>, hint: &str) {
    let mut text = value.clone().unwrap_or_default();
    if ui
        .add(egui::TextEdit::singleline(&mut text).hint_text(hint))
        .changed()
    {
        *value = (!text.trim().is_empty()).then(|| text.clone());
    }
    if ui.button("Browse…").clicked()
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("Log file", &["log", "txt"])
            .set_file_name("core.log")
            .save_file()
    {
        *value = Some(path.to_string_lossy().into_owned());
    }
    if ui.button("Clear").clicked() {
        *value = None;
    }
}

/// A BIOS file text field with a file picker and a clear button.
fn bios_row(ui: &mut egui::Ui, value: &mut Option<String>) {
    let mut text = value.clone().unwrap_or_default();
    if ui
        .add(egui::TextEdit::singleline(&mut text).hint_text("not selected"))
        .changed()
    {
        *value = (!text.trim().is_empty()).then(|| text.clone());
    }
    if ui.button("Browse…").clicked()
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("BIOS", &["bin", "rom", "bios"])
            .add_filter("All files", &["*"])
            .pick_file()
    {
        *value = Some(path.to_string_lossy().into_owned());
    }
    if ui.button("Clear").clicked() {
        *value = None;
    }
}

impl Default for SettingsDialog {
    fn default() -> Self {
        Self::new()
    }
}

/// Smoke check: apply/reset round trip and settings persistence.
pub fn smoke() -> Result<(), String> {
    let mut dialog = SettingsDialog::new();
    let custom = Settings {
        volume: 0.5,
        frameskip: 3,
        shader: Effect::Scanlines,
        rewind_frames: 120,
        save_directory: Some("C:/saves".to_owned()),
        model: Some("CGB".to_owned()),
        ..Settings::default()
    };
    dialog.open(&custom);
    if dialog.draft != custom {
        return Err("the settings draft did not round trip".to_owned());
    }
    dialog.reset();
    if dialog.draft != Settings::default() {
        return Err("settings reset did not restore the defaults".to_owned());
    }
    let path = std::env::temp_dir().join(format!("mgba-ui-settings-{}.ini", std::process::id()));
    custom
        .save_to(&path)
        .map_err(|error| format!("cannot save settings: {error}"))?;
    let loaded = Settings::load_from(&path);
    let _ = std::fs::remove_file(&path);
    if loaded != custom {
        return Err("settings did not survive a save/load round trip".to_owned());
    }
    println!(
        "settings: apply/reset round trip, {} rev / {} shader",
        custom.rewind_frames,
        custom.shader.label()
    );
    Ok(())
}
