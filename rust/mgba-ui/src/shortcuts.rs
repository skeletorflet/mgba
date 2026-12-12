//! Remappable menu-action shortcuts.
//!
//! The game-input bindings live in [`crate::input`]; this module covers the frontend's own menu
//! commands (pause, quick save, screenshot, …). A chord is stored as text in the settings file
//! (`shortcut.pause=Ctrl+P`), so the editor never depends on a fixed key enumeration. Rebinding
//! refuses a chord another action already uses.

use eframe::egui;

use crate::settings::Settings;

/// One remappable menu action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spec {
    /// Stable identifier used in the settings file and by [`crate::app::App`].
    pub id: &'static str,
    /// Menu label.
    pub label: &'static str,
    /// Default chord text.
    pub default: &'static str,
}

/// Every action the shortcut editor can rebind.
pub const ACTIONS: &[Spec] = &[
    Spec {
        id: "open_rom",
        label: "Open ROM",
        default: "Ctrl+O",
    },
    Spec {
        id: "open_rom_patch",
        label: "Open ROM with patch",
        default: "Ctrl+Shift+O",
    },
    Spec {
        id: "pause",
        label: "Pause / resume",
        default: "Ctrl+P",
    },
    Spec {
        id: "reset",
        label: "Reset",
        default: "Ctrl+R",
    },
    Spec {
        id: "fast_forward",
        label: "Toggle fast-forward",
        default: "Ctrl+Tab",
    },
    Spec {
        id: "quick_save",
        label: "Quick save",
        default: "Ctrl+S",
    },
    Spec {
        id: "quick_load",
        label: "Quick load",
        default: "Ctrl+L",
    },
    Spec {
        id: "save_state",
        label: "Save state…",
        default: "Ctrl+Shift+S",
    },
    Spec {
        id: "load_state",
        label: "Load state…",
        default: "Ctrl+Shift+L",
    },
    Spec {
        id: "undo_state",
        label: "Undo state",
        default: "Ctrl+Alt+Z",
    },
    Spec {
        id: "redo_state",
        label: "Redo state",
        default: "Ctrl+Alt+Y",
    },
    Spec {
        id: "rewind",
        label: "Rewind (hold)",
        default: "Ctrl+Z",
    },
    Spec {
        id: "screenshot",
        label: "Screenshot",
        default: "F12",
    },
    Spec {
        id: "fullscreen",
        label: "Toggle fullscreen",
        default: "Ctrl+F",
    },
    Spec {
        id: "hide_menu",
        label: "Hide menu bar",
        default: "Ctrl+M",
    },
    Spec {
        id: "mute",
        label: "Mute audio",
        default: "Ctrl+U",
    },
    Spec {
        id: "increase_speed",
        label: "Increase fast-forward speed",
        default: "Ctrl+Up",
    },
    Spec {
        id: "decrease_speed",
        label: "Decrease fast-forward speed",
        default: "Ctrl+Down",
    },
];

/// One key combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chord {
    /// The non-modifier key.
    pub key: egui::Key,
    /// Control (or Command on macOS).
    pub ctrl: bool,
    /// Shift.
    pub shift: bool,
    /// Alt / Option.
    pub alt: bool,
}

impl Chord {
    /// The canonical text (`Ctrl+Shift+P`); [`parse`] reads it back.
    #[must_use]
    pub fn text(self) -> String {
        let mut text = String::new();
        if self.ctrl {
            text.push_str("Ctrl+");
        }
        if self.shift {
            text.push_str("Shift+");
        }
        if self.alt {
            text.push_str("Alt+");
        }
        text.push_str(self.key.name());
        text
    }
}

/// The spec for an action id.
#[must_use]
pub fn spec(id: &str) -> Option<&'static Spec> {
    ACTIONS.iter().find(|spec| spec.id == id)
}

/// Parses a chord from its settings-file spelling.
///
/// Modifiers are case-insensitive (`Ctrl`, `Control`, `Shift`, `Alt`, `Option`) and a bare key is
/// accepted. `None` means the text is empty or the key is unknown.
#[must_use]
pub fn parse(text: &str) -> Option<Chord> {
    let mut chord = Chord {
        key: egui::Key::Space,
        ctrl: false,
        shift: false,
        alt: false,
    };
    let mut key = None;
    for part in text
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" | "meta" => chord.ctrl = true,
            "shift" => chord.shift = true,
            "alt" | "option" | "opt" => chord.alt = true,
            _ => key = Some(egui::Key::from_name(part)?),
        }
    }
    chord.key = key?;
    Some(chord)
}

/// The chord a settings object uses for `id`: its stored value, else the default.
///
/// A stored `none` or `off` disables the shortcut.
#[must_use]
pub fn chord(settings: &Settings, id: &str) -> Option<Chord> {
    if let Some(text) = settings.shortcuts.get(id) {
        if matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "none" | "off" | ""
        ) {
            return None;
        }
        if let Some(chord) = parse(text) {
            return Some(chord);
        }
    }
    spec(id).and_then(|spec| parse(spec.default))
}

/// The display text for `id` (including a stored disable or malformed value).
#[must_use]
pub fn text(settings: &Settings, id: &str) -> String {
    if let Some(text) = settings.shortcuts.get(id) {
        if matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "none" | "off" | ""
        ) {
            return "unbound".to_owned();
        }
        return text.clone();
    }
    spec(id).map_or_else(|| "unbound".to_owned(), |spec| spec.default.to_owned())
}

/// The action already using `chord`, ignoring `exclude`.
#[must_use]
pub fn conflict(settings: &Settings, exclude: &str, binding: Chord) -> Option<&'static Spec> {
    ACTIONS
        .iter()
        .find(|spec| spec.id != exclude && chord(settings, spec.id) == Some(binding))
}

/// Stores `value` for `id` in `settings`.
pub fn set(settings: &mut Settings, id: &str, value: &str) {
    settings.shortcuts.insert(id.to_owned(), value.to_owned());
}

/// The key combination pressed in this frame, if exactly one non-modifier key went down.
///
/// Returns `None` while a widget wants keyboard input.
#[must_use]
pub fn capture(ctx: &egui::Context) -> Option<Chord> {
    if ctx.egui_wants_keyboard_input() {
        return None;
    }
    ctx.input(|input| {
        for event in &input.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = event
            {
                if matches!(key, egui::Key::Escape) {
                    continue;
                }
                return Some(chord_from(*key, *modifiers));
            }
        }
        None
    })
}

fn chord_from(key: egui::Key, modifiers: egui::Modifiers) -> Chord {
    Chord {
        key,
        ctrl: modifiers.ctrl || modifiers.command,
        shift: modifiers.shift,
        alt: modifiers.alt,
    }
}

fn matches(chord: Chord, key: egui::Key, modifiers: egui::Modifiers) -> bool {
    chord.key == key
        && chord.ctrl == (modifiers.ctrl || modifiers.command)
        && chord.shift == modifiers.shift
        && chord.alt == modifiers.alt
}

/// The actions whose shortcut was pressed this frame.
///
/// `capturing` suppresses dispatch while a rebound chord is being recorded. Actions bound to the
/// same chord cannot happen through the editor, but a hand-edited file can; both fire.
#[must_use]
pub fn poll(ctx: &egui::Context, settings: &Settings, capturing: bool) -> Vec<&'static str> {
    if capturing || ctx.egui_wants_keyboard_input() {
        return Vec::new();
    }
    let mut pressed = Vec::new();
    ctx.input(|input| {
        for event in &input.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = event
            {
                for spec in ACTIONS {
                    if chord(settings, spec.id)
                        .is_some_and(|chord| matches(chord, *key, *modifiers))
                        && !pressed.contains(&spec.id)
                    {
                        pressed.push(spec.id);
                    }
                }
            }
        }
    });
    pressed
}

/// Whether `id`'s chord is held down, for actions such as rewind.
#[must_use]
pub fn held(ctx: &egui::Context, settings: &Settings, id: &str, capturing: bool) -> bool {
    if capturing || ctx.egui_wants_keyboard_input() {
        return false;
    }
    let Some(chord) = chord(settings, id) else {
        return false;
    };
    ctx.input(|input| {
        let modifiers = input.modifiers;
        let ctrl = modifiers.ctrl || modifiers.command;
        input.key_down(chord.key)
            && chord.ctrl == ctrl
            && chord.shift == modifiers.shift
            && chord.alt == modifiers.alt
    })
}

/// The `Tools > Shortcuts…` window.
#[derive(Default)]
pub struct Editor {
    /// Whether the window is open.
    pub open: bool,
    /// The action waiting for a chord, if any.
    rebind: Option<&'static str>,
    /// Feedback shown under the table.
    message: Option<String>,
}

impl Editor {
    /// Whether a chord is being recorded; the application suppresses global dispatch meanwhile.
    #[must_use]
    pub fn capturing(&self) -> bool {
        self.rebind.is_some()
    }

    /// Draws the window and edits `settings` in place; returns whether anything changed.
    pub fn window(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        if !self.open {
            return false;
        }
        let mut changed = false;
        let mut open = self.open;
        egui::Window::new("Shortcuts")
            .open(&mut open)
            .default_size([560.0, 420.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.label(
                    "Menu-action shortcuts. Game buttons are remapped in Tools > Input remapping….",
                );
                if let Some(id) = self.rebind {
                    let spec = spec(id).map_or(id, |spec| spec.label);
                    ui.colored_label(
                        egui::Color32::from_rgb(0xFF, 0xC0, 0x60),
                        format!("Press a key combination for {spec} (Esc cancels)"),
                    );
                    if let Some(chord) = capture(ctx) {
                        if let Some(other) = conflict(settings, id, chord) {
                            self.message = Some(format!(
                                "{} is already used by {}",
                                chord.text(),
                                other.label
                            ));
                        } else {
                            set(settings, id, &chord.text());
                            self.message = Some(format!("{spec}: {}", chord.text()));
                            self.rebind = None;
                            changed = true;
                        }
                    } else if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                        self.rebind = None;
                        self.message = Some("rebind cancelled".to_owned());
                    }
                }
                egui::Grid::new("shortcut_table")
                    .num_columns(4)
                    .striped(true)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        ui.strong("Action");
                        ui.strong("Shortcut");
                        ui.strong("Change");
                        ui.strong("Reset");
                        ui.end_row();
                        for spec in ACTIONS {
                            ui.label(spec.label);
                            ui.monospace(text(settings, spec.id));
                            let editing = self.rebind == Some(spec.id);
                            if ui
                                .button(if editing { "Press…" } else { "Rebind" })
                                .clicked()
                            {
                                self.rebind = Some(spec.id);
                                self.message = None;
                            }
                            if ui.button("Default").clicked() {
                                set(settings, spec.id, spec.default);
                                if self.rebind == Some(spec.id) {
                                    self.rebind = None;
                                }
                                changed = true;
                            }
                            ui.end_row();
                        }
                    });
                if let Some(message) = self.message.as_deref() {
                    ui.separator();
                    ui.small(message);
                }
            });
        self.open = open;
        changed
    }
}

/// Smoke check: chord parsing, persistence, conflict detection and unbound values.
pub fn smoke() -> Result<(), String> {
    for spec in ACTIONS {
        let chord = parse(spec.default)
            .ok_or_else(|| format!("the default chord {:?} does not parse", spec.default))?;
        if parse(&chord.text()) != Some(chord) {
            return Err(format!("the chord {:?} does not round trip", spec.default));
        }
    }
    let mut settings = Settings::default();
    let pause = chord(&settings, "pause").ok_or_else(|| "pause has no default".to_owned())?;
    if conflict(&settings, "reset", pause).map(|spec| spec.id) != Some("pause") {
        return Err("conflict detection did not find the pause binding".to_owned());
    }
    set(&mut settings, "reset", &pause.text());
    let reloaded = Settings::parse(&settings.to_ini());
    if chord(&reloaded, "reset") != Some(pause) {
        return Err("a rebound shortcut did not survive the settings file".to_owned());
    }
    set(&mut settings, "reset", "none");
    if chord(&settings, "reset").is_some() {
        return Err("an unbound shortcut still resolves".to_owned());
    }
    println!(
        "shortcuts: {} actions, chord round trip, conflict detection and persistence ok",
        ACTIONS.len()
    );
    Ok(())
}
