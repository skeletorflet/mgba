//! Memory viewer, I/O register viewer and the memory access log.
//!
//! The hex view reads through the cores' debugger memory interface, the search uses the ported
//! `mem-search` crate and the access log feeds the ported `debugger-tools` logger. The cores do
//! not expose read/execute hooks, so the access log captures writes by diffing block snapshots
//! between UI updates and records them as watchpoint entries.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use debugger_tools::access_logger::{
    AccessLogger, AccessSource, DebuggerHost, EntryInfo, EntryReason, MEMORY_MAPPED,
    MemoryBlock as LogBlock, OpenMode, Watchpoint,
};
use eframe::egui;
use mem_search::{Core as SearchCoreTrait, SearchOp, SearchParams, SearchResults, SearchType};
use scripting::{MemoryBlock, MemoryBlockFlags};

use crate::emulator::{Emulator, VideoSnapshot};

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const MAX_SEARCH_RESULTS: usize = 500;
const MAX_LOG_BYTES: usize = 1 << 20;

/// One written byte in the access log.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AccessEntry {
    address: u32,
    old: u8,
    new: u8,
}

struct AccessHost {
    next: i32,
}

impl DebuggerHost for AccessHost {
    fn set_watchpoint(&mut self, _watchpoint: &Watchpoint) -> Option<i32> {
        self.next += 1;
        Some(self.next)
    }

    fn clear_watchpoint(&mut self, _id: i32) -> bool {
        true
    }
}

struct AccessCapture {
    logger: AccessLogger,
    block_id: usize,
    start: u32,
    previous: Vec<u8>,
    entries: Vec<AccessEntry>,
    region: usize,
    accessed: Option<usize>,
}

/// The `Tools > Memory access log…` state.
#[derive(Default)]
pub struct AccessPanel {
    capturing: bool,
    capture: Option<AccessCapture>,
    message: Option<String>,
}

impl AccessPanel {
    fn stop(&mut self) {
        if !self.capturing {
            return;
        }
        if let Some(capture) = self.capture.as_mut() {
            let mut host = AccessHost { next: 0 };
            capture.logger.stop(&mut host);
            let mut count = 0;
            for index in 0..capture.logger.n_regions() {
                if let Some(region) = capture.logger.region(index) {
                    for offset in 0..region.size as usize {
                        if capture
                            .logger
                            .region_flags(index, offset)
                            .is_some_and(|flags| flags != 0)
                        {
                            count += 1;
                        }
                    }
                }
            }
            capture.accessed = Some(count);
        }
        self.capturing = false;
    }

    fn poll(&mut self, emulator: &Rc<RefCell<Emulator>>) {
        let Some(capture) = self.capture.as_mut() else {
            return;
        };
        if !self.capturing {
            return;
        }
        let Some(bytes) = emulator
            .try_borrow_mut()
            .ok()
            .and_then(|mut emulator| emulator.memory_block(capture.block_id))
        else {
            return;
        };
        if bytes.len() != capture.previous.len() {
            capture.previous = bytes;
            return;
        }
        for (offset, (&old, &new)) in capture.previous.iter().zip(bytes.iter()).enumerate() {
            if old == new {
                continue;
            }
            let address = capture.start.wrapping_add(offset as u32);
            let info = EntryInfo {
                address,
                segment: -1,
                width: 1,
                access_type: 1,
                access_source: AccessSource::Program,
            };
            capture.logger.entered(EntryReason::Watchpoint, &info);
            capture.entries.push(AccessEntry { address, old, new });
        }
        if capture.entries.len() > 4000 {
            let drop = capture.entries.len() - 2000;
            capture.entries.drain(..drop);
        }
        capture.previous = bytes;
    }
}

/// One search hit, independent of the string-only `mem-search` result type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SearchHit {
    address: u32,
    width: i32,
}

/// A memory block row in the region list.
#[derive(Clone, Debug)]
struct BlockRow {
    block: MemoryBlock,
}

/// The `Tools > Memory viewer…` window.
pub struct MemoryViewer {
    /// Whether the window is open.
    pub open: bool,
    tab: MemoryTab,
    blocks: Vec<BlockRow>,
    block_index: usize,
    fetched: Option<Instant>,
    address: u32,
    address_input: String,
    follow_pc: bool,
    follow_register: Option<String>,
    search_input: String,
    search_kind: SearchKind,
    results: Vec<SearchHit>,
    /// Index of the highlighted match, or `0` when there are no matches.
    result_index: usize,
    search_message: Option<String>,
    /// Whether the search reruns as the machine advances.
    pub refresh_after_frames: bool,
    /// How many emulated frames pass between automatic searches.
    pub refresh_frames: u32,
    /// Frame counter when the search last ran.
    last_search_frame: u32,
    /// Whether a search has been run (so `0` matches is not confused with "never searched").
    searched: bool,
    dump_start: String,
    dump_end: String,
    message: Option<String>,
    io: Option<VideoSnapshot>,
    access: AccessPanel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MemoryTab {
    #[default]
    Memory,
    Io,
    AccessLog,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SearchKind {
    #[default]
    String,
    Bytes,
}

impl Default for MemoryViewer {
    fn default() -> Self {
        Self {
            open: false,
            tab: MemoryTab::Memory,
            blocks: Vec::new(),
            block_index: 0,
            fetched: None,
            address: 0,
            address_input: "0".to_owned(),
            follow_pc: false,
            follow_register: None,
            search_input: String::new(),
            search_kind: SearchKind::String,
            results: Vec::new(),
            result_index: 0,
            search_message: None,
            refresh_after_frames: false,
            refresh_frames: 60,
            last_search_frame: 0,
            searched: false,
            dump_start: String::new(),
            dump_end: String::new(),
            message: None,
            io: None,
            access: AccessPanel::default(),
        }
    }
}

impl MemoryViewer {
    /// Opens the hex view.
    pub fn open_memory(&mut self) {
        self.open = true;
        self.tab = MemoryTab::Memory;
    }

    /// Opens the I/O register table.
    pub fn open_io(&mut self) {
        self.open = true;
        self.tab = MemoryTab::Io;
    }

    /// Opens the memory access log.
    pub fn open_access(&mut self) {
        self.open = true;
        self.tab = MemoryTab::AccessLog;
    }

    /// Stops the access capture and forgets the previous machine between ROM loads.
    pub fn reset(&mut self) {
        self.access.stop();
        self.access.capture = None;
        self.fetched = None;
        self.blocks.clear();
        self.io = None;
    }

    /// Parses `0x1234`, `$1234`, `#1234` or a decimal address; bare hex with `A`–`F` is accepted.
    #[must_use]
    pub fn parse_address(value: &str) -> Option<u32> {
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        let (digits, radix) = match value
            .strip_prefix("0x")
            .or_else(|| value.strip_prefix("0X"))
        {
            Some(digits) => (digits, 16),
            None => match value.strip_prefix('$').or_else(|| value.strip_prefix('#')) {
                Some(digits) => (digits, 16),
                None if value
                    .chars()
                    .any(|c| c.is_ascii_hexdigit() && !c.is_ascii_digit()) =>
                {
                    (value, 16)
                }
                None => (value, 10),
            },
        };
        u32::from_str_radix(digits, radix).ok()
    }

    fn refresh_blocks(&mut self, emulator: &Rc<RefCell<Emulator>>) {
        let Ok(mut emulator) = emulator.try_borrow_mut() else {
            return;
        };
        let selected = self.blocks.get(self.block_index).map(|row| row.block.id);
        self.blocks = emulator
            .memory_blocks()
            .into_iter()
            .map(|block| BlockRow { block })
            .collect();
        if let Some(selected) = selected
            && let Some(index) = self.blocks.iter().position(|row| row.block.id == selected)
        {
            self.block_index = index;
        }
        if self.blocks.is_empty() {
            self.block_index = 0;
        } else {
            self.block_index = self.block_index.min(self.blocks.len() - 1);
        }
        if self.address_input.is_empty()
            && let Some(row) = self.blocks.get(self.block_index)
        {
            self.address = row.block.start;
            self.address_input = format!("{:08X}", self.address);
        }
        self.io = emulator.video_snapshot();
        self.fetched = Some(Instant::now());
    }

    fn poll(&mut self, emulator: Option<&Rc<RefCell<Emulator>>>, open: bool) {
        let Some(emulator) = emulator else {
            return;
        };
        if !open {
            self.access.stop();
            return;
        }
        if self.refresh_after_frames && self.searched && !self.search_input.trim().is_empty() {
            let frame = emulator.borrow().frame_counter();
            let interval = self.refresh_frames.max(1);
            if frame.wrapping_sub(self.last_search_frame) >= interval {
                let index = self.result_index;
                self.run_search(emulator);
                self.result_index = index.min(self.results.len().saturating_sub(1));
                self.select_result();
            }
        }
        if self
            .fetched
            .is_none_or(|fetched| fetched.elapsed() >= REFRESH_INTERVAL)
        {
            self.refresh_blocks(emulator);
        }
        if self.follow_pc {
            self.address = emulator.borrow_mut().pc_address();
            self.address_input = format!("{:08X}", self.address);
        } else if let Some(register) = self.follow_register.clone()
            && let Some(value) = emulator.borrow_mut().read_register(&register)
        {
            self.address = value as u32;
            self.address_input = format!("{:08X}", self.address);
        }
        self.access.poll(emulator);
    }

    fn read_byte(emulator: &mut Emulator, address: u32) -> u8 {
        emulator.raw_read8(address, -1) as u8
    }

    /// Reads `start..end` through the debugger bus for the `.bin` export.
    fn dump_bytes(emulator: &mut Emulator, start: u32, end: u32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity((end - start) as usize);
        for address in start..end {
            bytes.push(Self::read_byte(emulator, address));
        }
        bytes
    }

    /// Searches every memory block for a string or a byte sequence.
    fn run_search(&mut self, emulator: &Rc<RefCell<Emulator>>) {
        self.results.clear();
        self.result_index = 0;
        self.search_message = None;
        self.searched = false;
        if self.search_input.trim().is_empty() {
            self.search_message =
                Some("Enter a non-empty string or an even number of hex digits".to_owned());
            return;
        }
        let Ok(mut emulator) = emulator.try_borrow_mut() else {
            return;
        };
        let blocks = emulator.memory_blocks();
        let mut core = SearchCore::new();
        for block in &blocks {
            if block.size == 0 {
                continue;
            }
            if let Some(bytes) = emulator.memory_block(block.id) {
                core.push(block.start, block.end, block.flags.0, bytes);
            }
        }
        match self.search_kind {
            SearchKind::String => {
                let query = self.search_input.trim();
                let params = SearchParams {
                    memory_flags: 0,
                    search_type: SearchType::String,
                    op: SearchOp::Equal,
                    align: -1,
                    width: i32::try_from(query.len()).unwrap_or(i32::MAX),
                    value_int: 0,
                    value_str: query,
                };
                let mut found = SearchResults::new();
                let count = mem_search::search(&core, &params, &mut found, MAX_SEARCH_RESULTS);
                self.results = found
                    .as_slice()
                    .iter()
                    .map(|result| SearchHit {
                        address: result.address,
                        width: result.width,
                    })
                    .collect();
                self.search_message = Some(search_summary(count));
            }
            SearchKind::Bytes => {
                let Some(needle) = parse_hex_bytes(&self.search_input) else {
                    self.search_message = Some("Enter an even number of hex digits".to_owned());
                    return;
                };
                let mut count = 0usize;
                'blocks: for (block, data) in core.blocks.iter().zip(core.data.iter()) {
                    if needle.len() > data.len() {
                        continue;
                    }
                    for offset in 0..=data.len() - needle.len() {
                        if data[offset..].starts_with(&needle) {
                            self.results.push(SearchHit {
                                address: block.start.wrapping_add(offset as u32),
                                width: needle.len() as i32,
                            });
                            count += 1;
                            if count >= MAX_SEARCH_RESULTS {
                                break 'blocks;
                            }
                        }
                    }
                }
                self.search_message = Some(search_summary(count));
            }
        }
        self.searched = true;
        self.last_search_frame = emulator.frame_counter();
        drop(emulator);
        self.result_index = 0;
        self.select_result();
    }

    /// Moves the hex view to the highlighted match.
    fn select_result(&mut self) {
        let Some(result) = self.results.get(self.result_index) else {
            return;
        };
        self.address = result.address & !0xF;
        self.address_input = format!("{:08X}", self.address);
    }

    /// Highlights the next match, wrapping to the first.
    fn next_match(&mut self) {
        if self.results.is_empty() {
            return;
        }
        self.result_index = (self.result_index + 1) % self.results.len();
        self.select_result();
    }

    /// Highlights the previous match, wrapping to the last.
    fn prev_match(&mut self) {
        if self.results.is_empty() {
            return;
        }
        self.result_index = if self.result_index == 0 {
            self.results.len() - 1
        } else {
            self.result_index - 1
        };
        self.select_result();
    }

    fn dump(&mut self, emulator: &Rc<RefCell<Emulator>>) {
        let Some(start) = Self::parse_address(&self.dump_start) else {
            self.message = Some("Dump start address is invalid".to_owned());
            return;
        };
        let Some(end) = Self::parse_address(&self.dump_end) else {
            self.message = Some("Dump end address is invalid".to_owned());
            return;
        };
        if end <= start {
            self.message = Some("The dump end must be past the start".to_owned());
            return;
        }
        if end - start > 16 << 20 {
            self.message = Some("Dump ranges are limited to 16 MiB".to_owned());
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Binary", &["bin"])
            .set_file_name("memory.bin")
            .save_file()
        else {
            return;
        };
        let Ok(mut emulator) = emulator.try_borrow_mut() else {
            return;
        };
        let bytes = Self::dump_bytes(&mut emulator, start, end);
        match std::fs::write(&path, &bytes) {
            Ok(()) => {
                self.message = Some(format!("wrote {} bytes to {}", bytes.len(), path.display()));
                self.set_dump_range(start, end);
            }
            Err(error) => self.message = Some(format!("cannot write {}: {error}", path.display())),
        }
    }

    fn set_dump_range(&mut self, start: u32, end: u32) {
        self.dump_start = format!("{start:08X}");
        self.dump_end = format!("{end:08X}");
    }

    fn memory_tab(&mut self, ui: &mut egui::Ui, emulator: Option<&Rc<RefCell<Emulator>>>) {
        let Some(emulator) = emulator else {
            ui.label("Open a ROM to inspect its memory.");
            return;
        };
        let platform = emulator.borrow().kind();
        ui.horizontal(|ui| {
            let selected =
                self.blocks
                    .get(self.block_index)
                    .map_or("no blocks".to_owned(), |row| {
                        format!(
                            "{} {:08X}-{:08X} ({})",
                            row.block.short_name,
                            row.block.start,
                            row.block.end,
                            format_flags(row.block.flags.0)
                        )
                    });
            egui::ComboBox::from_id_salt("memory_block")
                .selected_text(selected)
                .width(320.0)
                .show_ui(ui, |ui| {
                    let mut chosen = None;
                    for (index, row) in self.blocks.iter().enumerate() {
                        let label = format!(
                            "{} {:08X}-{:08X}",
                            row.block.short_name, row.block.start, row.block.end
                        );
                        if ui
                            .selectable_label(self.block_index == index, label)
                            .clicked()
                        {
                            chosen = Some(index);
                        }
                    }
                    if let Some(index) = chosen {
                        self.block_index = index;
                        let row = &self.blocks[index];
                        self.address = row.block.start;
                        self.address_input = format!("{:08X}", self.address);
                        self.set_dump_range(row.block.start, row.block.end);
                    }
                });
            if ui.button("Refresh").clicked() {
                self.fetched = None;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Address:");
            let response =
                ui.add(egui::TextEdit::singleline(&mut self.address_input).desired_width(100.0));
            let go = ui.button("Go").clicked()
                || (response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if go {
                match Self::parse_address(&self.address_input) {
                    Some(address) => {
                        self.address = address;
                        self.address_input = format!("{address:08X}");
                        self.message = None;
                    }
                    None => self.message = Some("Invalid address".to_owned()),
                }
            }
            if ui.button("<").clicked() {
                self.address = self.address.saturating_sub(0x100);
                self.address_input = format!("{:08X}", self.address);
            }
            if ui.button(">").clicked() {
                self.address = self.address.wrapping_add(0x100);
                self.address_input = format!("{:08X}", self.address);
            }
            if ui.button("PC").clicked() {
                self.address = emulator.borrow_mut().pc_address();
                self.address_input = format!("{:08X}", self.address);
            }
            if ui.button("SP").clicked()
                && let Some(sp) = emulator.borrow_mut().read_register("sp")
            {
                self.address = sp as u32;
                self.address_input = format!("{:08X}", self.address);
            }
            let mut follow = self.follow_pc;
            if ui.checkbox(&mut follow, "Follow PC").changed() {
                self.follow_pc = follow;
                if follow {
                    self.follow_register = None;
                }
            }
            let registers: &[&str] = match platform {
                crate::emulator::PlatformKind::Gba => &[
                    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11",
                    "r12", "sp", "lr", "pc", "cpsr",
                ],
                crate::emulator::PlatformKind::Gb => &["af", "bc", "de", "hl", "sp", "pc"],
            };
            egui::ComboBox::from_id_salt("memory_follow_register")
                .selected_text(self.follow_register.as_deref().unwrap_or("Register"))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.follow_register.is_none(), "None")
                        .clicked()
                    {
                        self.follow_register = None;
                        self.follow_pc = false;
                    }
                    for register in registers {
                        if ui
                            .selectable_label(
                                self.follow_register.as_deref() == Some(*register),
                                *register,
                            )
                            .clicked()
                        {
                            self.follow_register = Some((*register).to_owned());
                            self.follow_pc = false;
                        }
                    }
                });
        });
        if let Some(message) = self.message.as_deref() {
            ui.colored_label(egui::Color32::LIGHT_RED, message);
        }
        let mut core = emulator.borrow_mut();
        egui::ScrollArea::both()
            .max_height(260.0)
            .id_salt("memory_hex")
            .show(ui, |ui| {
                ui.monospace("ADDRESS  00 01 02 03 04 05 06 07 08 09 0A 0B 0C 0D 0E 0F  ASCII");
                for row in 0..16 {
                    let base = self.address.wrapping_add(row * 16);
                    let mut line = format!("{base:08X} ");
                    let mut ascii = String::with_capacity(16);
                    for column in 0..16u32 {
                        let byte = Self::read_byte(&mut core, base.wrapping_add(column));
                        line.push_str(&format!("{byte:02X} "));
                        ascii.push(if (0x20..0x7F).contains(&byte) {
                            char::from(byte)
                        } else {
                            '.'
                        });
                    }
                    line.push(' ');
                    line.push_str(&ascii);
                    ui.monospace(line);
                }
            });
        drop(core);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Search:");
            egui::ComboBox::from_id_salt("search_kind")
                .selected_text(match self.search_kind {
                    SearchKind::String => "String",
                    SearchKind::Bytes => "Bytes",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.search_kind, SearchKind::String, "String");
                    ui.selectable_value(&mut self.search_kind, SearchKind::Bytes, "Bytes");
                });
            let response =
                ui.add(egui::TextEdit::singleline(&mut self.search_input).desired_width(200.0));
            let search = ui.button("Search").clicked()
                || (response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if search {
                self.run_search(emulator);
            }
        });
        ui.horizontal(|ui| {
            let enabled = !self.results.is_empty();
            if ui
                .add_enabled(enabled, egui::Button::new("< Previous"))
                .clicked()
            {
                self.prev_match();
            }
            let counter = if self.results.is_empty() {
                "No match".to_owned()
            } else {
                format!("Match {} of {}", self.result_index + 1, self.results.len())
            };
            ui.label(counter);
            if ui
                .add_enabled(enabled, egui::Button::new("Next >"))
                .clicked()
            {
                self.next_match();
            }
            ui.separator();
            ui.checkbox(&mut self.refresh_after_frames, "Refresh after");
            ui.add(
                egui::DragValue::new(&mut self.refresh_frames)
                    .range(1..=600)
                    .suffix(" frames"),
            );
        });
        if let Some(message) = self.search_message.as_deref() {
            ui.small(message);
        }
        egui::ScrollArea::vertical()
            .max_height(140.0)
            .id_salt("memory_results")
            .show(ui, |ui| {
                let mut chosen = None;
                for (index, result) in self.results.iter().enumerate() {
                    let label = format!("{:08X} ({} byte(s))", result.address, result.width);
                    if ui
                        .selectable_label(self.result_index == index, label)
                        .clicked()
                    {
                        chosen = Some(index);
                    }
                }
                if let Some(index) = chosen {
                    self.result_index = index;
                    self.select_result();
                }
            });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Dump:");
            ui.add(egui::TextEdit::singleline(&mut self.dump_start).desired_width(90.0));
            ui.label("to");
            ui.add(egui::TextEdit::singleline(&mut self.dump_end).desired_width(90.0));
            if ui.button("Save .bin…").clicked() {
                self.dump(emulator);
            }
            if ui.button("Visible block").clicked()
                && let Some(row) = self.blocks.get(self.block_index)
            {
                self.set_dump_range(row.block.start, row.block.end);
            }
        });
    }

    fn io_tab(&mut self, ui: &mut egui::Ui) {
        let Some(snapshot) = self.io.as_ref() else {
            ui.label("No I/O snapshot yet.");
            return;
        };
        ui.horizontal(|ui| {
            ui.label(format!(
                "{} · read-only snapshot",
                snapshot.platform.label()
            ));
            if ui.button("Refresh").clicked() {
                self.fetched = None;
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .max_height(480.0)
            .id_salt("io_registers")
            .show(ui, |ui| {
                for (start, end, name) in io_groups(snapshot) {
                    egui::CollapsingHeader::new(name)
                        .default_open(true)
                        .show(ui, |ui| {
                            egui::Grid::new(format!("io_{name}"))
                                .num_columns(3)
                                .striped(true)
                                .show(ui, |ui| {
                                    ui.strong("Register");
                                    ui.strong("Value");
                                    ui.strong("Decoded");
                                    ui.end_row();
                                    for offset in (start..end).step_by(2) {
                                        let value = io16(snapshot, offset);
                                        ui.monospace(register_name(snapshot, offset));
                                        ui.monospace(format!("{value:04X}"));
                                        let mut decoded = decode_bits(snapshot, offset, value);
                                        if decoded.is_empty() {
                                            decoded = format!("{value:016b}");
                                        }
                                        ui.label(decoded);
                                        ui.end_row();
                                    }
                                });
                        });
                }
            });
    }

    fn access_tab(&mut self, ui: &mut egui::Ui, emulator: Option<&Rc<RefCell<Emulator>>>) {
        let Some(emulator) = emulator else {
            ui.label("Open a ROM to capture memory writes.");
            return;
        };
        ui.label("Captures writes by diffing one memory block between UI updates.");
        ui.small("The core debugger exposes no read/execute hooks, so only writes are logged.");
        ui.horizontal(|ui| {
            let selected = self
                .blocks
                .get(self.block_index)
                .map_or("no block".to_owned(), |row| {
                    format!("{} {:08X}", row.block.short_name, row.block.start)
                });
            ui.label(format!("Region: {selected}"));
            if ui.button("Start").clicked() {
                self.start_capture(emulator);
            }
            if ui.button("Stop").clicked() {
                self.access.stop();
            }
            if ui.button("Clear").clicked() {
                self.access.stop();
                self.access.capture = None;
                self.access.message = None;
            }
        });
        if let Some(message) = self.access.message.as_deref() {
            ui.colored_label(egui::Color32::LIGHT_RED, message);
        }
        if let Some(capture) = self.access.capture.as_ref() {
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(if self.access.capturing {
                    "capturing"
                } else {
                    "stopped"
                });
                ui.label(format!("{} write(s)", capture.entries.len()));
                if let Some(accessed) = capture.accessed {
                    ui.label(format!("{accessed} byte(s) flagged"));
                }
                if let Some(region) = capture.logger.region(capture.region) {
                    ui.label(format!(
                        "region {:08X}-{:08X}, {} bytes",
                        region.start, region.end, region.size
                    ));
                }
            });
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .id_salt("access_entries")
                .show(ui, |ui| {
                    for entry in capture.entries.iter().rev().take(200) {
                        ui.monospace(format!(
                            "{:08X}: {:02X} -> {:02X}",
                            entry.address, entry.old, entry.new
                        ));
                    }
                });
        }
    }

    fn start_capture(&mut self, emulator: &Rc<RefCell<Emulator>>) {
        self.access.stop();
        self.access.capture = None;
        self.access.message = None;
        let Some(row) = self.blocks.get(self.block_index).cloned() else {
            self.access.message = Some("No memory block selected".to_owned());
            return;
        };
        if row.block.flags.0 & MemoryBlockFlags::WRITE.0 == 0 {
            self.access.message = Some("That block is not writable".to_owned());
            return;
        }
        if row.block.size as usize > MAX_LOG_BYTES {
            self.access.message = Some(format!("Choose a block of at most {MAX_LOG_BYTES} bytes"));
            return;
        }
        let Some(bytes) = emulator
            .try_borrow_mut()
            .ok()
            .and_then(|mut emulator| emulator.memory_block(row.block.id))
        else {
            self.access.message = Some("Cannot read the memory block".to_owned());
            return;
        };
        if bytes.len() > MAX_LOG_BYTES {
            self.access.message = Some(format!("Choose a block of at most {MAX_LOG_BYTES} bytes"));
            return;
        }
        let mut logger = AccessLogger::new();
        if !logger.open(
            Vec::new(),
            OpenMode {
                create: true,
                truncate: true,
            },
            0,
        ) {
            self.access.message = Some("Cannot create the access log".to_owned());
            return;
        }
        let mut host = AccessHost { next: 0 };
        let log_block = LogBlock {
            id: row.block.id,
            internal_name: &row.block.internal_name,
            start: row.block.start,
            end: row.block.end,
            size: bytes.len() as u32,
            flags: row.block.flags.0 | MEMORY_MAPPED,
            segment_start: row.block.segment_start,
        };
        let region = logger.watch_memory_block_id(&[log_block], row.block.id, 0, &mut host);
        if region < 0 {
            self.access.message = Some("The access logger rejected the region".to_owned());
            return;
        }
        self.access.capture = Some(AccessCapture {
            logger,
            block_id: row.block.id,
            start: row.block.start,
            previous: bytes,
            entries: Vec::new(),
            region: region as usize,
            accessed: None,
        });
        self.access.capturing = true;
    }

    /// Draws the window.
    pub fn window(&mut self, ctx: &egui::Context, emulator: Option<&Rc<RefCell<Emulator>>>) {
        self.poll(emulator, self.open);
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new("Memory viewer")
            .open(&mut open)
            .default_size([760.0, 560.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, MemoryTab::Memory, "Memory");
                    ui.selectable_value(&mut self.tab, MemoryTab::Io, "I/O");
                    ui.selectable_value(&mut self.tab, MemoryTab::AccessLog, "Access log");
                });
                ui.separator();
                match self.tab {
                    MemoryTab::Memory => self.memory_tab(ui, emulator),
                    MemoryTab::Io => self.io_tab(ui),
                    MemoryTab::AccessLog => self.access_tab(ui, emulator),
                }
            });
        self.open = open;
    }
}

/// The caller's emulator for operations that need a mutable borrow while the UI is painted.
///
/// `Window` closures cannot borrow the emulator twice, so the buttons that need it are deferred
/// through this helper. It is only called from inside [`MemoryViewer::window`], where the same
/// `Rc` is available; the wrapper keeps the borrow rules explicit.
fn io16(snapshot: &VideoSnapshot, offset: usize) -> u16 {
    snapshot
        .io
        .get(offset..offset + 2)
        .map_or(0, |bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn format_flags(flags: u32) -> String {
    let mut names = Vec::new();
    if flags & MemoryBlockFlags::READ.0 != 0 {
        names.push("R");
    }
    if flags & MemoryBlockFlags::WRITE.0 != 0 {
        names.push("W");
    }
    if flags & MemoryBlockFlags::MAPPED.0 != 0 {
        names.push("mapped");
    }
    if flags & MemoryBlockFlags::VIRTUAL.0 != 0 {
        names.push("virtual");
    }
    names.join("|")
}

fn parse_hex_bytes(input: &str) -> Option<Vec<u8>> {
    let digits: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if digits.is_empty() || !digits.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(digits.len() / 2);
    for pair in digits.as_bytes().chunks(2) {
        let text = std::str::from_utf8(pair).ok()?;
        bytes.push(u8::from_str_radix(text, 16).ok()?);
    }
    Some(bytes)
}

fn search_summary(count: usize) -> String {
    if count == 0 {
        "No matches".to_owned()
    } else if count >= MAX_SEARCH_RESULTS {
        format!("{count}+ matches (showing the first {MAX_SEARCH_RESULTS})")
    } else {
        format!("{count} match(es)")
    }
}

/// A snapshot of every memory block, shaped for the ported search.
struct SearchCore {
    blocks: Vec<mem_search::MemoryBlock>,
    data: Vec<Vec<u8>>,
}

impl SearchCore {
    fn new() -> Self {
        Self {
            blocks: Vec::new(),
            data: Vec::new(),
        }
    }

    fn push(&mut self, start: u32, end: u32, flags: u32, bytes: Vec<u8>) {
        self.blocks.push(mem_search::MemoryBlock {
            id: self.blocks.len(),
            start,
            end,
            flags,
        });
        self.data.push(bytes);
    }
}

impl SearchCoreTrait for SearchCore {
    fn list_memory_blocks(&self) -> &[mem_search::MemoryBlock] {
        &self.blocks
    }

    fn memory_block(&self, id: usize) -> Option<&[u8]> {
        self.data.get(id).map(Vec::as_slice)
    }

    fn raw_read8(&self, _address: u32, _segment: i32) -> u32 {
        0
    }

    fn raw_read16(&self, _address: u32, _segment: i32) -> u32 {
        0
    }

    fn raw_read32(&self, _address: u32, _segment: i32) -> u32 {
        0
    }
}

fn io_groups(snapshot: &VideoSnapshot) -> Vec<(usize, usize, &'static str)> {
    if snapshot.platform == crate::emulator::PlatformKind::Gba {
        vec![
            (0x000, 0x060, "Display"),
            (0x060, 0x0B0, "Sound"),
            (0x0B0, 0x100, "DMA"),
            (0x100, 0x120, "Timers"),
            (0x120, 0x130, "Serial"),
            (0x130, 0x140, "Keypad"),
            (0x200, 0x210, "Interrupts"),
            (0x300, 0x400, "System"),
        ]
    } else {
        vec![
            (0x00, 0x10, "Joypad and serial"),
            (0x10, 0x30, "Sound"),
            (0x30, 0x40, "Wave RAM"),
            (0x40, 0x4C, "Video"),
            (0x4C, 0x60, "Color and DMA"),
            (0x60, 0x80, "Color, palettes and system"),
        ]
    }
}

fn register_name(snapshot: &VideoSnapshot, offset: usize) -> String {
    if snapshot.platform == crate::emulator::PlatformKind::Gba {
        const NAMES: &[(usize, &str)] = &[
            (0x000, "DISPCNT"),
            (0x002, "STEREOCNT"),
            (0x004, "DISPSTAT"),
            (0x006, "VCOUNT"),
            (0x008, "BG0CNT"),
            (0x00A, "BG1CNT"),
            (0x00C, "BG2CNT"),
            (0x00E, "BG3CNT"),
            (0x010, "BG0HOFS"),
            (0x012, "BG0VOFS"),
            (0x014, "BG1HOFS"),
            (0x016, "BG1VOFS"),
            (0x018, "BG2HOFS"),
            (0x01A, "BG2VOFS"),
            (0x01C, "BG3HOFS"),
            (0x01E, "BG3VOFS"),
            (0x020, "BG2PA"),
            (0x022, "BG2PB"),
            (0x024, "BG2PC"),
            (0x026, "BG2PD"),
            (0x048, "WININ"),
            (0x04A, "WINOUT"),
            (0x04C, "MOSAIC"),
            (0x050, "BLDCNT"),
            (0x052, "BLDALPHA"),
            (0x054, "BLDY"),
            (0x060, "SOUND1CNT_L"),
            (0x062, "SOUND1CNT_H"),
            (0x064, "SOUND1CNT_X"),
            (0x068, "SOUND2CNT_L"),
            (0x06C, "SOUND2CNT_H"),
            (0x070, "SOUND3CNT_L"),
            (0x072, "SOUND3CNT_H"),
            (0x074, "SOUND3CNT_X"),
            (0x078, "SOUND4CNT_L"),
            (0x07C, "SOUND4CNT_H"),
            (0x080, "SOUNDCNT_L"),
            (0x082, "SOUNDCNT_H"),
            (0x084, "SOUNDCNT_X"),
            (0x088, "SOUNDBIAS"),
            (0x090, "WAVE_RAM"),
            (0x0B0, "DMA0SAD"),
            (0x0B2, "DMA0SAD_HI"),
            (0x0B4, "DMA0DAD"),
            (0x0B6, "DMA0DAD_HI"),
            (0x0B8, "DMA0CNT_L"),
            (0x0BA, "DMA0CNT_H"),
            (0x0C0, "DMA1SAD"),
            (0x0C4, "DMA1DAD"),
            (0x0C8, "DMA1CNT_L"),
            (0x0CA, "DMA1CNT_H"),
            (0x0D0, "DMA2SAD"),
            (0x0D4, "DMA2DAD"),
            (0x0D8, "DMA2CNT_L"),
            (0x0DA, "DMA2CNT_H"),
            (0x0E0, "DMA3SAD"),
            (0x0E4, "DMA3DAD"),
            (0x0E8, "DMA3CNT_L"),
            (0x0EA, "DMA3CNT_H"),
            (0x100, "TM0CNT_L"),
            (0x102, "TM0CNT_H"),
            (0x104, "TM1CNT_L"),
            (0x106, "TM1CNT_H"),
            (0x108, "TM2CNT_L"),
            (0x10A, "TM2CNT_H"),
            (0x10C, "TM3CNT_L"),
            (0x10E, "TM3CNT_H"),
            (0x120, "SIODATA32_L"),
            (0x122, "SIODATA32_H"),
            (0x124, "SIOMULTI0"),
            (0x126, "SIOMULTI1"),
            (0x128, "SIOMULTI2"),
            (0x12A, "SIOMULTI3"),
            (0x12C, "SIOCNT"),
            (0x12E, "SIOMLT_SEND"),
            (0x130, "KEYINPUT"),
            (0x132, "KEYCNT"),
            (0x134, "RCNT"),
            (0x140, "JOYCNT"),
            (0x150, "JOY_RECV_L"),
            (0x154, "JOY_TRANS_L"),
            (0x158, "JOYSTAT"),
            (0x200, "IE"),
            (0x202, "IF"),
            (0x204, "WAITCNT"),
            (0x208, "IME"),
            (0x20A, "POSTFLG"),
            (0x20C, "HALTCNT"),
        ];
        NAMES
            .iter()
            .find_map(|&(name_offset, name)| (name_offset == offset).then_some(name))
            .map_or_else(|| format!("IO {offset:03X}"), str::to_owned)
    } else {
        const NAMES: &[(usize, &str)] = &[
            (0x00, "P1/JOYP"),
            (0x01, "SB"),
            (0x02, "SC"),
            (0x04, "DIV"),
            (0x05, "TIMA"),
            (0x06, "TMA"),
            (0x07, "TAC"),
            (0x0F, "IF"),
            (0x10, "NR10"),
            (0x11, "NR11"),
            (0x12, "NR12"),
            (0x13, "NR13"),
            (0x14, "NR14"),
            (0x16, "NR21"),
            (0x17, "NR22"),
            (0x18, "NR23"),
            (0x19, "NR24"),
            (0x1A, "NR30"),
            (0x1B, "NR31"),
            (0x1C, "NR32"),
            (0x1D, "NR33"),
            (0x1E, "NR34"),
            (0x20, "NR41"),
            (0x21, "NR42"),
            (0x22, "NR43"),
            (0x23, "NR44"),
            (0x24, "NR50"),
            (0x25, "NR51"),
            (0x26, "NR52"),
            (0x40, "LCDC"),
            (0x41, "STAT"),
            (0x42, "SCY"),
            (0x43, "SCX"),
            (0x44, "LY"),
            (0x45, "LYC"),
            (0x46, "DMA"),
            (0x47, "BGP"),
            (0x48, "OBP0"),
            (0x49, "OBP1"),
            (0x4A, "WY"),
            (0x4B, "WX"),
            (0x4D, "KEY1"),
            (0x4F, "VBK"),
            (0x50, "BOOT"),
            (0x51, "HDMA1"),
            (0x52, "HDMA2"),
            (0x53, "HDMA3"),
            (0x54, "HDMA4"),
            (0x55, "HDMA5"),
            (0x56, "RP"),
            (0x68, "BCPS"),
            (0x69, "BCPD"),
            (0x6A, "OCPS"),
            (0x6B, "OCPD"),
            (0x6C, "OPRI"),
            (0x70, "SVBK"),
            (0x76, "PCM12"),
            (0x77, "PCM34"),
        ];
        NAMES
            .iter()
            .find_map(|&(name_offset, name)| (name_offset == offset).then_some(name))
            .map_or_else(|| format!("IO {offset:02X}"), str::to_owned)
    }
}

fn decode_bits(snapshot: &VideoSnapshot, offset: usize, value: u16) -> String {
    let gba = snapshot.platform == crate::emulator::PlatformKind::Gba;
    match (gba, offset) {
        (true, 0x000) => format!(
            "mode {}, {}",
            value & 7,
            bit_summary(
                value,
                &[
                    (8, "BG0"),
                    (9, "BG1"),
                    (10, "BG2"),
                    (11, "BG3"),
                    (12, "OBJ"),
                    (13, "WIN0"),
                    (14, "WIN1"),
                    (15, "OBJWIN")
                ]
            )
        ),
        (true, 0x004) => format!(
            "vblank {}, hblank {}, vcount {}, irqs {}{}{}, line {}",
            value & 1,
            (value >> 1) & 1,
            (value >> 2) & 1,
            (value >> 3) & 1,
            (value >> 4) & 1,
            (value >> 5) & 1,
            value >> 8
        ),
        (true, 0x006) => format!("scanline {}", value & 0xFF),
        (true, 0x008..=0x00E) => format!(
            "priority {}, char base {}, mosaic {}, 8bpp {}, map base {}, size {}",
            value & 3,
            (value >> 2) & 3,
            (value >> 6) & 1,
            (value >> 7) & 1,
            (value >> 8) & 0x1F,
            (value >> 14) & 3
        ),
        (true, 0x050) => format!(
            "targets {} {} {} {} {} {}, effects {}, alpha {}",
            value & 1,
            (value >> 1) & 1,
            (value >> 2) & 1,
            (value >> 3) & 1,
            (value >> 4) & 1,
            (value >> 5) & 1,
            (value >> 6) & 3,
            (value >> 8) & 1
        ),
        (true, 0x130) => button_summary(value),
        (false, 0x40) => format!(
            "{} {}obj {} {} {} {} {}",
            if value & 0x80 != 0 { "on" } else { "off" },
            if value & 0x40 != 0 { "win" } else { "bg" },
            if value & 0x04 != 0 { "8x16" } else { "8x8" },
            if value & 0x10 != 0 {
                "0x8000"
            } else {
                "0x8800"
            },
            if value & 0x08 != 0 {
                "map 9C00"
            } else {
                "map 9800"
            },
            if value & 0x20 != 0 { "window" } else { "" },
            if value & 0x02 != 0 { "obj on" } else { "" }
        ),
        (false, 0x41) => format!(
            "mode {}, lyc {}",
            value & 3,
            if value & 4 != 0 { "match" } else { "≠" }
        ),
        (false, 0x47..=0x49) => format!(
            "shades {}/{}/{}/{}",
            value & 3,
            (value >> 2) & 3,
            (value >> 4) & 3,
            (value >> 6) & 3
        ),
        (false, 0x00) => bit_summary(
            value,
            &[
                (0, "A"),
                (1, "B"),
                (2, "Select"),
                (3, "Start"),
                (4, "Right"),
                (5, "Left"),
                (6, "Up"),
                (7, "Down"),
            ],
        ),
        _ => String::new(),
    }
}

fn button_summary(value: u16) -> String {
    bit_summary(
        value,
        &[
            (0, "A"),
            (1, "B"),
            (2, "Select"),
            (3, "Start"),
            (4, "Right"),
            (5, "Left"),
            (6, "Up"),
            (7, "Down"),
            (8, "R"),
            (9, "L"),
        ],
    )
}

fn bit_summary(value: u16, bits: &[(u8, &str)]) -> String {
    let set: Vec<&str> = bits
        .iter()
        .filter_map(|&(bit, name)| (value & (1 << bit) != 0).then_some(name))
        .collect();
    if set.is_empty() {
        "none".to_owned()
    } else {
        set.join("+")
    }
}

/// Smoke check for the memory search and dump helpers.
pub fn smoke(emulator: &Rc<RefCell<Emulator>>) -> Result<(), String> {
    if MemoryViewer::parse_address("0x1234") != Some(0x1234)
        || MemoryViewer::parse_address("$20") != Some(0x20)
        || MemoryViewer::parse_address("1234") != Some(1234)
        || MemoryViewer::parse_address("zz").is_some()
    {
        return Err("memory address parsing is wrong".to_owned());
    }

    let mut viewer = MemoryViewer {
        blocks: emulator
            .borrow_mut()
            .memory_blocks()
            .into_iter()
            .map(|block| BlockRow { block })
            .collect(),
        ..MemoryViewer::default()
    };
    if viewer.blocks.is_empty() {
        return Err("the core listed no memory blocks".to_owned());
    }
    // Search for a byte sequence that certainly exists: the start of the first block.
    let mut block = None;
    let mut bytes = Vec::new();
    for row in &viewer.blocks {
        if let Some(data) = emulator.borrow_mut().memory_block(row.block.id)
            && data.len() >= 4
        {
            block = Some(row.block.clone());
            bytes = data;
            break;
        }
    }
    let block = block.ok_or_else(|| "no readable memory block".to_owned())?;
    let needle = bytes
        .get(..4)
        .ok_or_else(|| "the first memory block is too short".to_owned())?;
    viewer.search_input = needle
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<String>();
    viewer.search_kind = SearchKind::Bytes;
    viewer.run_search(emulator);
    if viewer.results.is_empty() {
        return Err(format!("memory search did not find {:02X?}", needle));
    }
    // Next/previous navigation: find a single byte that occurs at least twice and walk it.
    let repeated = bytes
        .iter()
        .find(|candidate| bytes.iter().filter(|byte| byte == candidate).count() >= 2)
        .copied();
    let Some(repeated) = repeated else {
        return Err("the memory block has no repeated byte to navigate".to_owned());
    };
    viewer.search_input = format!("{repeated:02X}");
    viewer.run_search(emulator);
    if viewer.results.len() < 2 {
        return Err("the repeated byte search produced fewer than two matches".to_owned());
    }
    let first_address = viewer.results[0].address;
    viewer.next_match();
    if viewer.result_index != 1 || viewer.address != viewer.results[1].address & !0xF {
        return Err("memory next-match did not advance to the second result".to_owned());
    }
    viewer.prev_match();
    if viewer.result_index != 0 || viewer.address != first_address & !0xF {
        return Err("memory previous-match did not return to the first result".to_owned());
    }

    // Dump a small range and compare it with the raw reads.
    let start = block.start;
    let end = start + 64;
    let expected = MemoryViewer::dump_bytes(&mut emulator.borrow_mut(), start, end);
    if expected != bytes[..64] {
        return Err("the dump range does not match the block contents".to_owned());
    }
    let path = std::env::temp_dir().join(format!("mgba-ui-dump-{}.bin", std::process::id()));
    std::fs::write(&path, &expected)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    let readback =
        std::fs::read(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let _ = std::fs::remove_file(&path);
    if readback != expected {
        return Err("the memory dump round trip changed bytes".to_owned());
    }
    println!(
        "memory: {} block(s), {} match(es), dump round trip {} bytes",
        viewer.blocks.len(),
        viewer.results.len(),
        readback.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_addresses_and_hex_queries() {
        assert_eq!(MemoryViewer::parse_address("0x08000000"), Some(0x0800_0000));
        assert_eq!(MemoryViewer::parse_address("$c000"), Some(0xC000));
        assert_eq!(MemoryViewer::parse_address("1A2B"), Some(0x1A2B));
        assert_eq!(MemoryViewer::parse_address("4096"), Some(4096));
        assert_eq!(MemoryViewer::parse_address(""), None);
        assert_eq!(parse_hex_bytes("0a FF 10"), Some(vec![0x0A, 0xFF, 0x10]));
        assert_eq!(parse_hex_bytes("abc"), None);
    }
}
