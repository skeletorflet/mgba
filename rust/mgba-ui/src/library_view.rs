//! ROM library: a SQLite catalog of cartridges found under a directory, with a list/grid
//! browser.
//!
//! The index lives in the frontend's config directory (`library.sqlite3`) and stores
//! `path`, `title`, `code`, `platform`, `size`, `crc32`, `mtime` and a `missing` flag per ROM.
//! Scanning walks the chosen directory recursively, keeps `.gba`, `.gb` and `.gbc` files, reads
//! the cartridge header and checksums the image with the ported `library` crate. The same path
//! is never indexed twice (the SQLite `path` column is unique), while rescans refresh metadata
//! and re-evaluate whether each file still exists.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use eframe::egui;
use library::crc32;
use rusqlite::{Connection, OptionalExtension, params};

use crate::settings;

/// One cartridge found by a directory scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedRom {
    pub path: PathBuf,
    pub title: String,
    pub code: String,
    pub platform: RomPlatform,
    pub size: u64,
    /// CRC32 of the whole image, using the ported `library::crc32`.
    pub crc32: u32,
    /// File modification time in seconds since the Unix epoch (`0` when unavailable).
    pub mtime: u64,
}

/// A catalog row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogEntry {
    pub id: i64,
    pub path: PathBuf,
    pub title: String,
    pub code: String,
    pub platform: RomPlatform,
    pub size: u64,
    pub crc32: u32,
    pub mtime: u64,
    pub missing: bool,
}

/// The platform of an indexed cartridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RomPlatform {
    Gba,
    Gb,
}

impl RomPlatform {
    /// Parses the extension spelling.
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "gba" => Some(Self::Gba),
            "gb" | "gbc" => Some(Self::Gb),
            _ => None,
        }
    }

    /// The stored token (`gba` or `gb`).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Gba => "gba",
            Self::Gb => "gb",
        }
    }

    /// The menu label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Gba => "Game Boy Advance",
            Self::Gb => "Game Boy",
        }
    }

    fn from_token(token: &str) -> Self {
        match token {
            "gba" => Self::Gba,
            _ => Self::Gb,
        }
    }
}

/// A catalog query.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    /// Case-insensitive text matched against title, code and path.
    pub search: String,
    /// Restrict to one platform.
    pub platform: Option<RomPlatform>,
    /// Show only entries whose file disappeared.
    pub missing_only: bool,
}

/// The path of the SQLite catalogue in the frontend config directory.
#[must_use]
pub fn database_path() -> PathBuf {
    settings::config_dir().join("library.sqlite3")
}

/// Scans `root` recursively and returns every supported cartridge it can read.
///
/// Unreadable directories and files are skipped; the scan is best-effort, like the Qt folder
/// scanner.
#[must_use]
pub fn scan_directory(root: &Path) -> Vec<ScannedRom> {
    let mut found = Vec::new();
    scan_into(root, &mut found);
    found.sort_by(|left, right| left.path.cmp(&right.path));
    found
}

fn scan_into(directory: &Path, found: &mut Vec<ScannedRom>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            scan_into(&path, found);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        if RomPlatform::from_extension(extension).is_none() {
            continue;
        }
        if let Ok(rom) = scan_file(&path) {
            found.push(rom);
        }
    }
}

/// Probes one file: header fields, size, CRC32 and modification time.
pub fn scan_file(path: &Path) -> Result<ScannedRom, String> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .ok_or_else(|| format!("{} has no extension", path.display()))?;
    let platform = RomPlatform::from_extension(extension)
        .ok_or_else(|| format!("{} is not a .gba/.gb/.gbc file", path.display()))?;
    let bytes =
        std::fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("cannot stat {}: {error}", path.display()))?;
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| elapsed.as_secs());
    let (title, code) = header_fields(&bytes, platform);
    Ok(ScannedRom {
        path: path.to_path_buf(),
        title,
        code,
        platform,
        size: metadata.len(),
        crc32: crc32(&bytes),
        mtime,
    })
}

/// Reads the cartridge title and product code from the header.
fn header_fields(bytes: &[u8], platform: RomPlatform) -> (String, String) {
    match platform {
        RomPlatform::Gba => {
            let title = bytes.get(0xA0..0xAC).map_or_else(String::new, text);
            let code = bytes.get(0xAC..0xB0).map_or_else(String::new, text);
            (fallback_title(&title, bytes, 0xA0..0xAC), code)
        }
        RomPlatform::Gb => {
            // The CGB flag lives at 0x143 and shortens the title by one byte.
            let end = if bytes.get(0x143).is_some_and(|flag| *flag != 0) {
                0x143
            } else {
                0x144
            };
            let title = bytes.get(0x134..end).map_or_else(String::new, text);
            let code = bytes.get(0x13F..0x143).map_or(String::new(), text);
            (fallback_title(&title, bytes, 0x134..end), code)
        }
    }
}

fn text(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

fn fallback_title(title: &str, bytes: &[u8], range: std::ops::Range<usize>) -> String {
    if !title.is_empty() {
        return title.to_owned();
    }
    bytes.get(range).map_or_else(
        || "Unknown".to_owned(),
        |bytes| format!("Unknown ({:08x})", crc32(bytes)),
    )
}

/// One scan's result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanSummary {
    /// ROMs found on disk.
    pub found: usize,
    /// Rows inserted for the first time.
    pub added: usize,
    /// Existing rows whose metadata was refreshed.
    pub updated: usize,
    /// Rows whose file is currently missing.
    pub missing: usize,
}

/// The SQLite catalogue.
pub struct Catalog {
    connection: Connection,
}

impl Catalog {
    /// Opens (or creates) the catalogue at `path`.
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        let connection = Connection::open(path)
            .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
        Self::from_connection(connection)
    }

    /// Opens an in-memory catalogue (used by the unit tests).
    #[cfg(test)]
    pub fn in_memory() -> Result<Self, String> {
        let connection = Connection::open_in_memory()
            .map_err(|error| format!("cannot open an in-memory catalogue: {error}"))?;
        Self::from_connection(connection)
    }

    fn from_connection(connection: Connection) -> Result<Self, String> {
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS roms (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT NOT NULL UNIQUE,
                    title TEXT NOT NULL,
                    code TEXT NOT NULL,
                    platform TEXT NOT NULL,
                    size INTEGER NOT NULL,
                    crc32 INTEGER NOT NULL,
                    mtime INTEGER NOT NULL,
                    missing INTEGER NOT NULL DEFAULT 0
                );",
            )
            .map_err(|error| format!("cannot create the ROM catalogue: {error}"))?;
        Ok(Self { connection })
    }

    /// Inserts or refreshes one ROM; returns `true` when the row is new.
    pub fn insert(&mut self, rom: &ScannedRom) -> Result<bool, String> {
        let path = rom.path.to_string_lossy().into_owned();
        let existing: Option<i64> = self
            .connection
            .query_row(
                "SELECT id FROM roms WHERE path = ?1",
                params![path],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| format!("cannot query the ROM catalogue: {error}"))?;
        self.connection
            .execute(
                "INSERT INTO roms (path, title, code, platform, size, crc32, mtime, missing)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)
                 ON CONFLICT(path) DO UPDATE SET
                    title = excluded.title,
                    code = excluded.code,
                    platform = excluded.platform,
                    size = excluded.size,
                    crc32 = excluded.crc32,
                    mtime = excluded.mtime,
                    missing = 0",
                params![
                    path,
                    rom.title,
                    rom.code,
                    rom.platform.key(),
                    rom.size as i64,
                    rom.crc32,
                    rom.mtime as i64
                ],
            )
            .map_err(|error| format!("cannot index {}: {error}", rom.path.display()))?;
        Ok(existing.is_none())
    }

    /// Scans `root` and folds the result into the catalogue.
    pub fn scan_into(&mut self, root: &Path) -> Result<ScanSummary, String> {
        let scanned = scan_directory(root);
        let mut summary = ScanSummary {
            found: scanned.len(),
            ..ScanSummary::default()
        };
        for rom in &scanned {
            if self.insert(rom)? {
                summary.added += 1;
            } else {
                summary.updated += 1;
            }
        }
        summary.missing = self.refresh_missing()?;
        Ok(summary)
    }

    /// Re-checks every indexed path and stores whether it still exists.
    ///
    /// Returns the number of entries whose file is missing.
    pub fn refresh_missing(&mut self) -> Result<usize, String> {
        let rows: Vec<(i64, String)> = {
            let mut statement = self
                .connection
                .prepare("SELECT id, path FROM roms")
                .map_err(|error| format!("cannot query the ROM catalogue: {error}"))?;
            let rows = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(|error| format!("cannot query the ROM catalogue: {error}"))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|error| format!("cannot read the ROM catalogue: {error}"))?
        };
        let mut missing = 0usize;
        for (id, path) in rows {
            let absent = !Path::new(&path).is_file();
            if absent {
                missing += 1;
            }
            self.connection
                .execute(
                    "UPDATE roms SET missing = ?1 WHERE id = ?2",
                    params![i64::from(absent), id],
                )
                .map_err(|error| format!("cannot update the ROM catalogue: {error}"))?;
        }
        Ok(missing)
    }

    /// Lists the catalogue, filtered and ordered by title then path.
    pub fn list(&self, filter: &Filter) -> Result<Vec<CatalogEntry>, String> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT id, path, title, code, platform, size, crc32, mtime, missing
                 FROM roms ORDER BY title COLLATE NOCASE, path COLLATE NOCASE",
            )
            .map_err(|error| format!("cannot query the ROM catalogue: {error}"))?;
        let rows = statement
            .query_map([], |row| {
                Ok(CatalogEntry {
                    id: row.get(0)?,
                    path: PathBuf::from(row.get::<_, String>(1)?),
                    title: row.get(2)?,
                    code: row.get(3)?,
                    platform: RomPlatform::from_token(&row.get::<_, String>(4)?),
                    size: row.get::<_, i64>(5)? as u64,
                    crc32: row.get(6)?,
                    mtime: row.get::<_, i64>(7)? as u64,
                    missing: row.get::<_, i64>(8)? != 0,
                })
            })
            .map_err(|error| format!("cannot query the ROM catalogue: {error}"))?;
        let needle = filter.search.trim().to_ascii_lowercase();
        let mut entries = Vec::new();
        for row in rows {
            let entry = row.map_err(|error| format!("cannot read the ROM catalogue: {error}"))?;
            if let Some(platform) = filter.platform
                && entry.platform != platform
            {
                continue;
            }
            if filter.missing_only && !entry.missing {
                continue;
            }
            if !needle.is_empty() {
                let haystack = format!(
                    "{} {} {}",
                    entry.title,
                    entry.code,
                    entry.path.to_string_lossy()
                )
                .to_ascii_lowercase();
                if !haystack.contains(&needle) {
                    continue;
                }
            }
            entries.push(entry);
        }
        Ok(entries)
    }

    /// Removes one indexed row.
    pub fn remove(&mut self, id: i64) -> Result<(), String> {
        self.connection
            .execute("DELETE FROM roms WHERE id = ?1", params![id])
            .map_err(|error| format!("cannot remove the catalogue entry: {error}"))?;
        Ok(())
    }

    /// The number of indexed rows.
    pub fn count(&self) -> Result<usize, String> {
        self.connection
            .query_row("SELECT COUNT(*) FROM roms", [], |row| row.get::<_, i64>(0))
            .map(|count| count as usize)
            .map_err(|error| format!("cannot count the ROM catalogue: {error}"))
    }
}

/// The `File > ROM library…` window.
pub struct LibraryView {
    /// Whether the window is open.
    pub open: bool,
    /// The scanned root, persisted as `libraryRoot`.
    pub root: Option<PathBuf>,
    /// Whether the grid layout is active, persisted as `libraryGrid`.
    pub grid: bool,
    catalog: Option<Catalog>,
    entries: Vec<CatalogEntry>,
    search: String,
    platform: Option<RomPlatform>,
    missing_only: bool,
    selected: Option<i64>,
    message: Option<String>,
    /// A ROM the user launched; taken by the application after the window closes.
    launch: Option<PathBuf>,
    /// Whether the catalogue needs a reload on the next frame.
    dirty: bool,
}

impl Default for LibraryView {
    fn default() -> Self {
        Self {
            open: false,
            root: None,
            grid: false,
            catalog: None,
            entries: Vec::new(),
            search: String::new(),
            platform: None,
            missing_only: false,
            selected: None,
            message: None,
            launch: None,
            dirty: true,
        }
    }
}

impl LibraryView {
    /// Opens the window, creating the catalogue on first use.
    pub fn open_window(&mut self) {
        self.open = true;
        self.dirty = true;
    }

    fn ensure_catalog(&mut self) {
        if self.catalog.is_some() {
            return;
        }
        match Catalog::open(&database_path()) {
            Ok(catalog) => self.catalog = Some(catalog),
            Err(message) => {
                self.message = Some(message);
                return;
            }
        }
        if let Some(root) = self.root.clone() {
            self.scan(&root);
        }
    }

    fn reload(&mut self) {
        let Some(catalog) = self.catalog.as_ref() else {
            return;
        };
        let filter = Filter {
            search: self.search.clone(),
            platform: self.platform,
            missing_only: self.missing_only,
        };
        match catalog.list(&filter) {
            Ok(entries) => {
                if let Some(selected) = self.selected
                    && !entries.iter().any(|entry| entry.id == selected)
                {
                    self.selected = None;
                }
                self.entries = entries;
            }
            Err(message) => self.message = Some(message),
        }
    }

    /// Scans `root`, stores it and refreshes the list.
    pub fn scan(&mut self, root: &Path) {
        self.ensure_catalog();
        self.root = Some(root.to_path_buf());
        self.message = None;
        let Some(catalog) = self.catalog.as_mut() else {
            return;
        };
        match catalog.scan_into(root) {
            Ok(summary) => {
                self.message = Some(format!(
                    "{} ROM(s): {} new, {} refreshed, {} missing",
                    summary.found, summary.added, summary.updated, summary.missing
                ));
                self.reload();
            }
            Err(message) => self.message = Some(message),
        }
    }

    fn rescan(&mut self) {
        let Some(root) = self.root.clone() else {
            self.message = Some("Scan a folder first".to_owned());
            return;
        };
        self.scan(&root);
    }

    /// Draws the window and returns a ROM to launch, if one was double-clicked or chosen.
    pub fn window(&mut self, ctx: &egui::Context) -> Option<PathBuf> {
        if !self.open {
            return None;
        }
        self.ensure_catalog();
        if self.dirty {
            self.dirty = false;
            self.reload();
        }
        let mut open = self.open;
        egui::Window::new("ROM library")
            .open(&mut open)
            .default_size([720.0, 520.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Scan folder…").clicked()
                        && let Some(directory) = rfd::FileDialog::new().pick_folder()
                    {
                        self.scan(&directory);
                    }
                    if ui.button("Rescan").clicked() {
                        self.rescan();
                    }
                    let can_remove = self.selected.is_some();
                    if ui
                        .add_enabled(can_remove, egui::Button::new("Remove"))
                        .on_disabled_hover_text("select an entry first")
                        .clicked()
                        && let Some(id) = self.selected.take()
                        && let Some(catalog) = self.catalog.as_mut()
                    {
                        match catalog.remove(id) {
                            Ok(()) => self.reload(),
                            Err(message) => self.message = Some(message),
                        }
                    }
                    ui.separator();
                    ui.selectable_value(&mut self.grid, false, "List");
                    ui.selectable_value(&mut self.grid, true, "Grid");
                });
                ui.horizontal(|ui| {
                    ui.label("Search:");
                    if ui
                        .add(egui::TextEdit::singleline(&mut self.search).desired_width(220.0))
                        .changed()
                    {
                        self.dirty = true;
                    }
                    egui::ComboBox::from_id_salt("library_platform")
                        .selected_text(self.platform.map_or("All platforms", RomPlatform::label))
                        .show_ui(ui, |ui| {
                            let mut changed = false;
                            if ui
                                .selectable_label(self.platform.is_none(), "All platforms")
                                .clicked()
                            {
                                self.platform = None;
                                changed = true;
                            }
                            for platform in [RomPlatform::Gba, RomPlatform::Gb] {
                                if ui
                                    .selectable_label(
                                        self.platform == Some(platform),
                                        platform.label(),
                                    )
                                    .clicked()
                                {
                                    self.platform = Some(platform);
                                    changed = true;
                                }
                            }
                            if changed {
                                self.dirty = true;
                            }
                        });
                    if ui
                        .checkbox(&mut self.missing_only, "Missing only")
                        .changed()
                    {
                        self.dirty = true;
                    }
                    if let Some(root) = self.root.as_deref() {
                        ui.small(root.display().to_string());
                    }
                });
                if let Some(message) = self.message.as_deref() {
                    ui.small(message);
                }
                ui.separator();
                if self.entries.is_empty() {
                    ui.label("No ROMs indexed. Scan a folder that holds .gba, .gb or .gbc files.");
                    return;
                }
                let mut launch = None;
                if self.grid {
                    ui.horizontal_wrapped(|ui| {
                        for entry in &self.entries {
                            let selected = self.selected == Some(entry.id);
                            let label = format!(
                                "{}\n{} · {}",
                                if entry.title.is_empty() {
                                    file_name(&entry.path)
                                } else {
                                    entry.title.clone()
                                },
                                entry.platform.key().to_ascii_uppercase(),
                                crate::states::format_size(entry.size)
                            );
                            let color = if entry.missing {
                                egui::Color32::LIGHT_RED
                            } else {
                                ui.visuals().text_color()
                            };
                            let response = ui.add_sized(
                                [180.0, 64.0],
                                egui::Button::new(egui::RichText::new(label).color(color))
                                    .selected(selected),
                            );
                            if response.clicked() {
                                self.selected = Some(entry.id);
                            }
                            if response.double_clicked() && !entry.missing {
                                self.selected = Some(entry.id);
                                launch = Some(entry.path.clone());
                            }
                            response.on_hover_text(entry.path.display().to_string());
                        }
                    });
                } else {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for entry in &self.entries {
                                let selected = self.selected == Some(entry.id);
                                let title = if entry.title.is_empty() {
                                    file_name(&entry.path)
                                } else {
                                    entry.title.clone()
                                };
                                let label = format!(
                                    "{title}  [{}]  {}",
                                    entry.platform.key().to_ascii_uppercase(),
                                    entry.path.display()
                                );
                                let color = if entry.missing {
                                    egui::Color32::LIGHT_RED
                                } else {
                                    ui.visuals().text_color()
                                };
                                let response = ui.selectable_label(
                                    selected,
                                    egui::RichText::new(label).color(color),
                                );
                                if response.clicked() {
                                    self.selected = Some(entry.id);
                                }
                                if response.double_clicked() && !entry.missing {
                                    self.selected = Some(entry.id);
                                    launch = Some(entry.path.clone());
                                }
                            }
                        });
                }
                if let Some(entry) = self
                    .selected
                    .and_then(|id| self.entries.iter().find(|entry| entry.id == id))
                {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(format!(
                            "{} · {} · {} bytes · crc32 {:08x}",
                            entry.title,
                            entry.platform.label(),
                            entry.size,
                            entry.crc32
                        ));
                        if ui
                            .add_enabled(!entry.missing, egui::Button::new("Launch"))
                            .clicked()
                        {
                            launch = Some(entry.path.clone());
                        }
                    });
                    ui.small(entry.path.display().to_string());
                }
                if let Some(path) = launch.take() {
                    self.launch = Some(path);
                }
            });
        self.open = open;
        self.launch.take()
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Smoke check: scan a directory holding a copy of the running ROM, index it, rescans for
/// de-duplication, queries, and flags the file when it disappears.
pub fn smoke(rom: &Path) -> Result<(), String> {
    let extension = rom
        .extension()
        .and_then(|extension| extension.to_str())
        .ok_or_else(|| format!("{} has no extension", rom.display()))?;
    let platform = RomPlatform::from_extension(extension)
        .ok_or_else(|| format!("{} is not a supported ROM", rom.display()))?;
    let directory = unique_temp_dir();
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
    let copy = directory.join(format!("smoke.{extension}"));
    std::fs::copy(rom, &copy).map_err(|error| format!("cannot copy {}: {error}", rom.display()))?;
    let nested = directory.join("nested");
    std::fs::create_dir_all(&nested)
        .map_err(|error| format!("cannot create {}: {error}", nested.display()))?;
    let nested_copy = nested.join(format!("smoke2.{extension}"));
    std::fs::copy(rom, &nested_copy)
        .map_err(|error| format!("cannot copy {}: {error}", rom.display()))?;

    let scanned = scan_directory(&directory);
    if scanned.len() != 2 {
        return Err(format!(
            "library scan found {} ROMs, expected 2",
            scanned.len()
        ));
    }
    if scanned
        .iter()
        .any(|rom| rom.platform != platform || rom.size == 0)
    {
        return Err("library scan stored the wrong platform or size".to_owned());
    }

    let db = directory.join("catalog.sqlite3");
    let mut catalog = Catalog::open(&db)?;
    let first = catalog.scan_into(&directory)?;
    if first.added != 2 || catalog.count()? != 2 {
        return Err(format!(
            "library insert indexed {} rows ({} new), expected 2",
            catalog.count()?,
            first.added
        ));
    }
    let second = catalog.scan_into(&directory)?;
    if second.added != 0 || catalog.count()? != 2 {
        return Err(format!(
            "library rescan duplicated rows: {} indexed, {} new",
            catalog.count()?,
            second.added
        ));
    }
    let filter = Filter {
        search: "smoke".to_owned(),
        platform: Some(platform),
        missing_only: false,
    };
    let matches = catalog.list(&filter)?;
    if matches.len() != 2 {
        return Err(format!(
            "library query matched {} entries, expected 2",
            matches.len()
        ));
    }
    if matches.iter().any(|entry| entry.missing) {
        return Err("library marked a present file missing".to_owned());
    }

    std::fs::remove_file(&copy)
        .map_err(|error| format!("cannot remove {}: {error}", copy.display()))?;
    let missing = catalog.refresh_missing()?;
    if missing != 1 {
        return Err(format!(
            "library refresh reported {missing} missing files, expected 1"
        ));
    }
    let missing_filter = Filter {
        search: String::new(),
        platform: None,
        missing_only: true,
    };
    let missing_rows = catalog.list(&missing_filter)?;
    if missing_rows.len() != 1 || !missing_rows[0].path.ends_with(&copy) {
        return Err("library did not list the removed file as missing".to_owned());
    }
    println!("library: scanned 2 ROMs, deduplicated rescan, query matched 2, 1 missing flagged");
    drop(catalog);
    let _ = std::fs::remove_dir_all(&directory);
    Ok(())
}

fn unique_temp_dir() -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    std::env::temp_dir().join(format!("mgba-ui-library-{}-{stamp}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_gba(path: &Path, title: &[u8], code: &[u8]) {
        let mut bytes = vec![0u8; 0x200];
        let end = title.len().min(12);
        bytes[0xA0..0xA0 + end].copy_from_slice(&title[..end]);
        let end = code.len().min(4);
        bytes[0xAC..0xAC + end].copy_from_slice(&code[..end]);
        std::fs::write(path, bytes).unwrap();
    }

    fn write_gb(path: &Path, title: &[u8]) {
        let mut bytes = vec![0u8; 0x200];
        let end = title.len().min(16);
        bytes[0x134..0x134 + end].copy_from_slice(&title[..end]);
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn scans_headers_and_deduplicates() {
        let directory = unique_temp_dir();
        std::fs::create_dir_all(&directory).unwrap();
        write_gba(&directory.join("one.gba"), b"TESTGAME", b"AGFE");
        write_gb(&directory.join("two.gb"), b"POCKET");
        write_gb(&directory.join("three.gbc"), b"COLOR");
        std::fs::write(directory.join("notes.txt"), b"not a rom").unwrap();

        let scanned = scan_directory(&directory);
        assert_eq!(scanned.len(), 3);
        let gba = scanned
            .iter()
            .find(|rom| rom.platform == RomPlatform::Gba)
            .unwrap();
        assert_eq!(gba.title, "TESTGAME");
        assert_eq!(gba.code, "AGFE");
        assert_eq!(gba.size, 0x200);
        assert_eq!(gba.crc32, crc32(&std::fs::read(&gba.path).unwrap()));

        let mut catalog = Catalog::in_memory().unwrap();
        assert!(catalog.insert(&scanned[0]).unwrap());
        assert!(!catalog.insert(&scanned[0]).unwrap());
        assert_eq!(catalog.count().unwrap(), 1);
        assert!(catalog.insert(&scanned[1]).unwrap());
        assert_eq!(catalog.count().unwrap(), 2);

        let by_platform = catalog
            .list(&Filter {
                platform: Some(RomPlatform::Gb),
                ..Filter::default()
            })
            .unwrap();
        assert_eq!(by_platform.len(), 1);

        std::fs::remove_file(&scanned[0].path).unwrap();
        assert_eq!(catalog.refresh_missing().unwrap(), 1);
        let missing = catalog
            .list(&Filter {
                missing_only: true,
                ..Filter::default()
            })
            .unwrap();
        assert_eq!(missing.len(), 1);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn search_matches_title_code_and_path() {
        let mut catalog = Catalog::in_memory().unwrap();
        let rom = ScannedRom {
            path: PathBuf::from("C:/games/Metroid.gba"),
            title: "METROID FUSION".to_owned(),
            code: "AMTE".to_owned(),
            platform: RomPlatform::Gba,
            size: 8 << 20,
            crc32: 0x1234_5678,
            mtime: 0,
        };
        catalog.insert(&rom).unwrap();
        for needle in ["metroid", "AMTE", "games"] {
            let found = catalog
                .list(&Filter {
                    search: needle.to_owned(),
                    ..Filter::default()
                })
                .unwrap();
            assert_eq!(found.len(), 1, "search {needle}");
        }
        assert!(
            catalog
                .list(&Filter {
                    search: "nothing".to_owned(),
                    ..Filter::default()
                })
                .unwrap()
                .is_empty()
        );
    }
}
