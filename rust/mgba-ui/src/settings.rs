//! The small persistent settings file.
//!
//! mGBA's Qt frontend stores the window scale, volume and frameskip in the core configuration
//! (`mCoreConfig`). The GUI crate here only has the core configuration of whichever cartridge is
//! loaded, so the handful of frontend-only values live in their own INI file next to the user's
//! application data. The format is deliberately flat so it survives hand-editing:
//!
//! ```ini
//! [ui]
//! scale=3
//! mute=0
//! volume=1
//! frameskip=0
//! model=CGB
//! sgbBorder=0
//! rewindFrames=600
//! ```
//!
//! Load is total: a missing or malformed file yields the defaults, unknown keys are ignored, and
//! out-of-range values are clamped rather than rejected.

use std::path::{Path, PathBuf};

/// The frontend values mGBA keeps across runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Window scale, in framebuffer pixels per screen pixel; `None` picks the per-platform
    /// default (3 for GBA, 4 for Game Boy).
    pub scale: Option<usize>,
    /// Whether audio output is muted.
    pub mute: bool,
    /// Linear volume scale (`0.0..=2.0`, `1.0` is unity gain).
    pub volume: f32,
    /// Frames to skip between presented frames (`0` presents every frame).
    pub frameskip: u32,
    /// Forced Game Boy model (`DMG`, `MGB`, `SGB`, `CGB` or `AGB`); `None` auto-detects.
    pub model: Option<String>,
    /// Whether to compose the SGB border on Super Game Boy cartridges.
    pub sgb_border: bool,
    /// Frames of rewind history kept in memory (`0` disables rewind).
    pub rewind_frames: u32,
}

/// Most rewind history the settings accept; 1200 frames is 20 seconds and, for a Game Boy
/// Advance state, roughly half a gigabyte.
pub const MAX_REWIND_FRAMES: u32 = 1200;

impl Default for Settings {
    fn default() -> Self {
        Self {
            scale: None,
            mute: false,
            volume: 1.0,
            frameskip: 0,
            model: None,
            sgb_border: false,
            rewind_frames: 600,
        }
    }
}

impl Settings {
    /// The settings file path: `$MGBA_UI_CONFIG_DIR`, else the per-user application data
    /// directory (`%APPDATA%\mgba-ui` on Windows, `$XDG_CONFIG_HOME/mgba-ui` elsewhere).
    #[must_use]
    pub fn path() -> PathBuf {
        config_dir().join("mgba-ui.ini")
    }

    /// Reads the settings from [`Settings::path`], falling back to the defaults.
    #[must_use]
    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    /// Reads settings from `path`; a missing or unreadable file yields the defaults.
    #[must_use]
    pub fn load_from(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        Self::parse(&String::from_utf8_lossy(&bytes))
    }

    /// Parses the INI text.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "scale" => {
                    if let Ok(scale) = value.parse::<usize>()
                        && scale >= 1
                    {
                        settings.scale = Some(scale.min(16));
                    }
                }
                "mute" => settings.mute = truthy(value),
                "volume" => {
                    if let Ok(volume) = value.parse::<f32>()
                        && volume.is_finite()
                    {
                        settings.volume = volume.clamp(0.0, 2.0);
                    }
                }
                "frameskip" => {
                    if let Ok(frameskip) = value.parse::<u32>() {
                        settings.frameskip = frameskip.min(10);
                    }
                }
                "model" => settings.model = normalise_model(value),
                "sgbBorder" => settings.sgb_border = truthy(value),
                "rewindFrames" => {
                    if let Ok(frames) = value.parse::<u32>() {
                        settings.rewind_frames = frames.min(MAX_REWIND_FRAMES);
                    }
                }
                _ => {}
            }
        }
        settings
    }

    /// The INI text for these settings (round-trips through [`Settings::parse`]).
    #[must_use]
    pub fn to_ini(&self) -> String {
        let mut text = String::from("[ui]\n");
        if let Some(scale) = self.scale {
            text.push_str(&format!("scale={scale}\n"));
        }
        text.push_str(&format!("mute={}\n", u8::from(self.mute)));
        text.push_str(&format!("volume={}\n", self.volume));
        text.push_str(&format!("frameskip={}\n", self.frameskip));
        text.push_str(&format!("model={}\n", self.model.as_deref().unwrap_or("")));
        text.push_str(&format!("sgbBorder={}\n", u8::from(self.sgb_border)));
        text.push_str(&format!("rewindFrames={}\n", self.rewind_frames));
        text
    }

    /// Writes these settings to `path`, creating its directory if needed.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        std::fs::write(path, self.to_ini())
            .map_err(|error| format!("cannot write {}: {error}", path.display()))
    }
}

/// The directory holding the settings file.
fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("MGBA_UI_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("APPDATA") {
            return PathBuf::from(base).join("mgba-ui");
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(base) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(base).join("mgba-ui");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config/mgba-ui");
        }
    }
    PathBuf::from(".mgba-ui")
}

/// Recognises the on/off spellings an INI editor might produce.
fn truthy(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Uppercases a model name and rejects anything the cores do not accept.
fn normalise_model(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_uppercase();
    match value.as_str() {
        "DMG" | "MGB" | "SGB" | "CGB" | "AGB" => Some(value),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_ini() {
        let settings = Settings {
            scale: Some(3),
            mute: true,
            volume: 0.75,
            frameskip: 2,
            model: Some("CGB".to_owned()),
            sgb_border: true,
            rewind_frames: 300,
        };
        assert_eq!(Settings::parse(&settings.to_ini()), settings);
    }

    #[test]
    fn malformed_values_fall_back_to_defaults() {
        let settings = Settings::parse(
            "[ui]\nscale=0\nvolume=NaN\nframeskip=99\nmodel=GC\nrewindFrames=9999\n",
        );
        assert_eq!(settings.scale, None);
        assert_eq!(settings.volume, 1.0);
        assert_eq!(settings.frameskip, 10);
        assert_eq!(settings.model, None);
        assert_eq!(settings.rewind_frames, MAX_REWIND_FRAMES);
    }
}
