#![forbid(unsafe_code)]
//! Rust port of mGBA's core configuration (`src/core/config.c`).
//!
//! [`CoreConfig`] owns the three `Configuration` tables the C structure holds (custom values,
//! built-in defaults and overrides) plus the optional `ports.<name>` section every write goes
//! to. Lookups follow the C precedence chain exactly:
//!
//! 1. overrides, port section
//! 2. overrides, root
//! 3. custom, port section
//! 4. custom, root
//! 5. defaults, port section
//! 6. defaults, root
//!
//! [`CoreConfig::map`] fills a [`CoreOptions`] struct with the same fields, conversions and
//! "leave the old value alone when the key is missing" behavior as `mCoreConfigMap`.
//! Load/save are available over `&[u8]`/`Vec<u8>`, a [`VFile`], or a filesystem path, and the
//! directory helpers reproduce the C `portable.ini` lookup used on desktop platforms.
//!
//! Integration tests link the C original as an oracle and compare getters, option dumps,
//! enumeration and serialized documents on generated inputs.

use std::ffi::{c_long, c_ulong};
use std::path::Path;

use mgba_util::configuration::Configuration;
use mgba_util::vfs::VFile;

/// `projectName` from `version.h`, used for the Windows configuration directory.
pub const PROJECT_NAME: &str = "mGBA";
/// `binaryName` from `version.h`, used for the XDG configuration directory.
pub const BINARY_NAME: &str = "mgba";

/// Priority level of a value, matching `enum mCoreConfigLevel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigLevel {
    /// A built-in default.
    Default,
    /// A user-configured value.
    Custom,
    /// An override (command line, environment, ...).
    Override,
}

/// The portable configuration, the mGBA equivalent of `struct mCoreConfig`.
pub struct CoreConfig {
    config_table: Configuration,
    defaults_table: Configuration,
    overrides_table: Configuration,
    port: Option<String>,
}

impl CoreConfig {
    /// `mCoreConfigInit`: empty tables and the `ports.<port>` section for writes.
    pub fn new(port: Option<&str>) -> Self {
        Self {
            config_table: Configuration::new(),
            defaults_table: Configuration::new(),
            overrides_table: Configuration::new(),
            port: port.map(|port| format!("ports.{port}")),
        }
    }

    /// The `ports.<port>` section, or `None` when no port was given.
    pub fn port(&self) -> Option<&str> {
        self.port.as_deref()
    }

    /// The custom configuration table, as `mCoreConfigGetInput` exposes it.
    pub fn input(&mut self) -> &mut Configuration {
        &mut self.config_table
    }

    /// The table `mCoreConfigGetOverrides` exposes. The C function returns the custom table,
    /// not the overrides table, and this port preserves that behavior.
    pub fn overrides(&mut self) -> &mut Configuration {
        &mut self.config_table
    }

    /// The table `mCoreConfigGetOverridesConst` exposes (again the custom table).
    pub fn overrides_const(&self) -> &Configuration {
        &self.config_table
    }

    /// The custom configuration table.
    pub fn configuration(&self) -> &Configuration {
        &self.config_table
    }

    /// The defaults table.
    pub fn defaults(&self) -> &Configuration {
        &self.defaults_table
    }

    /// The defaults table, for callers that bypass the `ports.<port>` convention.
    pub fn defaults_mut(&mut self) -> &mut Configuration {
        &mut self.defaults_table
    }

    /// The overrides table.
    pub fn overrides_table(&self) -> &Configuration {
        &self.overrides_table
    }

    /// The overrides table, for tests and callers that bypass the `ports.<port>` convention.
    pub fn overrides_table_mut(&mut self) -> &mut Configuration {
        &mut self.overrides_table
    }

    fn section(&self) -> Option<&str> {
        self.port.as_deref()
    }

    /// `_lookupValue`: walks the six table/section combinations in C order.
    pub fn lookup_value(&self, key: &str) -> Option<&str> {
        let section = self.section();
        if let Some(value) = self.overrides_table.get(section, key) {
            return Some(value);
        }
        if let Some(value) = self.overrides_table.get(None, key) {
            return Some(value);
        }
        if let Some(value) = self.config_table.get(section, key) {
            return Some(value);
        }
        if let Some(value) = self.config_table.get(None, key) {
            return Some(value);
        }
        if let Some(value) = self.defaults_table.get(section, key) {
            return Some(value);
        }
        self.defaults_table.get(None, key)
    }

    /// `mCoreConfigGetValue`; empty values are returned as `Some("")`.
    pub fn get_value(&self, key: &str) -> Option<&str> {
        self.lookup_value(key)
    }

    fn lookup_char(&self, key: &str) -> Option<&str> {
        self.lookup_value(key).filter(|value| !value.is_empty())
    }

    /// `mCoreConfigGetBoolValue`.
    pub fn get_bool_value(&self, key: &str) -> Option<bool> {
        let value = self.lookup_value(key)?;
        parse_bool(value)
    }

    /// `mCoreConfigGetIntValue`.
    pub fn get_int_value(&self, key: &str) -> Option<i32> {
        let value = self.lookup_value(key)?;
        parse_int(value)
    }

    /// `mCoreConfigGetUIntValue`.
    pub fn get_uint_value(&self, key: &str) -> Option<u32> {
        let value = self.lookup_value(key)?;
        parse_uint(value)
    }

    /// `mCoreConfigGetFloatValue`.
    pub fn get_float_value(&self, key: &str) -> Option<f32> {
        let value = self.lookup_value(key)?;
        parse_float(value)
    }

    /// `mCoreConfigSetValue`; `None` removes the key from the port section.
    pub fn set_value(&mut self, key: &str, value: Option<&str>) {
        self.config_table.set(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetIntValue`.
    pub fn set_int_value(&mut self, key: &str, value: i32) {
        self.config_table.set_int(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetUIntValue`.
    pub fn set_uint_value(&mut self, key: &str, value: u32) {
        self.config_table.set_uint(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetFloatValue`.
    pub fn set_float_value(&mut self, key: &str, value: f32) {
        self.config_table
            .set_float(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetDefaultValue`; `None` removes the key from the port section.
    pub fn set_default_value(&mut self, key: &str, value: Option<&str>) {
        self.defaults_table.set(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetDefaultIntValue`.
    pub fn set_default_int_value(&mut self, key: &str, value: i32) {
        self.defaults_table
            .set_int(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetDefaultUIntValue`.
    pub fn set_default_uint_value(&mut self, key: &str, value: u32) {
        self.defaults_table
            .set_uint(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetDefaultFloatValue`.
    pub fn set_default_float_value(&mut self, key: &str, value: f32) {
        self.defaults_table
            .set_float(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetOverrideValue`; `None` removes the key from the port section.
    pub fn set_override_value(&mut self, key: &str, value: Option<&str>) {
        self.overrides_table.set(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetOverrideIntValue`.
    pub fn set_override_int_value(&mut self, key: &str, value: i32) {
        self.overrides_table
            .set_int(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetOverrideUIntValue`.
    pub fn set_override_uint_value(&mut self, key: &str, value: u32) {
        self.overrides_table
            .set_uint(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigSetOverrideFloatValue`.
    pub fn set_override_float_value(&mut self, key: &str, value: f32) {
        self.overrides_table
            .set_float(self.port.as_deref(), key, value);
    }

    /// `mCoreConfigCopyValue`: copies the resolved value of `src`, doing nothing when absent.
    pub fn copy_value(&mut self, src: &CoreConfig, key: &str) {
        if let Some(value) = src.lookup_value(key) {
            self.set_value(key, Some(value));
        }
    }

    /// `mCoreConfigMap`: fills every field that resolves, leaving unresolved fields untouched.
    pub fn map(&self, opts: &mut CoreOptions) {
        if let Some(value) = self.lookup_char("bios") {
            opts.bios = Some(value.to_owned());
        }
        if let Some(value) = self.lookup_char("shader") {
            opts.shader = Some(value.to_owned());
        }
        if let Some(value) = self.get_int_value("logLevel") {
            opts.log_level = value;
        }
        if let Some(value) = self.get_int_value("frameskip") {
            opts.frameskip = value;
        }
        if let Some(value) = self.get_int_value("volume") {
            opts.volume = value;
        }
        if let Some(value) = self.get_int_value("rewindBufferCapacity") {
            opts.rewind_buffer_capacity = value;
        }
        if let Some(value) = self.get_int_value("rewindBufferInterval") {
            opts.rewind_buffer_interval = value;
        }
        if let Some(value) = self.get_float_value("fpsTarget") {
            opts.fps_target = value;
        }
        if let Some(value) = self.get_uint_value("audioBuffers") {
            opts.audio_buffers = value as usize;
        }
        if let Some(value) = self.get_uint_value("sampleRate") {
            opts.sample_rate = value;
        }

        if let Some(value) = self.get_bool_value("audioSync") {
            opts.audio_sync = value;
        }
        if let Some(value) = self.get_bool_value("videoSync") {
            opts.video_sync = value;
        }

        if let Some(value) = self.get_bool_value("lockAspectRatio") {
            opts.lock_aspect_ratio = value;
        }
        if let Some(value) = self.get_bool_value("lockIntegerScaling") {
            opts.lock_integer_scaling = value;
        }
        if let Some(value) = self.get_bool_value("interframeBlending") {
            opts.interframe_blending = value;
        }
        if let Some(value) = self.get_bool_value("resampleVideo") {
            opts.resample_video = value;
        }

        if let Some(value) = self.get_bool_value("useBios") {
            opts.use_bios = value;
        }
        if let Some(value) = self.get_bool_value("skipBios") {
            opts.skip_bios = value;
        }

        if let Some(value) = self.get_bool_value("suspendScreensaver") {
            opts.suspend_screensaver = value;
        }
        if let Some(value) = self.get_bool_value("mute") {
            opts.mute = value;
        }
        if let Some(value) = self.get_bool_value("rewindEnable") {
            opts.rewind_enable = value;
        }

        if let Some(value) = self.get_int_value("fullscreen") {
            opts.fullscreen = value;
        }
        if let Some(value) = self.get_int_value("width") {
            opts.width = value;
        }
        if let Some(value) = self.get_int_value("height") {
            opts.height = value;
        }

        if let Some(value) = self.lookup_char("savegamePath") {
            opts.savegame_path = Some(value.to_owned());
        }
        if let Some(value) = self.lookup_char("savestatePath") {
            opts.savestate_path = Some(value.to_owned());
        }
        if let Some(value) = self.lookup_char("screenshotPath") {
            opts.screenshot_path = Some(value.to_owned());
        }
        if let Some(value) = self.lookup_char("patchPath") {
            opts.patch_path = Some(value.to_owned());
        }
        if let Some(value) = self.lookup_char("cheatsPath") {
            opts.cheats_path = Some(value.to_owned());
        }
    }

    /// `mCoreConfigLoadDefaults`: writes the option fields the C function writes into the
    /// root of the defaults table (the port section is never used here).
    pub fn load_defaults(&mut self, opts: &CoreOptions) {
        self.defaults_table.set(None, "bios", opts.bios.as_deref());
        self.defaults_table
            .set(None, "shader", opts.shader.as_deref());
        self.defaults_table
            .set_int(None, "skipBios", opts.skip_bios as i32);
        self.defaults_table
            .set_int(None, "useBios", opts.use_bios as i32);
        self.defaults_table
            .set_int(None, "logLevel", opts.log_level);
        self.defaults_table
            .set_int(None, "frameskip", opts.frameskip);
        self.defaults_table
            .set_int(None, "rewindEnable", opts.rewind_enable as i32);
        self.defaults_table
            .set_int(None, "rewindBufferCapacity", opts.rewind_buffer_capacity);
        self.defaults_table
            .set_int(None, "rewindBufferInterval", opts.rewind_buffer_interval);
        self.defaults_table
            .set_float(None, "fpsTarget", opts.fps_target);
        self.defaults_table
            .set_uint(None, "audioBuffers", opts.audio_buffers as u32);
        self.defaults_table
            .set_uint(None, "sampleRate", opts.sample_rate);
        self.defaults_table
            .set_int(None, "audioSync", opts.audio_sync as i32);
        self.defaults_table
            .set_int(None, "videoSync", opts.video_sync as i32);
        self.defaults_table
            .set_int(None, "fullscreen", opts.fullscreen);
        self.defaults_table.set_int(None, "width", opts.width);
        self.defaults_table.set_int(None, "height", opts.height);
        self.defaults_table.set_int(None, "volume", opts.volume);
        self.defaults_table.set_int(None, "mute", opts.mute as i32);
        self.defaults_table
            .set_int(None, "lockAspectRatio", opts.lock_aspect_ratio as i32);
        self.defaults_table
            .set_int(None, "lockIntegerScaling", opts.lock_integer_scaling as i32);
        self.defaults_table
            .set_int(None, "resampleVideo", opts.resample_video as i32);
        self.defaults_table
            .set_int(None, "suspendScreensaver", opts.suspend_screensaver as i32);
    }

    /// `mCoreConfigEnumerate`: defaults, then custom, then overrides, each restricted to the
    /// port section (or the root when there is no port).
    pub fn enumerate(
        &self,
        prefix: Option<&str>,
        handler: &mut dyn FnMut(&str, &str, ConfigLevel),
    ) {
        for (level, table) in [
            (ConfigLevel::Default, &self.defaults_table),
            (ConfigLevel::Custom, &self.config_table),
            (ConfigLevel::Override, &self.overrides_table),
        ] {
            for (key, value) in table.enumerate(self.section()) {
                if prefix.is_none_or(|prefix| key.starts_with(prefix)) {
                    handler(key, value, level);
                }
            }
        }
    }

    /// `mCoreConfigLoadPath`: replaces the custom table from `path`.
    pub fn load_path(&mut self, path: impl AsRef<Path>) -> bool {
        match std::fs::read(path) {
            Ok(bytes) => self.config_table.read_str(&String::from_utf8_lossy(&bytes)),
            Err(_) => false,
        }
    }

    /// `mCoreConfigSavePath`: serializes the custom table to `path`.
    pub fn save_path(&self, path: impl AsRef<Path>) -> bool {
        std::fs::write(path, self.config_table.write_string()).is_ok()
    }

    /// `mCoreConfigLoadVFile`.
    pub fn load_vfile(&mut self, file: &mut dyn VFile) -> bool {
        self.config_table.read(file)
    }

    /// `mCoreConfigSaveVFile`.
    pub fn save_vfile(&self, file: &mut dyn VFile) -> bool {
        self.config_table.write(file)
    }

    /// Replaces the custom table from an INI document.
    pub fn load_bytes(&mut self, bytes: &[u8]) -> bool {
        self.config_table.read_str(&String::from_utf8_lossy(bytes))
    }

    /// Serializes the custom table as an INI document.
    pub fn save_bytes(&self) -> Vec<u8> {
        self.config_table.write_string().into_bytes()
    }

    /// `mCoreConfigLoad`: reads `config.ini` from the configuration directory.
    pub fn load(&mut self) -> bool {
        self.load_path(config_path())
    }

    /// `mCoreConfigSave`: writes `config.ini` to the configuration directory.
    pub fn save(&self) -> bool {
        self.save_path(config_path())
    }

    /// `mCoreConfigMakePortable`: records `path` in `portable.ini` next to the executable and
    /// saves the configuration.
    pub fn make_portable(&self, path: Option<&str>) {
        let Some(ini_path) = portable_ini_path() else {
            return;
        };
        let mut portable = Configuration::new();
        if let Ok(bytes) = std::fs::read(&ini_path) {
            portable.read_str(&String::from_utf8_lossy(&bytes));
        }
        match path {
            Some(path) if !path.is_empty() => {
                portable.set(Some("portable"), "path", Some(path));
            }
            _ => portable.set(Some("portable"), "path", None),
        }
        if let Some(parent) = Path::new(&ini_path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&ini_path, portable.write_string());
        self.save();
    }
}

/// `struct mCoreOptions`: every option `mCoreConfigMap` fills in.
#[derive(Clone, Debug, PartialEq)]
pub struct CoreOptions {
    pub bios: Option<String>,
    pub skip_bios: bool,
    pub use_bios: bool,
    pub log_level: i32,
    pub frameskip: i32,
    pub rewind_enable: bool,
    pub rewind_buffer_capacity: i32,
    pub rewind_buffer_interval: i32,
    pub fps_target: f32,
    pub audio_buffers: usize,
    pub sample_rate: u32,

    pub fullscreen: i32,
    pub width: i32,
    pub height: i32,
    pub lock_aspect_ratio: bool,
    pub lock_integer_scaling: bool,
    pub interframe_blending: bool,
    pub resample_video: bool,
    pub suspend_screensaver: bool,
    pub shader: Option<String>,

    pub savegame_path: Option<String>,
    pub savestate_path: Option<String>,
    pub screenshot_path: Option<String>,
    pub patch_path: Option<String>,
    pub cheats_path: Option<String>,

    pub volume: i32,
    pub mute: bool,

    pub video_sync: bool,
    pub audio_sync: bool,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            bios: None,
            skip_bios: false,
            use_bios: false,
            log_level: 0,
            frameskip: 0,
            rewind_enable: false,
            rewind_buffer_capacity: 0,
            rewind_buffer_interval: 0,
            fps_target: 0.0,
            audio_buffers: 0,
            sample_rate: 0,
            fullscreen: 0,
            width: 0,
            height: 0,
            lock_aspect_ratio: false,
            lock_integer_scaling: false,
            interframe_blending: false,
            resample_video: false,
            suspend_screensaver: false,
            shader: None,
            savegame_path: None,
            savestate_path: None,
            screenshot_path: None,
            patch_path: None,
            cheats_path: None,
            volume: 0,
            mute: false,
            video_sync: false,
            audio_sync: false,
        }
    }
}

/// `mCoreConfigFreeOpts` for the owned strings.
pub fn free_opts(opts: &mut CoreOptions) {
    opts.bios = None;
    opts.shader = None;
    opts.savegame_path = None;
    opts.savestate_path = None;
    opts.screenshot_path = None;
    opts.patch_path = None;
    opts.cheats_path = None;
}

/// `mCoreConfigDirectory` on desktop platforms: the portable directory when a readable
/// `portable.ini` redirects it, otherwise `%APPDATA%\mGBA` (or the XDG config directory).
pub fn directory() -> String {
    if let Some(portable) = portable_path() {
        return portable;
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var("APPDATA").unwrap_or_default();
        let path = format!("{}/{}", base.replace('\\', "/"), PROJECT_NAME);
        let _ = std::fs::create_dir_all(&path);
        path
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && xdg.starts_with('/')
        {
            let path = format!("{xdg}/{BINARY_NAME}");
            let _ = std::fs::create_dir_all(&path);
            return path;
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let _ = std::fs::create_dir_all(format!("{home}/.config"));
        let path = format!("{home}/.config/{BINARY_NAME}");
        let _ = std::fs::create_dir_all(&path);
        path
    }
}

/// `config.ini` inside [`directory`].
pub fn config_path() -> String {
    format!("{}/config.ini", directory())
}

/// `mCoreConfigPortableIniPath`: `portable.ini` next to the executable, in C path form.
pub fn portable_ini_path() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let executable = std::env::current_exe().ok()?;
        let dir = executable.parent()?;
        Some(format!(
            "{}/portable.ini",
            dir.to_string_lossy().replace('\\', "/")
        ))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let dir = std::env::current_dir().ok()?;
        Some(format!(
            "{}/portable.ini",
            dir.to_string_lossy().replace('\\', "/")
        ))
    }
}

/// `mCoreConfigPortablePath`: the directory `portable.ini` points at, or `None` when no
/// `portable.ini` exists. A `[portable] path=` value that starts with `/` replaces the
/// directory outright; anything else is appended to the directory holding the file.
pub fn portable_path() -> Option<String> {
    let ini_path = portable_ini_path()?;
    if !Path::new(&ini_path).is_file() {
        return None;
    }
    let ini_dir = ini_path
        .rsplit_once('/')
        .map_or("", |(dir, _)| dir)
        .to_string();
    let mut out = ini_dir.clone();
    if let Ok(bytes) = std::fs::read(&ini_path) {
        let mut portable = Configuration::new();
        if portable.read_str(&String::from_utf8_lossy(&bytes))
            && let Some(path) = portable.get(Some("portable"), "path")
        {
            if path.starts_with('/') {
                out = path.to_string();
            } else {
                out = format!("{ini_dir}/{path}");
            }
        }
    }
    Some(out)
}

/// `mCoreConfigIsPortable`: whether `portable.ini` redirects the configuration directory.
pub fn is_portable() -> bool {
    portable_path().is_some_and(|path| !path.is_empty())
}

fn is_c_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

fn skip_space(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && is_c_space(bytes[index]) {
        index += 1;
    }
    index
}

fn accumulate(magnitude: &mut u128, digit: u32, base: u128) {
    let digit = digit as u128;
    if *magnitude > (u128::MAX - digit) / base {
        *magnitude = u128::MAX;
    } else {
        *magnitude = *magnitude * base + digit;
    }
}

/// `strtol` with base 10, returning the value and the number of bytes consumed.
fn decimal_long(text: &str) -> (c_long, usize) {
    let bytes = text.as_bytes();
    let mut index = skip_space(bytes, 0);
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    let digits_start = index;
    let mut magnitude = 0u128;
    while let Some(&byte) = bytes.get(index)
        && byte.is_ascii_digit()
    {
        accumulate(&mut magnitude, (byte - b'0') as u32, 10);
        index += 1;
    }
    if index == digits_start {
        return (0, 0);
    }
    let max = c_long::MAX as u128;
    let value = if negative {
        if magnitude > max {
            c_long::MIN
        } else {
            -(magnitude as i128) as c_long
        }
    } else if magnitude > max {
        c_long::MAX
    } else {
        magnitude as c_long
    };
    (value, index)
}

/// `strtol` with base 16, including an optional `0x`/`0X` prefix.
fn hexadecimal_long(text: &str) -> (c_long, usize) {
    let bytes = text.as_bytes();
    let mut index = skip_space(bytes, 0);
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    if bytes.get(index) == Some(&b'0')
        && matches!(bytes.get(index + 1), Some(b'x' | b'X'))
        && bytes.get(index + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        index += 2;
    }
    let digits_start = index;
    let mut magnitude = 0u128;
    while let Some(&byte) = bytes.get(index)
        && byte.is_ascii_hexdigit()
    {
        accumulate(&mut magnitude, (byte as char).to_digit(16).unwrap_or(0), 16);
        index += 1;
    }
    if index == digits_start {
        return (0, 0);
    }
    let max = c_long::MAX as u128;
    let value = if negative {
        if magnitude > max {
            c_long::MIN
        } else {
            -(magnitude as i128) as c_long
        }
    } else if magnitude > max {
        c_long::MAX
    } else {
        magnitude as c_long
    };
    (value, index)
}

/// `strtol` with base 10, converted to the C `unsigned` result of `strtoul`.
fn decimal_ulong(text: &str) -> (c_ulong, usize) {
    let bytes = text.as_bytes();
    let mut index = skip_space(bytes, 0);
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    let digits_start = index;
    let mut magnitude = 0u128;
    while let Some(&byte) = bytes.get(index)
        && byte.is_ascii_digit()
    {
        accumulate(&mut magnitude, (byte - b'0') as u32, 10);
        index += 1;
    }
    if index == digits_start {
        return (0, 0);
    }
    let magnitude = magnitude.min(c_ulong::MAX as u128) as c_ulong;
    let value = if negative {
        magnitude.wrapping_neg()
    } else {
        magnitude
    };
    (value, index)
}

/// `_lookupBoolValue`'s conversion (`strtol` base 10, then the `long` is truthy/falsy).
fn parse_bool(text: &str) -> Option<bool> {
    let (value, consumed) = decimal_long(text);
    if consumed == text.len() {
        Some(value != 0)
    } else {
        None
    }
}

/// `_lookupIntValue`'s conversion, including the `0x` fallback.
// `c_long` is `i32` on Windows and `i64` elsewhere; the narrowing cast is the C long-to-int
// assignment and is required on the latter.
#[allow(clippy::unnecessary_cast)]
fn parse_int(text: &str) -> Option<i32> {
    let (mut value, mut consumed) = decimal_long(text);
    if consumed == 1 && text.as_bytes().get(1) == Some(&b'x') {
        let (hex_value, hex_consumed) = hexadecimal_long(text);
        value = hex_value;
        consumed = hex_consumed;
    }
    if consumed == text.len() {
        Some(value as i32)
    } else {
        None
    }
}

/// `_lookupUIntValue`'s conversion.
#[allow(clippy::unnecessary_cast)]
fn parse_uint(text: &str) -> Option<u32> {
    let (value, consumed) = decimal_ulong(text);
    if consumed == text.len() {
        Some(value as u32)
    } else {
        None
    }
}

/// `strtof`-style decimal conversion; returns the value and consumed byte count.
fn decimal_float(text: &str) -> (f32, usize) {
    let bytes = text.as_bytes();
    let mut index = skip_space(bytes, 0);
    let start = index;
    if matches!(bytes.get(index), Some(b'-' | b'+')) {
        index += 1;
    }
    let mut digits = 0usize;
    while let Some(&byte) = bytes.get(index)
        && byte.is_ascii_digit()
    {
        digits += 1;
        index += 1;
    }
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        while let Some(&byte) = bytes.get(index)
            && byte.is_ascii_digit()
        {
            digits += 1;
            index += 1;
        }
    }
    if digits == 0 {
        return (0.0, 0);
    }
    let mut end = index;
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        let mut exponent_end = index + 1;
        if matches!(bytes.get(exponent_end), Some(b'-' | b'+')) {
            exponent_end += 1;
        }
        let exponent_digits = exponent_end;
        while let Some(&byte) = bytes.get(exponent_end)
            && byte.is_ascii_digit()
        {
            exponent_end += 1;
        }
        if exponent_end != exponent_digits {
            end = exponent_end;
        }
    }
    let slice = &text[start..end];
    let mut normalized = String::with_capacity(slice.len() + 2);
    if let Some((mantissa, exponent)) = slice.split_once(['e', 'E']) {
        normalized.push_str(&normalize_mantissa(mantissa));
        normalized.push('e');
        normalized.push_str(exponent);
    } else {
        normalized.push_str(&normalize_mantissa(slice));
    }
    let value = normalized.parse::<f32>().unwrap_or(0.0);
    (value, end)
}

/// Makes `1.` and `.5` palatable to Rust's float parser without changing the value.
fn normalize_mantissa(mantissa: &str) -> String {
    let (sign, digits) = match mantissa.as_bytes().first() {
        Some(b'+' | b'-') => mantissa.split_at(1),
        _ => ("", mantissa),
    };
    let Some(dot) = digits.find('.') else {
        return mantissa.to_string();
    };
    let mut out = String::with_capacity(mantissa.len() + 2);
    out.push_str(sign);
    if dot == 0 {
        out.push('0');
    }
    out.push_str(&digits[..dot + 1]);
    if digits
        .as_bytes()
        .get(dot + 1)
        .is_none_or(|byte| !byte.is_ascii_digit())
    {
        out.push('0');
    }
    out.push_str(&digits[dot + 1..]);
    out
}

/// `strtof`-style hexadecimal conversion (`0x1.8p3`).
fn hexadecimal_float(text: &str) -> (f32, usize) {
    let bytes = text.as_bytes();
    let mut index = skip_space(bytes, 0);
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    if bytes.get(index) != Some(&b'0') || !matches!(bytes.get(index + 1), Some(b'x' | b'X')) {
        return (0.0, 0);
    }
    let mut cursor = index + 2;
    let mut digits = 0usize;
    let mut mantissa = 0.0f64;
    while let Some(&byte) = bytes.get(cursor)
        && byte.is_ascii_hexdigit()
    {
        mantissa = mantissa * 16.0 + (byte as char).to_digit(16).unwrap_or(0) as f64;
        digits += 1;
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b'.') {
        cursor += 1;
        let mut scale = 1.0 / 16.0;
        while let Some(&byte) = bytes.get(cursor)
            && byte.is_ascii_hexdigit()
        {
            mantissa += (byte as char).to_digit(16).unwrap_or(0) as f64 * scale;
            scale /= 16.0;
            digits += 1;
            cursor += 1;
        }
    }
    if digits == 0 {
        return (0.0, 0);
    }
    let mut exponent = 0i32;
    let mut end = cursor;
    if matches!(bytes.get(cursor), Some(b'p' | b'P')) {
        let mut exponent_cursor = cursor + 1;
        let negative_exponent = match bytes.get(exponent_cursor) {
            Some(b'-') => {
                exponent_cursor += 1;
                true
            }
            Some(b'+') => {
                exponent_cursor += 1;
                false
            }
            _ => false,
        };
        let exponent_digits = exponent_cursor;
        let mut magnitude = 0i32;
        while let Some(&byte) = bytes.get(exponent_cursor)
            && byte.is_ascii_digit()
        {
            magnitude = magnitude
                .saturating_mul(10)
                .saturating_add((byte - b'0') as i32);
            exponent_cursor += 1;
        }
        if exponent_cursor != exponent_digits {
            exponent = if negative_exponent {
                magnitude.saturating_neg()
            } else {
                magnitude
            };
            end = exponent_cursor;
        }
    }
    let value = mantissa * 2f64.powi(exponent);
    let value = if negative { -value } else { value } as f32;
    (value, end)
}

/// `_lookupFloatValue`'s conversion (`strtof`, with its inf/nan/hex forms).
fn parse_float(text: &str) -> Option<f32> {
    let bytes = text.as_bytes();
    let mut index = skip_space(bytes, 0);
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    let rest = &bytes[index..];
    if rest.len() >= 3 && rest[..3].eq_ignore_ascii_case(b"inf") {
        let consumed = if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"infinity") {
            8
        } else {
            3
        };
        let value = if negative {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        };
        if index + consumed == text.len() {
            return Some(value);
        }
        return None;
    }
    if rest.len() >= 3 && rest[..3].eq_ignore_ascii_case(b"nan") {
        let mut consumed = 3;
        if rest.get(3) == Some(&b'(') {
            let mut cursor = 4;
            while let Some(&byte) = rest.get(cursor) {
                if byte == b')' {
                    consumed = cursor + 1;
                    break;
                }
                if !(byte.is_ascii_alphanumeric() || byte == b'_') {
                    break;
                }
                cursor += 1;
            }
        }
        let value = if negative { -f32::NAN } else { f32::NAN };
        if index + consumed == text.len() {
            return Some(value);
        }
        return None;
    }
    if rest.len() >= 2 && rest[0] == b'0' && matches!(rest[1], b'x' | b'X') {
        let (value, consumed) = hexadecimal_float(text);
        return if consumed == text.len() {
            Some(value)
        } else {
            None
        };
    }
    let (value, consumed) = decimal_float(text);
    if consumed == text.len() {
        Some(value)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::CoreConfig;
    use mgba_util::formatting::format_g;

    #[test]
    fn number_conversions_match_c() {
        let mut config = CoreConfig::new(None);
        config.set_value("int", Some("0x10"));
        assert_eq!(config.get_int_value("int"), Some(16));
        config.set_value("int", Some("-1"));
        assert_eq!(config.get_int_value("int"), Some(-1));
        config.set_value("int", Some(""));
        assert_eq!(config.get_int_value("int"), Some(0));
        config.set_value("int", Some(" 5"));
        assert_eq!(config.get_int_value("int"), Some(5));
        config.set_value("int", Some("5 "));
        assert_eq!(config.get_int_value("int"), None);
        config.set_value("uint", Some("-1"));
        assert_eq!(config.get_uint_value("uint"), Some(u32::MAX));
        config.set_value("bool", Some("2"));
        assert_eq!(config.get_bool_value("bool"), Some(true));
        config.set_float_value("float", 1.5);
        assert_eq!(config.get_float_value("float"), Some(1.5));
        assert_eq!(format_g(1234567.0), "1.23457e+06");
    }

    #[test]
    fn precedence_matches_c() {
        let mut config = CoreConfig::new(Some("port"));
        config.set_default_value("k", Some("default"));
        assert_eq!(config.get_value("k"), Some("default"));
        config.set_value("k", Some("custom"));
        assert_eq!(config.get_value("k"), Some("custom"));
        config.set_override_value("k", Some("override"));
        assert_eq!(config.get_value("k"), Some("override"));
        config.input().set(None, "k", Some("root"));
        assert_eq!(config.get_value("k"), Some("override"));
        // The root of a higher-priority table beats the port section of a lower one.
        config.set_default_value("k2", Some("default-port"));
        config.set_value("k2", Some("custom-port"));
        config
            .overrides_table_mut()
            .set(None, "k2", Some("root-override"));
        assert_eq!(config.get_value("k2"), Some("root-override"));
    }
}
