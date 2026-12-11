//! Port of mGBA's updater (`src/feature/updater.c`) plus the update-check flow the frontend
//! drove through Qt.
//!
//! The C unit is a manifest reader: it parses `latest.ini`, lists platforms, builds the
//! per-channel [`Update`] table for a platform and records/loads update metadata in the
//! configuration. That behavior is preserved here, including the channel-key handling
//! (`medusa.` prefix included in the channel name, 64-byte channel limit) and the numeric
//! `strtoull`/`strtol` conversions.
//!
//! The parts of the flow that lived in `ApplicationUpdater`/`AbstractUpdater` are expressed over
//! two traits instead of Qt:
//!
//! - [`UpdatePlatform`] for the current version, channel and platform name;
//! - [`UpdateFetcher`] for HTTP, where the implementation is responsible for following redirects
//!   the way `AbstractUpdater::chaseRedirects` did.
//!
//! [`check_update`] performs the same steps as `ApplicationUpdater::parseManifest`: fetch the
//! manifest, read the bucket, collect the platform's updates and select the current channel.
//! [`UpdateCheck::is_newer`] mirrors the availability test in the constructor
//! (`currentVersion() < updateInfo() || m_channel != currentChannel()`), and
//! [`Update::is_older_than`] is `ApplicationUpdater::UpdateInfo::operator<` (revision first,
//! then dotted version components).
//!
//! Seams:
//! - `mUpdateRegister`/`mUpdateDeregister` save the configuration in C. The port only mutates the
//!   [`CoreConfig`]; the caller decides when to [`CoreConfig::save`]. The oracle build renames
//!   `mCoreConfigSave` for the same reason.
//! - `mUpdateGetArchivePath` writes into a fixed `PATH_MAX` buffer using
//!   `mCoreConfigDirectory`; [`archive_path`] returns an owned string and
//!   [`archive_path_in`] takes the directory explicitly so tests never touch the real
//!   configuration directory.
//! - Manifest input is `&str` rather than C bytes: the C reader is `strlen`-bounded, so embedded
//!   NUL bytes were already out of scope.
//! - A `prefix.field` key longer than `char key[128]` hits a C bug: on MSVC `snprintf` is
//!   `_snprintf`, which truncates without terminating the buffer, so `mUpdateRecord`/`mUpdateLoad`
//!   read stack garbage. The port truncates to 127 bytes and terminates, the same correct behavior
//!   described in ADR-005; differential tests stay below the limit.
//! - `QString::toInt` accepts a few spellings Rust's `i32::from_str` rejects (leading
//!   whitespace, for example); version comparison returns false on unparseable components in both
//!   implementations.
//! - Platform names and paths are treated as UTF-8. The C code truncates raw bytes; non-ASCII
//!   values that straddle the 54-byte section limit or the `PATH_MAX` path limit are out of scope.
//! - The `__APPLE__` branch of `mUpdateRegister` (trimming `.app/Contents/MacOS`) is not ported;
//!   this crate targets Windows, where the C build uses the backslash branch.

use std::collections::BTreeMap;

use core_config::CoreConfig;
use mgba_util::configuration::Configuration;

use crate::commandline::{is_c_space, truncate_bytes};
use crate::{GIT_BRANCH, PROJECT_VERSION};

/// `PATH_MAX` in the C build (`MAX_PATH` on MSVC, the platform limit elsewhere).
const PATH_MAX: usize = if cfg!(windows) { 260 } else { 4096 };

/// The port of `struct mUpdate`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Update {
    /// `name` in the manifest, the file name appended to the bucket.
    pub path: Option<String>,
    /// `size`, parsed with `strtoull`.
    pub size: u64,
    /// `rev`, parsed with `strtol`; `0` when absent or non-positive.
    pub rev: i32,
    /// `version`.
    pub version: Option<String>,
    /// `commit`.
    pub commit: Option<String>,
    /// `sha256`.
    pub sha256: Option<String>,
}

impl Update {
    fn set_item(&mut self, item: &str, value: &str) {
        match item {
            "name" => self.path = Some(value.to_owned()),
            "version" => self.version = Some(value.to_owned()),
            "size" => self.size = c_strtoull(value),
            "rev" => self.rev = c_strtol(value),
            "commit" => self.commit = Some(value.to_owned()),
            "sha256" => self.sha256 = Some(value.to_owned()),
            _ => {}
        }
    }

    /// `ApplicationUpdater::UpdateInfo::operator<`.
    ///
    /// With both revisions positive, the revision decides. Otherwise, when both version strings
    /// are present, dotted numeric components are compared left to right; a missing component
    /// counts as `-1`. Any component that does not parse as an `int` makes the comparison false,
    /// and equal/unordered updates are not older.
    pub fn is_older_than(&self, other: &Self) -> bool {
        if self.rev > 0 && other.rev > 0 {
            return self.rev < other.rev;
        }
        let (Some(version), Some(other_version)) = (&self.version, &other.version) else {
            return false;
        };
        let components: Vec<&str> = version.split('.').collect();
        let other_components: Vec<&str> = other_version.split('.').collect();
        let count = components.len().max(other_components.len());
        for index in 0..count {
            let mut component = -1;
            let mut other_component = -1;
            if index < components.len() {
                let Ok(parsed) = components[index].parse::<i32>() else {
                    return false;
                };
                component = parsed;
            }
            if index < other_components.len() {
                let Ok(parsed) = other_components[index].parse::<i32>() else {
                    return false;
                };
                other_component = parsed;
            }
            if component < other_component {
                return true;
            }
            if component > other_component {
                return false;
            }
        }
        false
    }
}

/// The port of `struct mUpdaterContext`, owning the parsed manifest.
pub struct UpdaterContext {
    manifest: Configuration,
}

impl UpdaterContext {
    /// `mUpdaterInit`: parse the manifest, `None` when the INI reader rejects it.
    pub fn new(manifest: &str) -> Option<Self> {
        let mut configuration = Configuration::new();
        if configuration.read_str(manifest) {
            Some(Self {
                manifest: configuration,
            })
        } else {
            None
        }
    }

    /// `mUpdaterGetPlatforms`: section names under `platform.`, with the prefix removed.
    pub fn platforms(&self) -> Vec<String> {
        self.manifest
            .enumerate_sections()
            .into_iter()
            .filter_map(|section| section.strip_prefix("platform."))
            .map(str::to_owned)
            .collect()
    }

    /// `mUpdaterGetUpdates`: channel name to [`Update`] for one platform section.
    pub fn updates(&self, platform: &str) -> BTreeMap<String, Update> {
        let section = platform_section(platform);
        let mut updates: BTreeMap<String, Update> = BTreeMap::new();
        for (key, value) in self.manifest.enumerate(Some(&section)) {
            let Some((channel, item)) = split_channel(key) else {
                continue;
            };
            updates
                .entry(channel.to_owned())
                .or_default()
                .set_item(item, value);
        }
        updates
    }

    /// `mUpdaterGetUpdateForChannel`: fill a fresh [`Update`] from the keys prefixed by
    /// `channel.` in the platform section.
    pub fn update_for_channel(&self, platform: &str, channel: &str) -> Update {
        let section = platform_section(platform);
        let mut update = Update::default();
        for (key, value) in self.manifest.enumerate(Some(&section)) {
            if channel.len() >= key.len() || key.as_bytes()[channel.len()] != b'.' {
                continue;
            }
            if !key.starts_with(channel) {
                continue;
            }
            update.set_item(&key[channel.len() + 1..], value);
        }
        update
    }

    /// `mUpdaterGetBucket`: `meta.bucket`.
    pub fn bucket(&self) -> Option<&str> {
        self.manifest.get(Some("meta"), "bucket")
    }
}

/// `platform.<platform>` with the C `section[64]` truncation to 54 platform bytes.
fn platform_section(platform: &str) -> String {
    let platform = truncate_bytes(platform, 54);
    format!("platform.{platform}")
}

/// `_updateList`'s key split, including the `medusa.` handling and the 64-byte channel limit.
fn split_channel(key: &str) -> Option<(&str, &str)> {
    let search = key.strip_prefix("medusa.").unwrap_or(key);
    let dot = search.find('.')?;
    let size = key.len() - search.len() + dot;
    if size >= 64 {
        return None;
    }
    Some((&key[..size], &key[size + 1..]))
}

/// Snprintf `key[128]` truncation used for `prefix.field`.
fn prefixed_key(prefix: &str, field: &str) -> String {
    let full = format!("{prefix}.{field}");
    truncate_bytes(&full, 127).to_owned()
}

/// `mUpdateRecord`: store an update in the configuration under `prefix`.
pub fn record(config: &mut CoreConfig, prefix: &str, update: &Update) {
    config.set_value(&prefixed_key(prefix, "path"), update.path.as_deref());
    config.set_uint_value(&prefixed_key(prefix, "size"), update.size as u32);
    if update.rev > 0 {
        config.set_int_value(&prefixed_key(prefix, "rev"), update.rev);
    } else {
        config.set_value(&prefixed_key(prefix, "rev"), None);
    }
    config.set_value(&prefixed_key(prefix, "version"), update.version.as_deref());
    config.set_value(&prefixed_key(prefix, "commit"), update.commit.as_deref());
    config.set_value(&prefixed_key(prefix, "sha256"), update.sha256.as_deref());
}

/// `mUpdateLoad`: read an update back from the configuration.
pub fn load(config: &CoreConfig, prefix: &str) -> Option<Update> {
    let path = config
        .get_value(&prefixed_key(prefix, "path"))
        .map(str::to_owned);
    let size = config
        .get_uint_value(&prefixed_key(prefix, "size"))
        .unwrap_or(0);
    if path.is_none() && size == 0 {
        return None;
    }
    Some(Update {
        path,
        size: u64::from(size),
        rev: config
            .get_int_value(&prefixed_key(prefix, "rev"))
            .unwrap_or(0),
        version: config
            .get_value(&prefixed_key(prefix, "version"))
            .map(str::to_owned),
        commit: config
            .get_value(&prefixed_key(prefix, "commit"))
            .map(str::to_owned),
        sha256: config
            .get_value(&prefixed_key(prefix, "sha256"))
            .map(str::to_owned),
    })
}

/// `mUpdateRegister` without the trailing `mCoreConfigSave`.
///
/// On Windows the full path is normalized to backslashes from the second byte on and the last
/// separator is dropped; elsewhere the last `/` is dropped. The `[update]` section then holds
/// `bin`, `root` and the update archive's `extension`.
pub fn register(config: &mut CoreConfig, arg0: &str, update_path: &str) {
    let root = update_root(arg0);
    let extension = archive_extension(update_path);
    let table = config.input();
    table.set(Some("update"), "bin", Some(arg0));
    table.set(Some("update"), "root", Some(&root));
    table.set(Some("update"), "extension", Some(extension));
}

/// The `^...$` part of `mUpdateRegister` that derives `root` from the executable path.
fn update_root(arg0: &str) -> String {
    let mut filename = arg0.as_bytes()[..arg0.len().min(PATH_MAX - 1)].to_vec();
    let last = if cfg!(windows) {
        let mut last = None;
        let mut running = 1;
        while running < filename.len() {
            match filename[running..]
                .iter()
                .position(|&byte| byte == b'/' || byte == b'\\')
            {
                Some(relative) => {
                    let index = running + relative;
                    filename[index] = b'\\';
                    last = Some(index);
                    running = index + 1;
                }
                None => break,
            }
        }
        last
    } else {
        filename.iter().rposition(|&byte| byte == b'/')
    };
    if let Some(last) = last {
        filename.truncate(last);
    }
    String::from_utf8_lossy(&filename).into_owned()
}

/// `separatePath(updatePath, NULL, NULL, extension)`: everything after the last `.` of the whole
/// path, or an empty string.
fn archive_extension(update_path: &str) -> &str {
    match update_path.rfind('.') {
        Some(dot) => truncate_bytes(&update_path[dot + 1..], PATH_MAX - 1),
        None => "",
    }
}

/// `mUpdateDeregister` without the trailing `mCoreConfigSave`.
pub fn deregister(config: &mut CoreConfig) {
    config.input().delete_section("update");
}

/// `mUpdateGetRoot`: `[update] root`.
pub fn root(config: &CoreConfig) -> Option<&str> {
    config.configuration().get(Some("update"), "root")
}

/// `mUpdateGetCommand`: `[update] bin`.
pub fn command(config: &CoreConfig) -> Option<&str> {
    config.configuration().get(Some("update"), "bin")
}

/// `mUpdateGetArchiveExtension`: `[update] extension`.
pub fn archive_extension_of(config: &CoreConfig) -> Option<&str> {
    config.configuration().get(Some("update"), "extension")
}

/// `mUpdateGetArchivePath` in the C runtime configuration directory.
pub fn archive_path(config: &CoreConfig) -> Option<String> {
    archive_path_in(&core_config::directory(), config)
}

/// `mUpdateGetArchivePath` against an explicit directory.
pub fn archive_path_in(directory: &str, config: &CoreConfig) -> Option<String> {
    let extension = archive_extension_of(config)?;
    Some(format!("{directory}/update.{extension}"))
}

/// `strtoull(value, NULL, 10)`: leading whitespace and sign, then decimal digits; overflow clamps
/// to `u64::MAX` and a negative result wraps modulo 2^64.
fn c_strtoull(text: &str) -> u64 {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && is_c_space(bytes[index]) {
        index += 1;
    }
    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        negative = bytes[index] == b'-';
        index += 1;
    }
    let mut magnitude: u128 = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        magnitude = magnitude
            .saturating_mul(10)
            .saturating_add(u128::from(bytes[index] - b'0'));
        index += 1;
    }
    if magnitude > u128::from(u64::MAX) {
        return u64::MAX;
    }
    let magnitude = magnitude as u64;
    if negative {
        magnitude.wrapping_neg()
    } else {
        magnitude
    }
}

/// `strtol(value, NULL, 10)` on a 32-bit `long` (MSVC): clamping to `LONG_MIN`/`LONG_MAX`.
fn c_strtol(text: &str) -> i32 {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && is_c_space(bytes[index]) {
        index += 1;
    }
    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        negative = bytes[index] == b'-';
        index += 1;
    }
    let mut magnitude: i64 = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        magnitude = magnitude
            .saturating_mul(10)
            .saturating_add(i64::from(bytes[index] - b'0'));
        index += 1;
    }
    if negative {
        if magnitude >= 1i64 << 31 {
            i32::MIN
        } else {
            -(magnitude as i32)
        }
    } else if magnitude > i64::from(i32::MAX) {
        i32::MAX
    } else {
        magnitude as i32
    }
}

/// Everything the checker needs from the frontend, replacing Qt's `ApplicationUpdater`
/// overrides.
pub trait UpdatePlatform {
    /// The `platform()` string, e.g. `win64`.
    fn platform(&self) -> &str;
    /// The manifest URL, `ApplicationUpdater::manifestLocation`.
    fn manifest_location(&self) -> &str;
    /// `ApplicationUpdater::currentVersion`: version, revision and commit of this build.
    fn current_version(&self) -> Update;
    /// `ApplicationUpdater::currentChannel`: `stable` for a version-like branch or, when the
    /// branch is unknown, a version-like `projectVersion`; `dev` otherwise.
    fn current_channel(&self) -> String {
        channel_for(GIT_BRANCH, PROJECT_VERSION)
    }
}

/// HTTP transport, replacing `QNetworkAccessManager`.
pub trait UpdateFetcher {
    /// GET `url`, following redirects. Return the body on success.
    fn fetch(&mut self, url: &str) -> Option<Vec<u8>>;
}

/// The outcome of [`check_update`], matching the state `ApplicationUpdater::parseManifest`
/// built.
pub struct UpdateCheck {
    /// `meta.bucket` from the manifest.
    pub bucket: Option<String>,
    /// Channel to update for the platform.
    pub updates: BTreeMap<String, Update>,
    /// The build's current channel.
    pub channel: String,
    /// The manifest bytes that were parsed.
    pub manifest: Vec<u8>,
}

impl UpdateCheck {
    /// The update for the current channel, if the manifest lists one.
    pub fn update(&self) -> Option<&Update> {
        self.updates.get(&self.channel)
    }

    /// The download URL (`bucket + name`), if both parts are present.
    pub fn update_url(&self) -> Option<String> {
        let bucket = self.bucket.as_deref()?;
        let path = self.update()?.path.as_deref()?;
        Some(format!("{bucket}{path}"))
    }

    /// The availability test from `ApplicationUpdater`'s `updateAvailable` handler.
    pub fn is_newer(&self, platform: &dyn UpdatePlatform) -> bool {
        match self.update() {
            Some(update) => {
                platform.current_version().is_older_than(update)
                    || self.channel != platform.current_channel()
            }
            None => false,
        }
    }

    /// Record every channel under `update.<channel>`, as `parseManifest` does.
    pub fn record(&self, config: &mut CoreConfig) {
        for (channel, update) in &self.updates {
            record(config, &format!("update.{channel}"), update);
        }
    }
}

/// Fetch and parse the manifest, then select the channel: `parseManifest` without Qt signals.
pub fn check_update(
    platform: &dyn UpdatePlatform,
    fetcher: &mut dyn UpdateFetcher,
) -> Option<UpdateCheck> {
    let manifest = fetcher.fetch(platform.manifest_location())?;
    let text = std::str::from_utf8(&manifest).ok()?;
    let context = UpdaterContext::new(text)?;
    Some(UpdateCheck {
        bucket: context.bucket().map(str::to_owned),
        updates: context.updates(platform.platform()),
        channel: platform.current_channel(),
        manifest,
    })
}

/// `ApplicationUpdater::currentChannel`.
pub fn channel_for(branch: &str, version: &str) -> String {
    if is_stable_ref(branch) || (branch == "(unknown)" && is_stable_ref(version)) {
        "stable".to_owned()
    } else {
        "dev".to_owned()
    }
}

/// The `^(?:(?:refs/)?(?:tags|heads)/)?[0-9]+\.[0-9]+\.[0-9]+$` check.
fn is_stable_ref(value: &str) -> bool {
    let value = value.strip_prefix("refs/").unwrap_or(value);
    let value = value
        .strip_prefix("tags/")
        .or_else(|| value.strip_prefix("heads/"))
        .unwrap_or(value);
    let mut components = value.split('.');
    let valid = |component: &str| {
        !component.is_empty() && component.bytes().all(|byte| byte.is_ascii_digit())
    };
    let (Some(major), Some(minor), Some(patch), None) = (
        components.next(),
        components.next(),
        components.next(),
        components.next(),
    ) else {
        return false;
    };
    valid(major) && valid(minor) && valid(patch)
}
