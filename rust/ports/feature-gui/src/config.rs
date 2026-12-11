//! Port of `src/feature/gui/gui-config.c`.
//!
//! The C file is a menu loop around `mCoreConfig`. This port keeps the same option table,
//! the same state loading/cycling rules and the same save order, but exposes the loop as
//! data plus explicit `select`/`save` calls so it can be driven without a GUI.

use std::path::Path;

use core_config::CoreConfig;

use crate::remap::{GuiInputKeys, save_input_maps};

include!(concat!(env!("OUT_DIR"), "/gb_presets.rs"));

/// `GUI_MAX_INPUTS`: at most this many remap sources get a name in the menu.
pub const GUI_MAX_INPUTS: usize = 7;

/// `CONFIG_REMAP` from `gui-config.c`.
pub const CONFIG_REMAP: u32 = 0;
/// `CONFIG_SAVE` from `gui-config.c`.
pub const CONFIG_SAVE: u32 = 1;

/// A `struct GUIVariant`, reduced to the cases the GUI configuration uses.
#[derive(Clone, Debug, PartialEq)]
pub enum Variant {
    /// `GUI_VARIANT_VOID`.
    Void,
    /// `GUI_VARIANT_UNSIGNED`.
    UInt(u32),
    /// `GUI_VARIANT_INT`.
    Int(i32),
    /// `GUI_VARIANT_FLOAT`.
    Float(f32),
    /// `GUI_VARIANT_STRING`.
    Str(String),
    /// `GUI_VARIANT_POINTER`; state mappings for pointers are ignored.
    Pointer(usize),
}

impl Variant {
    fn is_string(&self) -> Option<&str> {
        match self {
            Self::Str(value) => Some(value),
            _ => None,
        }
    }
}

/// A `struct GUIMenuItem` in the configuration menu.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigItem {
    /// Menu label.
    pub title: String,
    /// Item payload.
    pub data: Variant,
    /// Currently selected state.
    pub state: u32,
    /// State labels; `None` mirrors a null `validStates`.
    pub valid_states: Option<Vec<Option<String>>>,
    /// `stateMappings`, when present.
    pub state_mappings: Option<Vec<Variant>>,
}

impl ConfigItem {
    /// Number of states (`nStates`).
    #[must_use]
    pub fn n_states(&self) -> usize {
        self.valid_states.as_ref().map_or(0, Vec::len)
    }

    fn state_visible(&self, state: u32) -> bool {
        self.valid_states
            .as_ref()
            .and_then(|states| states.get(state as usize))
            .is_some_and(Option::is_some)
    }
}

fn on_off(title: &str, key: &str, default: u32) -> ConfigItem {
    ConfigItem {
        title: title.to_owned(),
        data: Variant::Str(key.to_owned()),
        state: default,
        valid_states: Some(vec![Some("Off".to_owned()), Some("On".to_owned())]),
        state_mappings: None,
    }
}

fn bios_item(title: &str, key: &str) -> ConfigItem {
    ConfigItem {
        title: title.to_owned(),
        data: Variant::Str(key.to_owned()),
        state: 0,
        valid_states: None,
        state_mappings: None,
    }
}

/// Builds the fixed option list from `mGUIShowConfig`.
#[must_use]
pub fn option_items() -> Vec<ConfigItem> {
    let palette_states = GB_COLOR_PRESETS
        .iter()
        .map(|(name, _)| Some((*name).to_owned()))
        .collect();
    vec![
        ConfigItem {
            title: "Frameskip".to_owned(),
            data: Variant::Str("frameskip".to_owned()),
            state: 0,
            valid_states: Some(
                (0..10)
                    .map(|value| Some(value.to_string()))
                    .collect::<Vec<_>>(),
            ),
            state_mappings: None,
        },
        on_off("Show framerate", "fpsCounter", 0),
        on_off("Show status OSD", "showOSD", 1),
        on_off("Autosave state", "autosave", 1),
        on_off("Autoload state", "autoload", 1),
        on_off("Mute", "mute", 0),
        on_off("Mute while fast forwarding", "fastForwardMute", 0),
        on_off("Use BIOS if found", "useBios", 1),
        bios_item("Select GBA BIOS path", "gba.bios"),
        bios_item("Select GB BIOS path", "gb.bios"),
        bios_item("Select GBC BIOS path", "gbc.bios"),
        bios_item("Select SGB BIOS path", "sgb.bios"),
        ConfigItem {
            title: "GB palette".to_owned(),
            data: Variant::Str("gb.pal".to_owned()),
            state: 0,
            valid_states: Some(palette_states),
            state_mappings: None,
        },
        on_off("Interframe blending", "interframeBlending", 0),
        ConfigItem {
            title: "Enable SGB features".to_owned(),
            data: Variant::Str("sgb.model".to_owned()),
            state: 1,
            valid_states: Some(vec![Some("Off".to_owned()), Some("On".to_owned())]),
            state_mappings: Some(vec![
                Variant::Str("DMG".to_owned()),
                Variant::Str("SGB".to_owned()),
            ]),
        },
        on_off("Enable SGB borders", "sgb.borders", 1),
        on_off("Crop SGB borders", "sgb.borderCrop", 0),
    ]
}

/// The configuration menu, ready to be shown.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigMenu {
    /// Menu items, in C order.
    pub items: Vec<ConfigItem>,
    /// Key source ids, saved along with the configuration.
    pub key_source_ids: Vec<u32>,
    /// Path selected for `gba.bios`, before saving.
    pub gba_bios_path: Option<String>,
    /// Path selected for `gb.bios`, before saving.
    pub gb_bios_path: Option<String>,
    /// Path selected for `gbc.bios`, before saving.
    pub gbc_bios_path: Option<String>,
    /// Path selected for `sgb.bios`, before saving.
    pub sgb_bios_path: Option<String>,
}

impl ConfigMenu {
    /// Builds the menu. `key_sources` mirrors `runner->keySources`: `None` means the array is
    /// absent, while an empty slice still adds a nameless "Remap controls" entry.
    #[must_use]
    pub fn new(key_sources: Option<&[GuiInputKeys]>, extra: &[ConfigItem]) -> Self {
        let mut items = option_items();
        let mut key_source_ids = Vec::new();
        if let Some(sources) = key_sources {
            key_source_ids.extend(
                sources
                    .iter()
                    .take_while(|source| source.id != 0)
                    .map(|source| source.id),
            );
            let mut map_names = Vec::new();
            for source in sources.iter().take(GUI_MAX_INPUTS) {
                if source.id == 0 {
                    break;
                }
                map_names.push(Some(source.name.clone()));
            }
            let mut n_states = map_names.len();
            if n_states == 1 {
                // Don't display a name if there's only one input source.
                n_states = 0;
            }
            items.push(ConfigItem {
                title: "Remap controls".to_owned(),
                data: Variant::UInt(CONFIG_REMAP),
                state: 0,
                valid_states: if n_states > 0 {
                    map_names.truncate(n_states);
                    Some(map_names)
                } else {
                    None
                },
                state_mappings: None,
            });
        }
        items.extend_from_slice(extra);
        items.push(ConfigItem {
            title: "Save".to_owned(),
            data: Variant::UInt(CONFIG_SAVE),
            state: 0,
            valid_states: None,
            state_mappings: None,
        });
        items.push(ConfigItem {
            title: "Cancel".to_owned(),
            data: Variant::Void,
            state: 0,
            valid_states: None,
            state_mappings: None,
        });
        Self {
            items,
            key_source_ids,
            gba_bios_path: None,
            gb_bios_path: None,
            gbc_bios_path: None,
            sgb_bios_path: None,
        }
    }

    /// Loads every option's state from `config`, as the C function does before showing the
    /// menu.
    pub fn load_states(&mut self, config: &CoreConfig) {
        for item in &mut self.items {
            if item.valid_states.is_none() {
                continue;
            }
            let Some(key) = item.data.is_string() else {
                continue;
            };
            match &item.state_mappings {
                Some(mappings) => {
                    for (index, mapping) in mappings.iter().enumerate() {
                        match mapping {
                            Variant::Void => {
                                if config.get_value(key).is_none() {
                                    item.state = index as u32;
                                }
                            }
                            Variant::UInt(value) => {
                                if config.get_uint_value(key) == Some(*value) {
                                    item.state = index as u32;
                                }
                            }
                            Variant::Int(value) => {
                                if config.get_int_value(key) == Some(*value) {
                                    item.state = index as u32;
                                }
                            }
                            Variant::Float(value) => {
                                if config
                                    .get_float_value(key)
                                    .is_some_and(|current| (current - *value).abs() <= 1e-3)
                                {
                                    item.state = index as u32;
                                }
                            }
                            Variant::Str(value) => {
                                if config.get_value(key) == Some(value.as_str()) {
                                    item.state = index as u32;
                                }
                            }
                            Variant::Pointer(_) => {}
                        }
                    }
                }
                None => {
                    if let Some(value) = config.get_uint_value(key) {
                        item.state = value;
                    }
                }
            }
        }
    }

    /// `_itemNext`-style cycling used when the accepted item has states.
    pub fn cycle_state(&mut self, index: usize) {
        let Some(item) = self.items.get_mut(index) else {
            return;
        };
        let n_states = item.n_states();
        if n_states == 0 {
            item.state = 0;
            return;
        }
        if (item.state as usize) < n_states - 1 {
            loop {
                item.state += 1;
                if item.state as usize >= n_states {
                    item.state = 0;
                    break;
                }
                if item.state_visible(item.state) || item.state as usize >= n_states - 1 {
                    break;
                }
            }
            if !item.state_visible(item.state) {
                item.state = 0;
            }
        } else {
            item.state = 0;
        }
    }

    /// Handles one accepted menu item. The caller owns the menu loop and the file picker.
    pub fn select(&mut self, index: usize, config: &mut CoreConfig) -> ConfigOutcome {
        let Some(item) = self.items.get(index) else {
            return ConfigOutcome::Closed;
        };
        let data = item.data.clone();
        let has_states = item.valid_states.is_some();
        match data {
            Variant::Void => return ConfigOutcome::Closed,
            Variant::UInt(CONFIG_SAVE) => {
                self.save(config);
                return ConfigOutcome::Save;
            }
            Variant::UInt(CONFIG_REMAP) => return ConfigOutcome::Remap(self.items[index].state),
            Variant::Str(key) => {
                if let Some(kind) = BiosKind::from_key(&key) {
                    self.set_bios_path(kind, None);
                    return ConfigOutcome::Bios(kind);
                }
            }
            _ => {}
        }
        if has_states {
            self.cycle_state(index);
        }
        ConfigOutcome::Continue
    }

    /// Records a BIOS path chosen by the file picker.
    pub fn set_bios_path(&mut self, kind: BiosKind, path: Option<String>) {
        let slot = match kind {
            BiosKind::Gba => &mut self.gba_bios_path,
            BiosKind::Gb => &mut self.gb_bios_path,
            BiosKind::Gbc => &mut self.gbc_bios_path,
            BiosKind::Sgb => &mut self.sgb_bios_path,
        };
        *slot = path;
    }

    /// Applies the menu values to `config`, matching the C save branch.
    pub fn save(&self, config: &mut CoreConfig) {
        if let Some(path) = &self.gba_bios_path
            && !path.is_empty()
        {
            config.set_value("gba.bios", Some(path));
        }
        if let Some(path) = &self.gb_bios_path
            && !path.is_empty()
        {
            config.set_value("gb.bios", Some(path));
        }
        if let Some(path) = &self.gbc_bios_path
            && !path.is_empty()
        {
            config.set_value("gbc.bios", Some(path));
        }
        if let Some(path) = &self.sgb_bios_path
            && !path.is_empty()
        {
            config.set_value("sgb.bios", Some(path));
        }
        for item in &self.items {
            if item.valid_states.is_none() {
                continue;
            }
            let Some(key) = item.data.is_string() else {
                continue;
            };
            if let Some(mappings) = &item.state_mappings {
                let Some(mapping) = mappings.get(item.state as usize) else {
                    continue;
                };
                match mapping {
                    Variant::Void => config.set_value(key, None),
                    Variant::UInt(value) => config.set_uint_value(key, *value),
                    Variant::Int(value) => config.set_int_value(key, *value),
                    Variant::Float(value) => config.set_float_value(key, *value),
                    Variant::Str(value) => config.set_value(key, Some(value)),
                    Variant::Pointer(_) => {}
                }
            } else if key == "gb.pal" {
                if let Some((_, colors)) = GB_COLOR_PRESETS.get(item.state as usize) {
                    for (index, color) in colors.iter().enumerate() {
                        config.set_uint_value(&format!("gb.pal[{index}]"), color & 0x00FF_FFFF);
                    }
                    config.set_uint_value("gb.pal", item.state);
                }
            } else {
                config.set_uint_value(key, item.state);
            }
        }
    }

    /// `mInputMapSave` for every key source, in both the game and interface maps.
    pub fn save_input_maps(
        &self,
        config: &mut CoreConfig,
        game_input: &core_input::InputMap,
        gui_input: &core_input::InputMap,
    ) {
        save_input_maps(
            config,
            game_input,
            gui_input,
            self.key_source_ids.iter().copied(),
        );
    }
}

/// Result of accepting a configuration menu item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigOutcome {
    /// The menu should close (Cancel, void item).
    Closed,
    /// The item cycled; show the menu again.
    Continue,
    /// The values were applied; key maps and the configuration should be saved.
    Save,
    /// `mGUIRemapKeys` should run with the selected key source index.
    Remap(u32),
    /// A BIOS file picker should run.
    Bios(BiosKind),
}

/// The BIOS path options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BiosKind {
    /// `gba.bios`.
    Gba,
    /// `gb.bios`.
    Gb,
    /// `gbc.bios`.
    Gbc,
    /// `sgb.bios`.
    Sgb,
}

impl BiosKind {
    /// Maps a configuration key to its picker.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "gba.bios" => Some(Self::Gba),
            "gb.bios" => Some(Self::Gb),
            "gbc.bios" => Some(Self::Gbc),
            "sgb.bios" => Some(Self::Sgb),
            _ => None,
        }
    }

    /// The configuration key.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Gba => "gba.bios",
            Self::Gb => "gb.bios",
            Self::Gbc => "gbc.bios",
            Self::Sgb => "sgb.bios",
        }
    }
}

/// `_biosNamed`: BIOS extension or a case-insensitive "bios" anywhere in the path.
#[must_use]
pub fn bios_named(name: &str) -> bool {
    let extension = name.rfind('.').map_or("", |dot| &name[dot + 1..]);
    if name.to_ascii_lowercase().contains("bios") {
        return true;
    }
    extension == "bin"
}

/// Registers the defaults `mGUIInit` installs before loading the configuration.
pub fn apply_runner_defaults(config: &mut CoreConfig, threading: bool) {
    config.set_default_int_value("volume", 0x100);
    config.set_default_value("idleOptimization", Some("detect"));
    config.set_default_int_value("autoload", 1);
    config.set_default_int_value("autosave", i32::from(threading));
    config.set_default_int_value("showOSD", 1);
}

/// Creates a configuration with the runner defaults already registered.
#[must_use]
pub fn runner_config(port: Option<&str>, threading: bool) -> CoreConfig {
    let mut config = CoreConfig::new(port);
    apply_runner_defaults(&mut config, threading);
    config
}

/// `mCoreConfigGetIntValue(&config, "logLevel", &logger.logLevel)`.
#[must_use]
pub fn log_level(config: &CoreConfig) -> i32 {
    config.get_int_value("logLevel").unwrap_or(0)
}

/// `lastDirectory`.
pub const LAST_DIRECTORY: &str = "lastDirectory";
/// `lastGame`.
pub const LAST_GAME: &str = "lastGame";

/// The stored last directory, if any.
#[must_use]
pub fn last_directory(config: &CoreConfig) -> Option<&str> {
    config.get_value(LAST_DIRECTORY)
}

/// The stored last game, if any.
#[must_use]
pub fn last_game(config: &CoreConfig) -> Option<&str> {
    config.get_value(LAST_GAME)
}

/// Restores `params.currentPath` from `lastDirectory`, but only when the directory opens.
pub fn restore_current_path(config: &CoreConfig, current_path: &mut String) -> bool {
    let Some(path) = last_directory(config) else {
        return false;
    };
    if path.is_empty() || !Path::new(path).is_dir() {
        return false;
    }
    current_path.clear();
    current_path.push_str(path);
    true
}

/// Records the file chooser result before running a game (`mGUIRunloop`).
pub fn record_recent(config: &mut CoreConfig, directory: &str, path: &str) {
    config.set_value(LAST_DIRECTORY, Some(directory));
    config.set_value(LAST_GAME, Some(path));
}

/// `preselect`: the basename used to position the file chooser. The C code only produces a
/// value when `lastGame` contains a slash.
#[must_use]
pub fn preselect_game(last_game: Option<&str>) -> Option<&str> {
    last_game.and_then(|path| path.rsplit_once('/').map(|(_, name)| name))
}

/// `mCoreConfigLoad`: loads the configuration from the core-config port's standard path.
pub fn load_config(config: &mut CoreConfig) -> bool {
    config.load()
}

/// `mCoreConfigSave`: writes the configuration to the core-config port's standard path.
pub fn save_config(config: &CoreConfig) -> bool {
    config.save()
}
