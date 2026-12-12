//! Save-state slots with thumbnails, the way mGBA's Qt frontend presents them.
//!
//! A slot `N` is three files next to the cartridge:
//!
//! - `<rom>.ssN`: the serialised machine, unchanged from the earlier frontend.
//! - `<rom>.ssN.png`: the framebuffer at the moment the state was written.
//! - `<rom>.ssN.meta`: a tiny text sidecar with the timestamp, platform, state size and
//!   thumbnail dimensions.
//!
//! The sidecar is optional when browsing: a slot whose state file exists is listed even if the
//! metadata or the thumbnail is missing or corrupt, so old states and half-written files still
//! show up (and can be deleted) instead of disappearing from the browser.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::emulator::{Emulator, PlatformKind, write_png};

/// How many state slots the browser offers (`0..=9`).
pub const SLOTS: u8 = 10;

/// The three files that make up one slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotPaths {
    /// Serialised machine (`<rom>.ssN`).
    pub state: PathBuf,
    /// Framebuffer thumbnail (`<rom>.ssN.png`).
    pub thumbnail: PathBuf,
    /// Timestamp/platform/size sidecar (`<rom>.ssN.meta`).
    pub metadata: PathBuf,
}

impl SlotPaths {
    /// The paths for `slot` next to `rom`.
    #[must_use]
    pub fn for_rom(rom: &Path, slot: u8) -> Self {
        Self {
            state: rom.with_extension(format!("ss{slot}")),
            thumbnail: rom.with_extension(format!("ss{slot}.png")),
            metadata: rom.with_extension(format!("ss{slot}.meta")),
        }
    }
}

/// The platform that produced a state, stored in the sidecar as `gb` or `gba`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatePlatform {
    /// Game Boy / Game Boy Color.
    Gb,
    /// Game Boy Advance.
    Gba,
}

impl StatePlatform {
    /// The sidecar token.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Gb => "gb",
            Self::Gba => "gba",
        }
    }

    /// The label shown in the slot browser.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Gb => "Game Boy",
            Self::Gba => "Game Boy Advance",
        }
    }

    /// The platform token for a loaded machine.
    #[must_use]
    pub const fn from_kind(kind: PlatformKind) -> Self {
        match kind {
            PlatformKind::Gb => Self::Gb,
            PlatformKind::Gba => Self::Gba,
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "gb" => Some(Self::Gb),
            "gba" => Some(Self::Gba),
            _ => None,
        }
    }
}

/// The contents of a `<rom>.ssN.meta` sidecar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metadata {
    /// Slot number (`0..=9`).
    pub slot: u8,
    /// Unix timestamp, in seconds, when the state was written.
    pub timestamp: u64,
    /// Machine that produced the state.
    pub platform: StatePlatform,
    /// Size of `<rom>.ssN` in bytes.
    pub state_size: u64,
    /// Thumbnail width in pixels.
    pub width: u32,
    /// Thumbnail height in pixels.
    pub height: u32,
}

impl Metadata {
    /// The sidecar text (`mgba-ui-state 1` header plus `key=value` lines).
    #[must_use]
    pub fn to_text(self) -> String {
        format!(
            "mgba-ui-state 1\nslot={}\ntimestamp={}\nplatform={}\nsize={}\nwidth={}\nheight={}\n",
            self.slot,
            self.timestamp,
            self.platform.key(),
            self.state_size,
            self.width,
            self.height
        )
    }

    /// Parses sidecar text, rejecting unknown versions and malformed required fields.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        if lines.next().map(str::trim) != Some("mgba-ui-state 1") {
            return Err("not an mgba-ui state sidecar (missing version header)".to_owned());
        }
        let mut slot = None;
        let mut timestamp = None;
        let mut platform = None;
        let mut state_size = None;
        let mut width = None;
        let mut height = None;
        for line in lines {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "slot" => slot = value.parse::<u8>().ok(),
                "timestamp" => timestamp = value.parse::<u64>().ok(),
                "platform" => platform = StatePlatform::parse(value),
                "size" => state_size = value.parse::<u64>().ok(),
                "width" => width = value.parse::<u32>().ok(),
                "height" => height = value.parse::<u32>().ok(),
                _ => {}
            }
        }
        Ok(Self {
            slot: slot.ok_or_else(|| "the sidecar has no slot".to_owned())?,
            timestamp: timestamp.ok_or_else(|| "the sidecar has no timestamp".to_owned())?,
            platform: platform.ok_or_else(|| "the sidecar has no platform".to_owned())?,
            state_size: state_size.ok_or_else(|| "the sidecar has no size".to_owned())?,
            width: width.ok_or_else(|| "the sidecar has no width".to_owned())?,
            height: height.ok_or_else(|| "the sidecar has no height".to_owned())?,
        })
    }

    /// Reads and parses a sidecar from disk.
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        Self::parse(&text).map_err(|error| format!("{}: {error}", path.display()))
    }
}

/// One slot as the browser sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotInfo {
    /// Slot number.
    pub slot: u8,
    /// The slot's three paths.
    pub paths: SlotPaths,
    /// Size of the state file; `None` means the slot is empty.
    pub state_size: Option<u64>,
    /// Parsed sidecar, when one exists and is valid.
    pub metadata: Option<Metadata>,
    /// Whether a sidecar exists but could not be parsed.
    pub metadata_error: bool,
    /// Sidecar timestamp, falling back to the state file's modification time.
    pub timestamp: Option<u64>,
    /// Size of the thumbnail file, when it exists.
    pub thumbnail_size: Option<u64>,
}

impl SlotInfo {
    /// Whether the slot holds a state.
    #[must_use]
    pub const fn occupied(&self) -> bool {
        self.state_size.is_some()
    }
}

/// Scans all ten slots next to `rom`, whether or not they exist.
#[must_use]
pub fn scan(rom: &Path) -> Vec<SlotInfo> {
    (0..SLOTS)
        .map(|slot| scan_slot(SlotPaths::for_rom(rom, slot)))
        .collect()
}

fn scan_slot(paths: SlotPaths) -> SlotInfo {
    let state_size = std::fs::metadata(&paths.state).ok().map(|meta| meta.len());
    let (metadata, metadata_error) = match std::fs::read_to_string(&paths.metadata) {
        Ok(text) => match Metadata::parse(&text) {
            Ok(metadata) if metadata.slot == paths_slot(&paths) => (Some(metadata), false),
            Ok(_) => (None, true),
            Err(_) => (None, true),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (None, false),
        Err(_) => (None, true),
    };
    let timestamp = metadata
        .as_ref()
        .map(|metadata| metadata.timestamp)
        .or_else(|| {
            std::fs::metadata(&paths.state)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_secs())
        });
    let thumbnail_size = std::fs::metadata(&paths.thumbnail)
        .ok()
        .map(|meta| meta.len());
    SlotInfo {
        slot: paths_slot(&paths),
        paths,
        state_size,
        metadata,
        metadata_error,
        timestamp,
        thumbnail_size,
    }
}

/// Recovers the slot number from `<rom>.ssN[.ext]`, for scan validation.
fn paths_slot(paths: &SlotPaths) -> u8 {
    paths
        .state
        .extension()
        .and_then(|extension| extension.to_str())
        .and_then(|extension| extension.strip_prefix("ss"))
        .and_then(|slot| slot.parse().ok())
        .unwrap_or(0)
}

/// Writes slot `slot`: the state, its framebuffer thumbnail and the metadata sidecar.
///
/// A state that cannot produce a thumbnail is still saved, and the stale thumbnail (if any) is
/// removed, so the browser never shows an older frame for the new state.
pub fn save(rom: &Path, slot: u8, emulator: &mut Emulator) -> Result<SlotInfo, String> {
    let paths = SlotPaths::for_rom(rom, slot);
    let state = emulator.save_state();
    if state.is_empty() {
        return Err("the core produced an empty save state".to_owned());
    }
    std::fs::write(&paths.state, &state)
        .map_err(|error| format!("cannot write {}: {error}", paths.state.display()))?;

    let (width, height) = emulator.screen_size();
    let mut frame = vec![0u32; width * height];
    let thumbnail = if emulator.copy_screen(&mut frame, width, height) {
        write_png(&paths.thumbnail, &frame, width, height)
    } else {
        Err("the renderer produced no framebuffer".to_owned())
    };
    if let Err(error) = &thumbnail {
        let _ = std::fs::remove_file(&paths.thumbnail);
        // Keep going: the state and its metadata are still useful without a picture.
        eprintln!(
            "mgba-ui: slot {slot} thumbnail: {error} ({})",
            paths.thumbnail.display()
        );
    }

    let metadata = Metadata {
        slot,
        timestamp: now(),
        platform: StatePlatform::from_kind(emulator.kind()),
        state_size: state.len() as u64,
        width: width as u32,
        height: height as u32,
    };
    std::fs::write(&paths.metadata, metadata.to_text())
        .map_err(|error| format!("cannot write {}: {error}", paths.metadata.display()))?;

    let info = scan_slot(paths);
    if let Err(error) = thumbnail {
        return Err(format!(
            "slot {slot} state saved, but its thumbnail failed: {error}"
        ));
    }
    Ok(info)
}

/// Reads slot `slot` into `emulator`. The returned value is the number of state bytes loaded.
pub fn load(rom: &Path, slot: u8, emulator: &mut Emulator) -> Result<u64, String> {
    let paths = SlotPaths::for_rom(rom, slot);
    let state = std::fs::read(&paths.state)
        .map_err(|error| format!("cannot read {}: {error}", paths.state.display()))?;
    if !emulator.load_state(&state) {
        return Err(format!(
            "{} is not a valid save state ({} bytes)",
            paths.state.display(),
            state.len()
        ));
    }
    Ok(state.len() as u64)
}

/// Writes the machine's state to an arbitrary file (`File > Save state file…`).
///
/// Returns the number of bytes written. Unlike a slot this is a bare state image: no thumbnail
/// or sidecar, because the file can live anywhere and is not part of the slot browser.
pub fn save_file(path: &Path, emulator: &mut Emulator) -> Result<u64, String> {
    let state = emulator.save_state();
    if state.is_empty() {
        return Err("the core produced an empty save state".to_owned());
    }
    std::fs::write(path, &state)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    Ok(state.len() as u64)
}

/// Reads an arbitrary state file back into the machine (`File > Load state file…`).
///
/// Returns the number of bytes loaded.
pub fn load_file(path: &Path, emulator: &mut Emulator) -> Result<u64, String> {
    let state =
        std::fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if !emulator.load_state(&state) {
        return Err(format!(
            "{} is not a valid save state ({} bytes)",
            path.display(),
            state.len()
        ));
    }
    Ok(state.len() as u64)
}

/// Deletes the state, thumbnail and sidecar of `slot`.
pub fn delete(rom: &Path, slot: u8) -> Result<(), String> {
    let paths = SlotPaths::for_rom(rom, slot);
    let mut removed = false;
    for path in [&paths.state, &paths.thumbnail, &paths.metadata] {
        match std::fs::remove_file(path) {
            Ok(()) => removed = true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!("cannot delete {}: {error}", path.display()));
            }
        }
    }
    if removed {
        Ok(())
    } else {
        Err(format!("slot {slot} is already empty"))
    }
}

/// `YYYY-MM-DD HH:MM:SS UTC` for a Unix timestamp.
#[must_use]
pub fn format_timestamp(timestamp: Option<u64>) -> String {
    let Some(seconds) = timestamp else {
        return "time unknown".to_owned();
    };
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 to a proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = (days - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// A compact byte count (`512 B`, `1.2 MiB`).
#[must_use]
pub fn format_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Runs the save-state smoke check against a real machine and a throwaway ROM prefix.
///
/// It saves slot 0, decodes the thumbnail and compares every pixel with the framebuffer,
/// round-trips the sidecar, confirms the browser model lists the slot, loads it back, checks
/// that a corrupt thumbnail is rejected without disturbing the listing, and deletes the slot.
pub fn smoke(rom: &Path, emulator: &mut Emulator) -> Result<(), String> {
    let (width, height) = emulator.screen_size();
    let mut frame = vec![0u32; width * height];
    if !emulator.copy_screen(&mut frame, width, height) {
        return Err("the renderer produced no framebuffer before the state save".to_owned());
    }
    let base = rom.to_path_buf();
    let slot = 0u8;
    let paths = SlotPaths::for_rom(&base, slot);
    let result = (|| {
        let info = save(&base, slot, emulator)?;
        if info.state_size != std::fs::metadata(&paths.state).ok().map(|meta| meta.len()) {
            return Err("the scanned slot size differs from the state file".to_owned());
        }
        let preview = crate::preview::Preview::load(&paths.thumbnail)
            .map_err(|error| format!("the state thumbnail did not decode: {error}"))?;
        if preview.size() != (width, height) {
            return Err(format!(
                "the state thumbnail decoded {:?} instead of {width}x{height}",
                preview.size()
            ));
        }
        // The GBA renderer carries internal priority/window flags in the high byte; the PNG
        // stores the visible 24 bits, which is also what the GUI textures draw.
        let visible: Vec<u32> = frame.iter().map(|pixel| pixel & 0x00FF_FFFF).collect();
        if preview.pixels() != visible.as_slice() {
            return Err("the state thumbnail pixels differ from the framebuffer".to_owned());
        }
        let metadata = Metadata::read(&paths.metadata)?;
        let expected = Metadata {
            slot,
            timestamp: info
                .metadata
                .as_ref()
                .ok_or_else(|| "the saved slot has no metadata".to_owned())?
                .timestamp,
            platform: StatePlatform::from_kind(emulator.kind()),
            state_size: std::fs::metadata(&paths.state)
                .map(|meta| meta.len())
                .map_err(|error| format!("cannot stat {}: {error}", paths.state.display()))?,
            width: width as u32,
            height: height as u32,
        };
        if metadata != expected {
            return Err(format!(
                "the state metadata round trip changed the sidecar: {metadata:?} vs {expected:?}"
            ));
        }
        let slots = scan(&base);
        if slots.len() != SLOTS as usize {
            return Err(format!(
                "the browser scanned {} slots, expected {SLOTS}",
                slots.len()
            ));
        }
        let listed = &slots[slot as usize];
        if !listed.occupied()
            || listed.metadata != Some(metadata)
            || listed.thumbnail_size.is_none()
        {
            return Err("the slot browser model does not list the saved slot".to_owned());
        }
        load(&base, slot, emulator)?;

        // A corrupt thumbnail must fail to decode, while the slot still lists as occupied.
        std::fs::write(&paths.thumbnail, b"not a png")
            .map_err(|error| format!("cannot corrupt {}: {error}", paths.thumbnail.display()))?;
        if crate::preview::Preview::load(&paths.thumbnail).is_ok() {
            return Err("a corrupt state thumbnail decoded successfully".to_owned());
        }
        let listed = &scan(&base)[slot as usize];
        if !listed.occupied() || listed.thumbnail_size.is_none() {
            return Err("a corrupt thumbnail hid the slot from the browser".to_owned());
        }

        delete(&base, slot)?;
        for path in [&paths.state, &paths.thumbnail, &paths.metadata] {
            if path.exists() {
                return Err(format!("deleting the slot left {} behind", path.display()));
            }
        }
        println!(
            "state thumbnails: {width}x{height} PNG decode + metadata round trip + \
             browser scan + delete ok"
        );
        Ok(())
    })();
    for path in [&paths.state, &paths.thumbnail, &paths.metadata] {
        let _ = std::fs::remove_file(path);
    }
    result
}
