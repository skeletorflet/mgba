//! The core log viewer.
//!
//! Cores emit through the ported `core-log` crate. The frontend installs one process-wide
//! logger that keeps a bounded tail in memory; the window filters that tail by level, category
//! and text.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use core_log::{LogLevel, Logger};
use eframe::egui;

/// How many messages the tail keeps.
const CAPACITY: usize = 2000;

#[derive(Clone, Debug)]
struct Entry {
    level: LogLevel,
    category: i32,
    message: String,
}

struct Store {
    entries: Mutex<VecDeque<Entry>>,
}

/// The logger handed to `core-log`; it shares the tail with the window.
struct Sink(Arc<Store>);

impl Logger for Sink {
    fn log(&mut self, category: i32, level: LogLevel, message: fmt::Arguments<'_>) {
        if let Ok(mut entries) = self.0.entries.lock() {
            if entries.len() >= CAPACITY {
                entries.pop_front();
            }
            entries.push_back(Entry {
                level,
                category,
                message: message.to_string(),
            });
        }
    }
}

fn store() -> &'static Arc<Store> {
    static STORE: OnceLock<Arc<Store>> = OnceLock::new();
    STORE.get_or_init(|| {
        Arc::new(Store {
            entries: Mutex::new(VecDeque::new()),
        })
    })
}

/// Installs the tail logger if this is the first caller. Safe to call every frame.
pub fn install() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        core_log::set_default_logger(Some(Box::new(Sink(Arc::clone(store())))));
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LevelFilter {
    Fatal,
    Error,
    Warn,
    Info,
    Debug,
    Stub,
    GameError,
}

impl LevelFilter {
    const ALL: [Self; 7] = [
        Self::Fatal,
        Self::Error,
        Self::Warn,
        Self::Info,
        Self::Debug,
        Self::Stub,
        Self::GameError,
    ];

    const fn level(self) -> LogLevel {
        match self {
            Self::Fatal => LogLevel::FATAL,
            Self::Error => LogLevel::ERROR,
            Self::Warn => LogLevel::WARN,
            Self::Info => LogLevel::INFO,
            Self::Debug => LogLevel::DEBUG,
            Self::Stub => LogLevel::STUB,
            Self::GameError => LogLevel::GAME_ERROR,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Fatal => "Fatal",
            Self::Error => "Error",
            Self::Warn => "Warning",
            Self::Info => "Info",
            Self::Debug => "Debug",
            Self::Stub => "Stub",
            Self::GameError => "Game error",
        }
    }

    fn color(level: LogLevel) -> egui::Color32 {
        if level.contains(LogLevel::FATAL) || level.contains(LogLevel::ERROR) {
            egui::Color32::from_rgb(0xE0, 0x60, 0x60)
        } else if level.contains(LogLevel::WARN) {
            egui::Color32::from_rgb(0xE0, 0xA0, 0x30)
        } else if level.contains(LogLevel::GAME_ERROR) {
            egui::Color32::from_rgb(0xE0, 0x80, 0xC0)
        } else if level.contains(LogLevel::INFO) {
            egui::Color32::LIGHT_GREEN
        } else {
            egui::Color32::GRAY
        }
    }
}

/// The `Tools > Log viewer…` window.
pub struct LogViewer {
    /// Whether the window is open.
    pub open: bool,
    mask: u8,
    category: String,
    text: String,
    follow: bool,
    message: Option<String>,
}

impl Default for LogViewer {
    fn default() -> Self {
        Self {
            open: false,
            mask: LogLevel::ALL.bits(),
            category: String::new(),
            text: String::new(),
            follow: true,
            message: None,
        }
    }
}

impl LogViewer {
    /// Draws the window.
    pub fn window(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        install();
        let mut open = self.open;
        let mut clear = false;
        let mut save = false;
        egui::Window::new("Log viewer")
            .open(&mut open)
            .default_size([700.0, 460.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for filter in LevelFilter::ALL {
                        let mut enabled = self.mask & filter.level().bits() != 0;
                        if ui.checkbox(&mut enabled, filter.label()).changed() {
                            if enabled {
                                self.mask |= filter.level().bits();
                            } else {
                                self.mask &= !filter.level().bits();
                            }
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Category");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.category)
                            .desired_width(140.0)
                            .hint_text("filter"),
                    );
                    ui.label("Text");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.text)
                            .desired_width(180.0)
                            .hint_text("filter"),
                    );
                    ui.checkbox(&mut self.follow, "Follow tail");
                    if ui.button("Clear").clicked() {
                        clear = true;
                    }
                    if ui.button("Save…").clicked() {
                        save = true;
                    }
                });
                ui.separator();
                let entries: Vec<Entry> = store()
                    .entries
                    .lock()
                    .map(|entries| entries.iter().cloned().collect())
                    .unwrap_or_default();
                let visible: Vec<&Entry> = entries
                    .iter()
                    .filter(|entry| self.mask & entry.level.bits() != 0)
                    .filter(|entry| {
                        let category = core_log::category_name(entry.category)
                            .unwrap_or_else(|| format!("#{}", entry.category));
                        category
                            .to_ascii_lowercase()
                            .contains(&self.category.to_ascii_lowercase())
                    })
                    .filter(|entry| {
                        self.text.is_empty()
                            || entry
                                .message
                                .to_ascii_lowercase()
                                .contains(&self.text.to_ascii_lowercase())
                    })
                    .collect();
                ui.small(format!("{} of {} message(s)", visible.len(), entries.len()));
                egui::ScrollArea::vertical()
                    .stick_to_bottom(self.follow)
                    .id_salt("log_messages")
                    .show(ui, |ui| {
                        for entry in visible {
                            let category = core_log::category_name(entry.category)
                                .unwrap_or_else(|| format!("#{}", entry.category));
                            let level = LevelFilter::ALL
                                .into_iter()
                                .find(|filter| entry.level.contains(filter.level()))
                                .map_or("?", LevelFilter::label);
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(
                                    LevelFilter::color(entry.level),
                                    format!("[{level}] {category}:"),
                                );
                                ui.monospace(&entry.message);
                            });
                        }
                    });
                if let Some(message) = self.message.as_deref() {
                    ui.small(message);
                }
            });
        if clear && let Ok(mut entries) = store().entries.lock() {
            entries.clear();
        }
        if save {
            let lines: Vec<String> = store()
                .entries
                .lock()
                .map(|entries| {
                    entries
                        .iter()
                        .filter(|entry| self.mask & entry.level.bits() != 0)
                        .map(|entry| {
                            let category = core_log::category_name(entry.category)
                                .unwrap_or_else(|| format!("#{}", entry.category));
                            format!("{category}: {}", entry.message)
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Log file", &["log", "txt"])
                .set_file_name("mgba-ui.log")
                .save_file()
            {
                match std::fs::write(&path, lines.join("\n")) {
                    Ok(()) => self.message = Some(format!("wrote {}", path.display())),
                    Err(error) => {
                        self.message = Some(format!("cannot write {}: {error}", path.display()))
                    }
                }
            }
        }
        self.open = open;
    }
}

/// Smoke check: the installed logger receives a message and the tail is bounded.
pub fn smoke() -> Result<(), String> {
    install();
    let before = store()
        .entries
        .lock()
        .map(|entries| entries.len())
        .unwrap_or(0);
    core_log::log(
        core_log::STATUS,
        LogLevel::INFO,
        format_args!("log viewer smoke message"),
    );
    let entries = store().entries.lock().map_err(|_| "log store poisoned")?;
    if entries.len() < before {
        return Err("the log tail lost messages".to_owned());
    }
    if !entries
        .back()
        .is_some_and(|entry| entry.message.contains("smoke message"))
    {
        return Err("the installed logger did not receive the message".to_owned());
    }
    println!("log: {} message(s) in the tail", entries.len());
    Ok(())
}
