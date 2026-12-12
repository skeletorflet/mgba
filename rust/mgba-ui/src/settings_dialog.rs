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
                            Some("CGB"),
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

                ui.label("BIOS file");
                ui.horizontal(|ui| {
                    let mut text = self.draft.bios_path.clone().unwrap_or_default();
                    if ui
                        .add(egui::TextEdit::singleline(&mut text).hint_text("not selected"))
                        .changed()
                    {
                        self.draft.bios_path = (!text.trim().is_empty()).then(|| text.clone());
                    }
                    if ui.button("Browse…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("BIOS", &["bin", "rom"])
                            .add_filter("All files", &["*"])
                            .pick_file()
                    {
                        self.draft.bios_path = Some(path.to_string_lossy().into_owned());
                    }
                    if ui.button("Clear").clicked() {
                        self.draft.bios_path = None;
                    }
                });
                ui.end_row();

                ui.label("Save directory");
                ui.horizontal(|ui| {
                    let mut text = self.draft.save_directory.clone().unwrap_or_default();
                    if ui
                        .add(egui::TextEdit::singleline(&mut text).hint_text("next to each ROM"))
                        .changed()
                    {
                        self.draft.save_directory = (!text.trim().is_empty()).then(|| text.clone());
                    }
                    if ui.button("Browse…").clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_folder()
                    {
                        self.draft.save_directory = Some(path.to_string_lossy().into_owned());
                    }
                    if ui.button("Clear").clicked() {
                        self.draft.save_directory = None;
                    }
                });
                ui.end_row();
            });
        ui.separator();
        ui.checkbox(&mut self.draft.sgb_border, "Compose SGB border");
        ui.checkbox(&mut self.draft.bilinear, "Bilinear filtering");
        ui.checkbox(&mut self.draft.interframe_blend, "Interframe blending");
        ui.checkbox(&mut self.draft.hide_menu, "Hide menu bar (Ctrl+M)");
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
    }

    fn emulation(&mut self, ui: &mut egui::Ui) {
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
                    for speed in [2u32, 4, 8, 16, 0] {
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
