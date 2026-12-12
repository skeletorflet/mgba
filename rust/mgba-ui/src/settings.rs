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
//! shader=scanlines
//! shaderIntensity=70
//! gbaRenderer=opengl
//! bios=C:\bios\gba_bios.bin
//! keyboard=0:23,1:24,2:2,3:3,4:7,5:6,6:5,7:4,8:18,9:0
//! controller=0:0,1:1,2:6,3:4,4:14,5:13,6:11,7:12,8:9,9:10
//! bilinear=0
//! hideMenu=0
//! interframeBlend=0
//! pauseOnFocusLoss=0
//! lastStateSlot=1
//! recent=C:\games\one.gba|C:\games\two.gb
//! videoLayersGba=0,2
//! audioChannelsGb=3
//! autofire=1
//! autofirePeriod=2
//! pauseOnMenuOpen=0
//! autorunScript=C:\scripts\boot.lua
//! windowSize=1280x960
//! windowPosition=120,80
//! libraryRoot=C:\games
//! libraryGrid=0
//! gifScale=2
//! gifFps=10
//! stateHistory=8
//! memoryRefresh=0
//! memoryRefreshFrames=60
//! ```
//!
//! The binding lines are `slot:key` pairs for the game input map, stored in the order the
//! remap window writes them; an empty list means the SDL 2 defaults.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::effects::Effect;

/// One remapped input slot: the game action index and its binding.
pub type Binding = (i32, i32);

/// The video renderer used for Game Boy Advance cartridges (`Video > Renderer`).
///
/// Game Boy and Game Boy Color always run the software rasterizer; this only selects between
/// the ported software and OpenGL GBA renderers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GbaRenderer {
    /// The ported software rasterizer (`gba-software-renderer`).
    #[default]
    Software,
    /// The ported OpenGL renderer (`gba-gl-renderer`), presented through a readback.
    OpenGl,
}

impl GbaRenderer {
    /// Parses the INI spelling.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "software" | "sw" => Some(Self::Software),
            "opengl" | "gl" => Some(Self::OpenGl),
            _ => None,
        }
    }

    /// The INI spelling.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::OpenGl => "opengl",
        }
    }

    /// The menu label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Software => "Software",
            Self::OpenGl => "OpenGL",
        }
    }
}

/// The per-cartridge overrides edited in `Tools > Overrides…`.
///
/// Keys are the override database keys mGBA uses: `gba:AGFE` for a Game Boy Advance game code
/// and `gb:1A2B3C4D` for the CRC32 of a Game Boy cartridge header. Every field is optional; a
/// missing field leaves the shipped override (or the core default) alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RomOverride {
    /// `savetype` spelling (`SRAM`, `FLASH1M`, `EEPROM`, …); `None` keeps the shipped value.
    pub save_type: Option<String>,
    /// `hardware` bit mask (`HW_*`); `None` keeps the shipped value.
    pub hardware: Option<u32>,
    /// Idle loop address; `None` keeps the shipped value.
    pub idle_loop: Option<u32>,
    /// Whether to enable the VBA GPIO compatibility bug.
    pub vba_bug: bool,
    /// Forced Game Boy model.
    pub model: Option<String>,
    /// Forced memory bank controller id.
    pub mbc: Option<i32>,
    /// Boot ROM image used for this cartridge, overriding the global BIOS path.
    pub bios: Option<String>,
}

impl RomOverride {
    /// Whether nothing is overridden.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.save_type.is_none()
            && self.hardware.is_none()
            && self.idle_loop.is_none()
            && !self.vba_bug
            && self.model.is_none()
            && self.mbc.is_none()
            && self.bios.is_none()
    }
}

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
    /// CPU post-processing mode for the framebuffer (`View > Shader`).
    pub shader: Effect,
    /// Effect strength in percent (`0..=100`); 70 is the mGBA-style default.
    pub shader_intensity: u8,
    /// Game Boy Advance video renderer (`Video > Renderer`).
    pub gba_renderer: GbaRenderer,
    /// Boot ROM image for the current platform, persisted between runs.
    pub bios_path: Option<String>,
    /// Game-action keyboard bindings (`slot:key` pairs); empty keeps the SDL defaults.
    pub keyboard_bindings: Vec<Binding>,
    /// Game-action controller bindings (`slot:button` pairs); empty keeps the SDL defaults.
    pub controller_bindings: Vec<Binding>,
    /// Fast-forward multiplier (`0` = unthrottled, otherwise `2..=64`).
    pub fast_forward_speed: u32,
    /// Whether audio is muted while fast-forwarding.
    pub fast_forward_mute: bool,
    /// Whether the framebuffer texture uses bilinear filtering (`View > Bilinear filtering`).
    pub bilinear: bool,
    /// Whether the menu bar is hidden (`View > Hide menu bar`, Ctrl+M).
    pub hide_menu: bool,
    /// Whether each presented frame is blended with the previous one.
    pub interframe_blend: bool,
    /// Whether losing focus or minimizing the window pauses the machine.
    pub pause_on_focus_loss: bool,
    /// The state slot the quick save/load actions use.
    pub last_state_slot: u8,
    /// Most recently opened cartridges, newest first (`File > Recent`).
    pub recent_roms: Vec<String>,
    /// Disabled Game Boy Advance video layer ids.
    pub video_layers_gba: Vec<u32>,
    /// Disabled Game Boy video layer ids.
    pub video_layers_gb: Vec<u32>,
    /// Disabled Game Boy Advance audio channel ids.
    pub audio_channels_gba: Vec<u32>,
    /// Disabled Game Boy audio channel ids.
    pub audio_channels_gb: Vec<u32>,
    /// Directory `.sav` files are written to; `None` keeps them next to the ROM.
    pub save_directory: Option<String>,
    /// Autofire mask: bit `n` pulses key slot `n` (`Tools > Autofire`).
    pub autofire: u32,
    /// Autofire half-period in frames, the Qt `autofireThreshold`.
    pub autofire_period: u32,
    /// Whether a menu, popup or tool dialog pauses the machine while it is open.
    pub pause_on_menu_open: bool,
    /// Lua script executed whenever a cartridge is installed (`Tools > Scripting console`).
    pub autorun_script: Option<String>,
    /// Last inner window size in points, restored on launch.
    pub window_size: Option<(f32, f32)>,
    /// Last window position in monitor points, restored on launch.
    pub window_position: Option<(f32, f32)>,
    /// Per-cartridge overrides, keyed by the override database key.
    pub overrides: BTreeMap<String, RomOverride>,
    /// Directory last scanned by the ROM library.
    pub library_root: Option<String>,
    /// Whether the ROM library uses the grid layout.
    pub library_grid: bool,
    /// GIF export scale (`1..=4`).
    pub gif_scale: u32,
    /// GIF export frame rate (`5..=30`).
    pub gif_fps: u32,
    /// Number of in-memory save states kept for undo/redo (`1..=32`).
    pub state_history: u32,
    /// Whether memory searches rerun automatically.
    pub memory_refresh: bool,
    /// Frames between automatic memory searches.
    pub memory_refresh_frames: u32,
}

/// How many cartridges the recent list keeps (`ConfigController::MRU_LIST_SIZE`).
pub const MAX_RECENT: usize = 10;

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
            shader: Effect::None,
            shader_intensity: 70,
            gba_renderer: GbaRenderer::Software,
            bios_path: None,
            keyboard_bindings: Vec::new(),
            controller_bindings: Vec::new(),
            fast_forward_speed: 0,
            fast_forward_mute: true,
            bilinear: false,
            hide_menu: false,
            interframe_blend: false,
            pause_on_focus_loss: false,
            last_state_slot: 1,
            recent_roms: Vec::new(),
            video_layers_gba: Vec::new(),
            video_layers_gb: Vec::new(),
            audio_channels_gba: Vec::new(),
            audio_channels_gb: Vec::new(),
            save_directory: None,
            autofire: 0,
            autofire_period: 1,
            pause_on_menu_open: false,
            autorun_script: None,
            window_size: None,
            window_position: None,
            overrides: BTreeMap::new(),
            library_root: None,
            library_grid: false,
            gif_scale: 2,
            gif_fps: 10,
            state_history: crate::state_history::DEFAULT_DEPTH,
            memory_refresh: false,
            memory_refresh_frames: 60,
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
                "shader" => {
                    if let Some(effect) = Effect::parse(value) {
                        settings.shader = effect;
                    }
                }
                "shaderIntensity" => {
                    if let Ok(intensity) = value.parse::<u8>() {
                        settings.shader_intensity = intensity.min(100);
                    }
                }
                "gbaRenderer" => {
                    if let Some(renderer) = GbaRenderer::parse(value) {
                        settings.gba_renderer = renderer;
                    }
                }
                "bios" => {
                    let value = value.trim();
                    settings.bios_path = (!value.is_empty()).then(|| value.to_owned());
                }
                "keyboard" => settings.keyboard_bindings = parse_bindings(value),
                "controller" => settings.controller_bindings = parse_bindings(value),
                "fastForwardSpeed" => {
                    if let Ok(speed) = value.parse::<u32>() {
                        settings.fast_forward_speed = speed.min(64);
                    }
                }
                "fastForwardMute" => settings.fast_forward_mute = truthy(value),
                "bilinear" => settings.bilinear = truthy(value),
                "hideMenu" => settings.hide_menu = truthy(value),
                "interframeBlend" => settings.interframe_blend = truthy(value),
                "pauseOnFocusLoss" => settings.pause_on_focus_loss = truthy(value),
                "lastStateSlot" => {
                    if let Ok(slot) = value.parse::<u8>() {
                        settings.last_state_slot = slot.min(9);
                    }
                }
                "recent" => {
                    settings.recent_roms = parse_paths(value);
                }
                "videoLayersGba" => settings.video_layers_gba = parse_ids(value),
                "videoLayersGb" => settings.video_layers_gb = parse_ids(value),
                "audioChannelsGba" => settings.audio_channels_gba = parse_ids(value),
                "audioChannelsGb" => settings.audio_channels_gb = parse_ids(value),
                "saveDirectory" => {
                    let value = value.trim();
                    settings.save_directory = (!value.is_empty()).then(|| value.to_owned());
                }
                "autofire" => {
                    if let Ok(mask) = value.parse::<u32>() {
                        settings.autofire = mask & 0x3FF;
                    }
                }
                "autofirePeriod" => {
                    if let Ok(period) = value.parse::<u32>() {
                        settings.autofire_period = period.clamp(1, 60);
                    }
                }
                "pauseOnMenuOpen" => settings.pause_on_menu_open = truthy(value),
                "autorunScript" => {
                    let value = value.trim();
                    settings.autorun_script = (!value.is_empty()).then(|| value.to_owned());
                }
                "windowSize" => settings.window_size = parse_size(value),
                "windowPosition" => settings.window_position = parse_position(value),
                "libraryRoot" => {
                    let value = value.trim();
                    settings.library_root = (!value.is_empty()).then(|| value.to_owned());
                }
                "libraryGrid" => settings.library_grid = truthy(value),
                "gifScale" => {
                    if let Ok(scale) = value.parse::<u32>() {
                        settings.gif_scale = scale.clamp(1, 4);
                    }
                }
                "gifFps" => {
                    if let Ok(fps) = value.parse::<u32>() {
                        settings.gif_fps = fps.clamp(5, 30);
                    }
                }
                "stateHistory" => {
                    if let Ok(depth) = value.parse::<u32>() {
                        settings.state_history = depth.clamp(1, crate::state_history::MAX_DEPTH);
                    }
                }
                "memoryRefresh" => settings.memory_refresh = truthy(value),
                "memoryRefreshFrames" => {
                    if let Ok(frames) = value.parse::<u32>() {
                        settings.memory_refresh_frames = frames.clamp(1, 600);
                    }
                }
                key if key.starts_with("override.") => {
                    let Some((cartridge, field)) = key["override.".len()..].rsplit_once('.') else {
                        continue;
                    };
                    let entry = settings.overrides.entry(cartridge.to_owned()).or_default();
                    match field {
                        "savetype" => {
                            let value = value.trim().to_ascii_uppercase();
                            entry.save_type =
                                (!value.is_empty() && value != "AUTO").then_some(value);
                        }
                        "hardware" => {
                            entry.hardware = parse_unsigned(value).map(|bits| bits as u32)
                        }
                        "idleLoop" => {
                            entry.idle_loop = parse_unsigned(value).map(|bits| bits as u32)
                        }
                        "vbaBug" => entry.vba_bug = truthy(value),
                        "model" => entry.model = normalise_override_model(value),
                        "mbc" => entry.mbc = value.trim().parse().ok(),
                        "bios" => {
                            let value = value.trim();
                            entry.bios = (!value.is_empty()).then(|| value.to_owned());
                        }
                        _ => {}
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
        text.push_str(&format!("shader={}\n", self.shader.key()));
        text.push_str(&format!("shaderIntensity={}\n", self.shader_intensity));
        text.push_str(&format!("gbaRenderer={}\n", self.gba_renderer.key()));
        text.push_str(&format!("fastForwardSpeed={}\n", self.fast_forward_speed));
        text.push_str(&format!(
            "fastForwardMute={}\n",
            u8::from(self.fast_forward_mute)
        ));
        text.push_str(&format!("bilinear={}\n", u8::from(self.bilinear)));
        text.push_str(&format!("hideMenu={}\n", u8::from(self.hide_menu)));
        text.push_str(&format!(
            "interframeBlend={}\n",
            u8::from(self.interframe_blend)
        ));
        text.push_str(&format!(
            "pauseOnFocusLoss={}\n",
            u8::from(self.pause_on_focus_loss)
        ));
        text.push_str(&format!("lastStateSlot={}\n", self.last_state_slot));
        if !self.recent_roms.is_empty() {
            text.push_str(&format!("recent={}\n", self.recent_roms.join("|")));
        }
        for (key, ids) in [
            ("videoLayersGba", &self.video_layers_gba),
            ("videoLayersGb", &self.video_layers_gb),
            ("audioChannelsGba", &self.audio_channels_gba),
            ("audioChannelsGb", &self.audio_channels_gb),
        ] {
            if !ids.is_empty() {
                text.push_str(&format!("{key}={}\n", format_ids(ids)));
            }
        }
        if let Some(bios) = self.bios_path.as_deref() {
            text.push_str(&format!("bios={bios}\n"));
        }
        if let Some(directory) = self.save_directory.as_deref() {
            text.push_str(&format!("saveDirectory={directory}\n"));
        }
        text.push_str(&format!("autofire={}\n", self.autofire));
        text.push_str(&format!("autofirePeriod={}\n", self.autofire_period));
        text.push_str(&format!(
            "pauseOnMenuOpen={}\n",
            u8::from(self.pause_on_menu_open)
        ));
        if let Some(script) = self.autorun_script.as_deref() {
            text.push_str(&format!("autorunScript={script}\n"));
        }
        if let Some((width, height)) = self.window_size {
            text.push_str(&format!("windowSize={width}x{height}\n"));
        }
        if let Some((x, y)) = self.window_position {
            text.push_str(&format!("windowPosition={x},{y}\n"));
        }
        if let Some(root) = self.library_root.as_deref() {
            text.push_str(&format!("libraryRoot={root}\n"));
        }
        text.push_str(&format!("libraryGrid={}\n", u8::from(self.library_grid)));
        text.push_str(&format!("gifScale={}\n", self.gif_scale));
        text.push_str(&format!("gifFps={}\n", self.gif_fps));
        text.push_str(&format!("stateHistory={}\n", self.state_history));
        text.push_str(&format!(
            "memoryRefresh={}\n",
            u8::from(self.memory_refresh)
        ));
        text.push_str(&format!(
            "memoryRefreshFrames={}\n",
            self.memory_refresh_frames
        ));
        for (cartridge, entry) in &self.overrides {
            if let Some(save_type) = entry.save_type.as_deref() {
                text.push_str(&format!("override.{cartridge}.savetype={save_type}\n"));
            }
            if let Some(hardware) = entry.hardware {
                text.push_str(&format!("override.{cartridge}.hardware={hardware}\n"));
            }
            if let Some(idle_loop) = entry.idle_loop {
                text.push_str(&format!("override.{cartridge}.idleLoop={idle_loop}\n"));
            }
            if entry.vba_bug {
                text.push_str(&format!("override.{cartridge}.vbaBug=1\n"));
            }
            if let Some(model) = entry.model.as_deref() {
                text.push_str(&format!("override.{cartridge}.model={model}\n"));
            }
            if let Some(mbc) = entry.mbc {
                text.push_str(&format!("override.{cartridge}.mbc={mbc}\n"));
            }
            if let Some(bios) = entry.bios.as_deref() {
                text.push_str(&format!("override.{cartridge}.bios={bios}\n"));
            }
        }
        if !self.keyboard_bindings.is_empty() {
            text.push_str(&format!(
                "keyboard={}\n",
                format_bindings(&self.keyboard_bindings)
            ));
        }
        if !self.controller_bindings.is_empty() {
            text.push_str(&format!(
                "controller={}\n",
                format_bindings(&self.controller_bindings)
            ));
        }
        text
    }

    /// The override for `cartridge`, when one was saved.
    #[must_use]
    pub fn rom_override(&self, cartridge: &str) -> Option<&RomOverride> {
        self.overrides.get(cartridge)
    }

    /// The override for `cartridge`, creating an empty one.
    pub fn rom_override_mut(&mut self, cartridge: &str) -> &mut RomOverride {
        self.overrides.entry(cartridge.to_owned()).or_default()
    }

    /// Removes the override for `cartridge`.
    pub fn clear_rom_override(&mut self, cartridge: &str) {
        self.overrides.remove(cartridge);
    }

    /// The per-cartridge BIOS path, falling back to the global one.
    #[must_use]
    pub fn bios_for(&self, cartridge: Option<&str>) -> Option<&str> {
        cartridge
            .and_then(|cartridge| self.overrides.get(cartridge))
            .and_then(|entry| entry.bios.as_deref())
            .or(self.bios_path.as_deref())
    }

    /// Records `path` as the newest cartridge in [`Settings::recent_roms`].
    ///
    /// Duplicates move to the front and the list is capped at [`MAX_RECENT`].
    pub fn remember_rom(&mut self, path: &str) {
        let path = path.trim();
        if path.is_empty() {
            return;
        }
        self.recent_roms.retain(|recent| recent != path);
        self.recent_roms.insert(0, path.to_owned());
        self.recent_roms.truncate(MAX_RECENT);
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

/// The directory holding the settings file and the ROM library database.
#[must_use]
pub fn config_dir() -> PathBuf {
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

/// Uppercases a model name, accepting the Game Boy override spellings.
fn normalise_override_model(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_uppercase();
    match value.as_str() {
        "DMG" | "MGB" | "SGB" | "SGB2" | "CGB" | "SCGB" | "AGB" => Some(value),
        _ => None,
    }
}

/// Parses a decimal or `0x`-prefixed unsigned integer.
fn parse_unsigned(value: &str) -> Option<u64> {
    let value = value.trim();
    let (digits, radix) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .map_or((value, 10), |digits| (digits, 16));
    u64::from_str_radix(digits, radix).ok()
}

/// Parses a `WIDTHxHEIGHT` window size in points.
fn parse_size(value: &str) -> Option<(f32, f32)> {
    let value = value.trim().to_ascii_lowercase();
    let (width, height) = value.split_once('x')?;
    let width: f32 = width.trim().parse().ok()?;
    let height: f32 = height.trim().parse().ok()?;
    (width.is_finite() && height.is_finite() && width >= 1.0 && height >= 1.0)
        .then_some((width, height))
}

/// Parses an `X,Y` window position in points.
fn parse_position(value: &str) -> Option<(f32, f32)> {
    let (x, y) = value.trim().split_once(',')?;
    let x: f32 = x.trim().parse().ok()?;
    let y: f32 = y.trim().parse().ok()?;
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

/// Parses a `|`-separated list of cartridge paths, dropping empty entries.
fn parse_paths(value: &str) -> Vec<String> {
    value
        .split('|')
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .take(MAX_RECENT)
        .map(str::to_owned)
        .collect()
}

/// Parses a comma-separated id list, dropping duplicates and malformed entries.
fn parse_ids(value: &str) -> Vec<u32> {
    let mut ids: Vec<u32> = value
        .split(',')
        .filter_map(|id| id.trim().parse().ok())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Formats an id list the way [`parse_ids`] reads it.
fn format_ids(ids: &[u32]) -> String {
    ids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

/// Parses a `slot:key,slot:key` binding list, dropping malformed pairs.
fn parse_bindings(value: &str) -> Vec<Binding> {
    value
        .split(',')
        .filter_map(|pair| {
            let (slot, key) = pair.trim().split_once(':')?;
            Some((slot.trim().parse().ok()?, key.trim().parse().ok()?))
        })
        .collect()
}

/// Formats a binding list the way [`parse_bindings`] reads it.
fn format_bindings(bindings: &[Binding]) -> String {
    bindings
        .iter()
        .map(|(slot, key)| format!("{slot}:{key}"))
        .collect::<Vec<_>>()
        .join(",")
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
            shader: Effect::LcdGrid,
            shader_intensity: 55,
            gba_renderer: GbaRenderer::OpenGl,
            bios_path: Some("C:/bios/gb_bios.bin".to_owned()),
            keyboard_bindings: vec![(0, 23), (1, 24)],
            controller_bindings: vec![(0, 0), (1, 1)],
            fast_forward_speed: 8,
            fast_forward_mute: false,
            bilinear: true,
            hide_menu: true,
            interframe_blend: true,
            pause_on_focus_loss: true,
            last_state_slot: 7,
            recent_roms: vec!["C:/games/one.gba".to_owned(), "C:/games/two.gb".to_owned()],
            video_layers_gba: vec![0, 2],
            video_layers_gb: vec![1],
            audio_channels_gba: vec![3],
            audio_channels_gb: vec![0],
            save_directory: Some("C:/saves".to_owned()),
            autofire: 0b1010_0101,
            autofire_period: 4,
            pause_on_menu_open: true,
            autorun_script: Some("C:/scripts/boot.lua".to_owned()),
            window_size: Some((1280.0, 960.5)),
            window_position: Some((-40.0, 120.0)),
            overrides: BTreeMap::from([(
                "gba:AGFE".to_owned(),
                RomOverride {
                    save_type: Some("FLASH1M".to_owned()),
                    hardware: Some(1),
                    idle_loop: Some(0x0800_0000),
                    vba_bug: true,
                    model: None,
                    mbc: None,
                    bios: Some("C:/bios/gba_bios.bin".to_owned()),
                },
            )]),
            library_root: Some("C:/roms".to_owned()),
            library_grid: true,
            gif_scale: 3,
            gif_fps: 20,
            state_history: 16,
            memory_refresh: true,
            memory_refresh_frames: 90,
        };
        assert_eq!(Settings::parse(&settings.to_ini()), settings);
    }

    #[test]
    fn remembers_recent_roms() {
        let mut settings = Settings::default();
        for index in 0..12 {
            settings.remember_rom(&format!("C:/games/game{index}.gba"));
        }
        assert_eq!(settings.recent_roms.len(), MAX_RECENT);
        assert_eq!(settings.recent_roms[0], "C:/games/game11.gba");
        settings.remember_rom("C:/games/game5.gba");
        assert_eq!(settings.recent_roms.len(), MAX_RECENT);
        assert_eq!(settings.recent_roms[0], "C:/games/game5.gba");
        assert_eq!(
            settings
                .recent_roms
                .iter()
                .filter(|p| *p == "C:/games/game5.gba")
                .count(),
            1
        );
    }

    #[test]
    fn malformed_values_fall_back_to_defaults() {
        let settings = Settings::parse(
            "[ui]\nscale=0\nvolume=NaN\nframeskip=99\nmodel=GC\nrewindFrames=9999\n\
             shader=blur\nshaderIntensity=200\n",
        );
        assert_eq!(settings.scale, None);
        assert_eq!(settings.shader, Effect::None);
        assert_eq!(settings.shader_intensity, 100);
        assert_eq!(settings.volume, 1.0);
        assert_eq!(settings.frameskip, 10);
        assert_eq!(settings.model, None);
        assert_eq!(settings.rewind_frames, MAX_REWIND_FRAMES);
    }
}
