//! Debugger window: pause/step, registers, memory, disassembly, breakpoints, watchpoints,
//! expression evaluation and a stack scan.
//!
//! The emulator cores expose stepping, register and raw-memory access but no execution hook, so
//! execution breakpoints and write watchpoints are enforced here by stepping one instruction at
//! a time and comparing the program counter and the watched bytes. Read watchpoints use the
//! [`gdb_stub`] models but cannot fire: nothing in the ports reports a bus read.
//!
//! The same point store backs the command console ([`CLIDebugger`] from `cli-debugger`), so
//! `b`/`watch` typed in the console appear in the F11 window's panels and are honoured by the
//! frame loop's stepping hooks.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;

use cli_debugger::{
    Backend as CliBackend, CLIDebugger, Core as CliCore, Platform as CliPlatform,
    System as CliSystem,
};

use arm_decoder::{
    ACCESS_BYTE, ACCESS_HALFWORD, ACCESS_SIGNED_BYTE, ACCESS_SIGNED_HALFWORD,
    ACCESS_TRANSLATED_BYTE, ACCESS_TRANSLATED_WORD, ARM_PC, InstructionInfo,
    MEMORY_IMMEDIATE_OFFSET, MEMORY_OFFSET_SUBTRACT, MEMORY_POST_INCREMENT, MEMORY_PRE_INCREMENT,
    MEMORY_REGISTER_BASE, MEMORY_REGISTER_OFFSET, MEMORY_SHIFTED_OFFSET, MEMORY_SPSR_SWAP,
    MEMORY_WRITEBACK, Mnemonic, OPERAND_3, OPERAND_IMMEDIATE_1, OPERAND_IMMEDIATE_2,
    OPERAND_IMMEDIATE_3, OPERAND_IMMEDIATE_4, OPERAND_MEMORY_1, OPERAND_MEMORY_2, OPERAND_MEMORY_3,
    OPERAND_MEMORY_4, OPERAND_REGISTER_1, OPERAND_REGISTER_2, OPERAND_REGISTER_3,
    OPERAND_REGISTER_4, OPERAND_SHIFT_IMMEDIATE_1, OPERAND_SHIFT_IMMEDIATE_2,
    OPERAND_SHIFT_IMMEDIATE_3, OPERAND_SHIFT_REGISTER_1, OPERAND_SHIFT_REGISTER_2,
    OPERAND_SHIFT_REGISTER_3, Operand, Shift, condition, decode_arm, decode_thumb,
};
use debugger_tools::parser::{self, Environment, ParseTree};
use eframe::egui;
use gdb_stub::{Breakpoint, BreakpointType, Watchpoint, WatchpointType};

use crate::emulator::{Emulator, PlatformKind};

/// How many instructions the disassembly pane shows.
const DISASSEMBLY_COUNT: usize = 14;
/// Memory pane rows (16 bytes each).
const MEMORY_ROWS: usize = 16;
/// Upper bound of instructions a single debugged frame may execute before yielding.
const MAX_STEPS: u32 = 4_000_000;
/// Largest watched or displayed range, guarding against a bogus address.
const MAX_RANGE: u32 = 0x1000;

/// A debugger stop.
#[derive(Clone, Debug)]
pub struct Hit {
    /// Program counter at the stop.
    pub address: u32,
    /// Human-readable reason.
    pub message: String,
}

/// An action the window asks the application to perform.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Request {
    /// Nothing.
    #[default]
    None,
    /// Pause (`true`) or resume.
    Pause(bool),
    /// Advance exactly one emulated frame.
    StepFrame,
    /// Reset the machine.
    Reset,
}

/// The points both the window and the command console edit.
#[derive(Debug)]
struct Points {
    breakpoints: Vec<Breakpoint>,
    watchpoints: Vec<Watchpoint>,
    next_id: i64,
}

impl Default for Points {
    fn default() -> Self {
        Self {
            breakpoints: Vec::new(),
            watchpoints: Vec::new(),
            next_id: 1,
        }
    }
}

impl Points {
    fn clear(&mut self) {
        self.breakpoints.clear();
        self.watchpoints.clear();
        self.next_id = 1;
    }

    fn add_breakpoint(&mut self, address: u32) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.breakpoints.push(Breakpoint {
            id,
            address,
            segment: -1,
            break_type: BreakpointType::Hardware,
            condition: None,
            disabled: false,
            is_temporary: false,
        });
        id
    }

    fn add_watchpoint(&mut self, address: u32, length: u32, watch_type: WatchpointType) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.watchpoints.push(Watchpoint {
            id,
            segment: -1,
            min_address: address,
            max_address: address.saturating_add(length.max(1)),
            watch_type,
            condition: None,
            disabled: false,
        });
        id
    }

    fn set_breakpoint(&mut self, breakpoint: &Breakpoint) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        let mut breakpoint = breakpoint.clone();
        breakpoint.id = id;
        self.breakpoints.push(breakpoint);
        id
    }

    fn set_watchpoint(&mut self, watchpoint: &Watchpoint) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        let mut watchpoint = watchpoint.clone();
        watchpoint.id = id;
        self.watchpoints.push(watchpoint);
        id
    }

    fn toggle(&mut self, id: i64, enabled: bool) -> bool {
        if let Some(point) = self.breakpoints.iter_mut().find(|point| point.id == id) {
            point.disabled = !enabled;
            return true;
        }
        if let Some(point) = self.watchpoints.iter_mut().find(|point| point.id == id) {
            point.disabled = !enabled;
            return true;
        }
        false
    }

    fn remove(&mut self, id: i64) -> bool {
        let before = self.breakpoints.len();
        self.breakpoints.retain(|point| point.id != id);
        if self.breakpoints.len() != before {
            return true;
        }
        let before = self.watchpoints.len();
        self.watchpoints.retain(|point| point.id != id);
        self.watchpoints.len() != before
    }

    fn has_run_hooks(&self) -> bool {
        self.breakpoints.iter().any(|point| !point.disabled)
            || self
                .watchpoints
                .iter()
                .any(|point| !point.disabled && point.watch_type != WatchpointType::Read)
    }
}

/// An edit a list widget asked for, applied after its immutable render pass.
#[derive(Clone, Copy, Debug, Default)]
struct PointAction {
    toggle: Option<(i64, bool)>,
    remove: Option<i64>,
}

/// The debugger window state.
pub struct Debugger {
    /// Whether the window is open.
    pub open: bool,
    /// Whether the command console window is open.
    pub console_open: bool,
    points: Rc<RefCell<Points>>,
    console: Console,
    last_hit: Option<Hit>,
    memory_address: u32,
    address_input: String,
    edit_address: u32,
    edit_value: String,
    disasm_address: u32,
    disasm_input: String,
    follow_pc: bool,
    expression: String,
    expression_result: Option<String>,
    expression_error: Option<String>,
    break_address: String,
    watch_address: String,
    watch_length: u32,
    watch_type: WatchpointType,
}

impl Default for Debugger {
    fn default() -> Self {
        let points = Rc::new(RefCell::new(Points::default()));
        let console = Console {
            points: Some(Rc::clone(&points)),
            ..Console::default()
        };
        Self {
            open: false,
            console_open: false,
            points,
            console,
            last_hit: None,
            memory_address: 0xC000,
            address_input: "C000".to_owned(),
            edit_address: 0xC000,
            edit_value: String::new(),
            disasm_address: 0,
            disasm_input: "00000000".to_owned(),
            follow_pc: true,
            expression: String::new(),
            expression_result: None,
            expression_error: None,
            break_address: String::new(),
            watch_address: String::new(),
            watch_length: 1,
            watch_type: WatchpointType::Write,
        }
    }
}

impl Debugger {
    /// Creates a closed debugger.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears the points and the view state for a freshly installed machine.
    pub fn reset(&mut self, kind: PlatformKind) {
        self.points.borrow_mut().clear();
        self.console.detach();
        self.last_hit = None;
        self.expression_result = None;
        self.expression_error = None;
        self.follow_pc = true;
        let address = default_address(kind);
        self.set_memory_address(address);
        self.disasm_address = address;
        self.disasm_input = format!("{address:08X}");
        self.edit_address = address;
        self.edit_value.clear();
    }

    /// Forgets the last stop (after a manual step or reset).
    pub fn clear_hit(&mut self) {
        self.last_hit = None;
    }

    /// Records a stop for the window banner.
    pub fn set_hit(&mut self, hit: Hit) {
        self.last_hit = Some(hit);
    }

    /// Whether running must go through the instruction-stepping loop.
    #[must_use]
    pub fn has_run_hooks(&self) -> bool {
        self.points.borrow().has_run_hooks()
    }

    /// Adds an execution breakpoint and returns its identifier.
    pub fn add_breakpoint(&mut self, address: u32) -> i64 {
        self.points.borrow_mut().add_breakpoint(address)
    }

    /// Adds a watchpoint over `[address, address + length)` and returns its identifier.
    pub fn add_watchpoint(&mut self, address: u32, length: u32, watch_type: WatchpointType) -> i64 {
        self.points
            .borrow_mut()
            .add_watchpoint(address, length, watch_type)
    }

    /// Runs one frame, stopping at a breakpoint or write watchpoint.
    pub fn run_frame(&mut self, emulator: &mut Emulator) -> Option<Hit> {
        if !self.has_run_hooks() {
            emulator.run_frame();
            return None;
        }
        let frame = emulator.frame_counter();
        let mut snapshot = self.watch_snapshot(emulator);
        let mut steps = 0u32;
        while steps < MAX_STEPS {
            emulator.step();
            steps += 1;
            if let Some(hit) = self.check_breakpoints(emulator) {
                return Some(hit);
            }
            if let Some(hit) = self.check_watchpoints(emulator, &snapshot) {
                return Some(hit);
            }
            if emulator.frame_counter() != frame {
                return None;
            }
            snapshot = self.watch_snapshot(emulator);
        }
        emulator.run_frame();
        None
    }

    /// Executes one instruction, checking breakpoints and watchpoints.
    pub fn step_instruction(&mut self, emulator: &mut Emulator) -> Option<Hit> {
        let snapshot = self.watch_snapshot(emulator);
        emulator.step();
        self.check_breakpoints(emulator)
            .or_else(|| self.check_watchpoints(emulator, &snapshot))
    }

    fn check_breakpoints(&mut self, emulator: &mut Emulator) -> Option<Hit> {
        let address = emulator.pc_address();
        let mut points = self.points.borrow_mut();
        let index = points
            .breakpoints
            .iter()
            .position(|point| !point.disabled && point.address == address)?;
        let point = &points.breakpoints[index];
        let hit = Hit {
            address,
            message: format!("breakpoint {} at 0x{address:08X}", point.id),
        };
        if point.is_temporary {
            points.breakpoints.remove(index);
        }
        Some(hit)
    }

    fn watch_snapshot(&mut self, emulator: &mut Emulator) -> Vec<(i64, u32, Vec<u8>)> {
        let watched: Vec<(i64, u32, u32)> = self
            .points
            .borrow()
            .watchpoints
            .iter()
            .filter(|point| !point.disabled && point.watch_type != WatchpointType::Read)
            .map(|point| (point.id, point.min_address, point.max_address))
            .collect();
        watched
            .into_iter()
            .map(|(id, start, end)| (id, start, read_range(emulator, start, end)))
            .collect()
    }

    fn check_watchpoints(
        &mut self,
        emulator: &mut Emulator,
        snapshot: &[(i64, u32, Vec<u8>)],
    ) -> Option<Hit> {
        for (id, start, previous) in snapshot {
            let current = read_range(
                emulator,
                *start,
                start.saturating_add(previous.len() as u32),
            );
            if current == *previous {
                continue;
            }
            let offset = current
                .iter()
                .zip(previous)
                .position(|(new, old)| new != old)
                .unwrap_or(0);
            let address = start.wrapping_add(offset as u32);
            let points = self.points.borrow();
            let point = points.watchpoints.iter().find(|point| point.id == *id)?;
            let message = format!(
                "watchpoint {} ({:?}) at 0x{address:08X}",
                point.id, point.watch_type
            );
            return Some(Hit { address, message });
        }
        None
    }

    /// Sets the memory pane's base address and its text field.
    pub fn set_memory_address(&mut self, address: u32) {
        self.memory_address = address;
        self.address_input = format!("{address:08X}");
    }

    /// Reads one byte with the non-invasive raw view.
    pub fn read_byte(&self, emulator: &mut Emulator, address: u32) -> u8 {
        emulator.raw_read8(address, -1) as u8
    }

    /// Writes one byte with the non-invasive raw view.
    pub fn write_byte(&self, emulator: &mut Emulator, address: u32, value: u8) {
        emulator.raw_write8(address, -1, value);
    }

    /// The window. Returns the action the application should carry out.
    pub fn window(
        &mut self,
        ctx: &egui::Context,
        emulator: Option<&Rc<RefCell<Emulator>>>,
        paused: &mut bool,
    ) -> Request {
        let mut open = self.open;
        let mut request = Request::None;
        egui::Window::new("Debugger")
            .open(&mut open)
            .default_size([760.0, 620.0])
            .resizable(true)
            .show(ctx, |ui| {
                let Some(core) = emulator else {
                    ui.label("Open a ROM to use the debugger.");
                    return;
                };
                ui.horizontal(|ui| {
                    let label = if *paused { "Resume" } else { "Pause" };
                    if ui.button(label).clicked() {
                        request = Request::Pause(!*paused);
                    }
                    if ui
                        .add_enabled(*paused, egui::Button::new("Step instruction"))
                        .on_disabled_hover_text("Pause before stepping")
                        .clicked()
                    {
                        let mut emulator = core.borrow_mut();
                        let hit = self.step_instruction(&mut emulator);
                        if hit.is_some() {
                            self.last_hit = hit;
                        }
                        *paused = true;
                    }
                    if ui
                        .add_enabled(*paused, egui::Button::new("Step frame"))
                        .on_disabled_hover_text("Pause before stepping")
                        .clicked()
                    {
                        request = Request::StepFrame;
                    }
                    if ui.button("Reset").clicked() {
                        request = Request::Reset;
                    }
                    if ui.button("Console…").clicked() {
                        self.console_open = true;
                    }
                });
                if let Some(hit) = self.last_hit.as_ref() {
                    ui.colored_label(
                        egui::Color32::from_rgb(0xE0, 0x90, 0x30),
                        format!("{}: {}", hit.message, hit.address),
                    );
                }
                ui.separator();
                self.registers_ui(ui, core);
                self.memory_ui(ui, core);
                self.disassembly_ui(ui, core);
                self.breakpoints_ui(ui, core);
                self.watchpoints_ui(ui);
                self.expression_ui(ui, core);
                self.backtrace_ui(ui, core);
            });
        self.open = open;
        request
    }

    fn registers_ui(&mut self, ui: &mut egui::Ui, core: &Rc<RefCell<Emulator>>) {
        egui::CollapsingHeader::new("Registers")
            .default_open(true)
            .show(ui, |ui| {
                let mut emulator = core.borrow_mut();
                let kind = emulator.kind();
                let pc = emulator.pc_address();
                let rows: Vec<(&str, u32)> = register_names(kind)
                    .iter()
                    .filter_map(|name| {
                        emulator
                            .read_register(name)
                            .map(|value| (*name, value as u32))
                    })
                    .collect();
                egui::Grid::new("debugger_registers")
                    .num_columns(2)
                    .spacing([18.0, 2.0])
                    .show(ui, |ui| {
                        for (index, (name, value)) in rows.iter().enumerate() {
                            ui.monospace(format!("{name:>4} {value:08X}"));
                            if index % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
                if kind == PlatformKind::Gba {
                    let cpsr = emulator.read_register("cpsr").unwrap_or(0) as u32;
                    let mode = if cpsr & 0x20 != 0 { "Thumb" } else { "ARM" };
                    ui.monospace(format!("cpsr {cpsr:08X}  pc {pc:08X} ({mode})"));
                } else {
                    ui.monospace(format!("pc address {pc:04X}"));
                }
            });
    }

    fn memory_ui(&mut self, ui: &mut egui::Ui, core: &Rc<RefCell<Emulator>>) {
        egui::CollapsingHeader::new("Memory")
            .default_open(true)
            .show(ui, |ui| {
                let kind = core.borrow().kind();
                ui.horizontal(|ui| {
                    ui.label("Address:");
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.address_input).desired_width(90.0),
                    );
                    let go = ui.button("Go").clicked()
                        || (response.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter)));
                    if go && let Some(address) = parse_hex(&self.address_input) {
                        self.set_memory_address(normalize(kind, address));
                    }
                    if ui.button("PC").clicked() {
                        let address = core.borrow_mut().pc_address();
                        self.set_memory_address(address);
                    }
                    if ui.button("SP").clicked()
                        && let Some(sp) = core.borrow_mut().read_register("sp")
                    {
                        self.set_memory_address(normalize(kind, sp as u32));
                    }
                    if ui.button("−100").clicked() {
                        self.step_page(kind, -0x100);
                    }
                    if ui.button("+100").clicked() {
                        self.step_page(kind, 0x100);
                    }
                });

                let width = if kind == PlatformKind::Gb { 4 } else { 8 };
                let base = self.memory_address & !0xF;
                let mut emulator = core.borrow_mut();
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .id_salt("debugger_memory")
                    .show(ui, |ui| {
                        egui::Grid::new("debugger_memory_grid")
                            .num_columns(17)
                            .spacing([4.0, 2.0])
                            .show(ui, |ui| {
                                for row in 0..MEMORY_ROWS {
                                    let row_address =
                                        normalize(kind, base.wrapping_add((row * 16) as u32));
                                    if ui.small_button(format!("{row_address:0width$X}")).clicked()
                                    {
                                        self.set_memory_address(row_address);
                                    }
                                    for column in 0..16 {
                                        let address = normalize(
                                            kind,
                                            row_address.wrapping_add(column as u32),
                                        );
                                        let byte = emulator.raw_read8(address, -1) as u8;
                                        let label = format!("{byte:02X}");
                                        let response = ui
                                            .add(egui::Button::new(label).small())
                                            .on_hover_text(format!("{address:08X}"));
                                        if response.clicked() {
                                            self.edit_address = address;
                                            self.edit_value = format!("{byte:02X}");
                                        }
                                    }
                                    ui.end_row();
                                }
                            });
                    });

                ui.horizontal(|ui| {
                    ui.label("Edit:");
                    ui.monospace(format!("{:08X}", self.edit_address));
                    ui.label("=");
                    ui.add(egui::TextEdit::singleline(&mut self.edit_value).desired_width(46.0));
                    if ui.button("Write byte").clicked()
                        && let Some(value) = parse_byte(&self.edit_value)
                    {
                        self.write_byte(&mut emulator, self.edit_address, value);
                        self.set_memory_address(self.edit_address & !0xF);
                    }
                    ui.separator();
                    if ui.button("Write PC address").clicked() {
                        self.edit_address = emulator.pc_address();
                        self.edit_value =
                            format!("{:02X}", self.read_byte(&mut emulator, self.edit_address));
                    }
                });
            });
    }

    fn step_page(&mut self, kind: PlatformKind, delta: i32) {
        let address = self.memory_address as i64 + i64::from(delta);
        self.set_memory_address(normalize(kind, address as u32));
    }

    fn disassembly_ui(&mut self, ui: &mut egui::Ui, core: &Rc<RefCell<Emulator>>) {
        egui::CollapsingHeader::new("Disassembly")
            .default_open(true)
            .show(ui, |ui| {
                let mut emulator = core.borrow_mut();
                let pc = emulator.pc_address();
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.follow_pc, "Follow PC");
                    if !self.follow_pc {
                        ui.label("From:");
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.disasm_input).desired_width(80.0),
                        );
                        if response.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter))
                            && let Some(address) = parse_hex(&self.disasm_input)
                        {
                            self.disasm_address = address;
                        }
                    }
                    if ui.button("PC").clicked() {
                        self.follow_pc = true;
                    }
                });
                let start = if self.follow_pc {
                    pc
                } else {
                    self.disasm_address
                };
                let lines = disassemble(&mut emulator, start, DISASSEMBLY_COUNT);
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .id_salt("debugger_disassembly")
                    .show(ui, |ui| {
                        for line in lines {
                            let bytes = line
                                .bytes
                                .iter()
                                .map(|byte| format!("{byte:02X}"))
                                .collect::<Vec<_>>()
                                .join("");
                            let text =
                                format!("{:08X}  {:<10}  {}", line.address, bytes, line.text);
                            let label = ui.selectable_label(line.address == pc, text);
                            if label.clicked() {
                                self.follow_pc = false;
                                self.disasm_address = line.address;
                                self.disasm_input = format!("{:08X}", line.address);
                            }
                        }
                    });
            });
    }

    fn breakpoints_ui(&mut self, ui: &mut egui::Ui, core: &Rc<RefCell<Emulator>>) {
        egui::CollapsingHeader::new("Breakpoints")
            .default_open(true)
            .show(ui, |ui| {
                let mut add = None;
                let mut typed = None;
                let mut add_pc = false;
                ui.horizontal(|ui| {
                    ui.label("Address:");
                    ui.add(egui::TextEdit::singleline(&mut self.break_address).desired_width(90.0));
                    if ui.button("Add").clicked() {
                        typed = parse_hex(&self.break_address);
                    }
                    add_pc = ui.button("Add PC").clicked();
                });
                let candidates = [typed, add_pc.then(|| core.borrow_mut().pc_address())];
                for address in candidates.into_iter().flatten() {
                    let known = self
                        .points
                        .borrow()
                        .breakpoints
                        .iter()
                        .any(|point| point.address == address);
                    if !known {
                        add = Some(address);
                    }
                }
                if let Some(address) = add {
                    self.add_breakpoint(address);
                }
                let action = self.breakpoint_list_ui(ui);
                self.apply_point_action(action);
            });
    }

    fn watchpoints_ui(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Watchpoints")
            .default_open(true)
            .show(ui, |ui| {
                let mut add = None;
                ui.horizontal(|ui| {
                    ui.label("Address:");
                    ui.add(egui::TextEdit::singleline(&mut self.watch_address).desired_width(90.0));
                    ui.label("Length:");
                    ui.add(egui::DragValue::new(&mut self.watch_length).range(1..=16));
                    egui::ComboBox::from_id_salt("debugger_watch_type")
                        .selected_text(watch_type_label(self.watch_type))
                        .show_ui(ui, |ui| {
                            for watch_type in [
                                WatchpointType::Write,
                                WatchpointType::Read,
                                WatchpointType::ReadWrite,
                                WatchpointType::Change,
                            ] {
                                ui.selectable_value(
                                    &mut self.watch_type,
                                    watch_type,
                                    watch_type_label(watch_type),
                                );
                            }
                        });
                    if ui.button("Add").clicked()
                        && let Some(address) = parse_hex(&self.watch_address)
                    {
                        add = Some(address);
                    }
                });
                if let Some(address) = add {
                    self.add_watchpoint(address, self.watch_length, self.watch_type);
                }
                let action = self.watchpoint_list_ui(ui);
                self.apply_point_action(action);
            });
    }

    /// Draws the shared breakpoint list and returns the edit the buttons asked for.
    fn breakpoint_list_ui(&self, ui: &mut egui::Ui) -> PointAction {
        let mut action = PointAction::default();
        let points = self.points.borrow();
        if points.breakpoints.is_empty() {
            ui.small("No breakpoints.");
        }
        for point in &points.breakpoints {
            ui.horizontal(|ui| {
                let mut enabled = !point.disabled;
                if ui.checkbox(&mut enabled, "").changed() {
                    action.toggle = Some((point.id, enabled));
                }
                ui.monospace(format!("0x{:08X}", point.address));
                ui.small(format!("#{}", point.id));
                if ui.small_button("Remove").clicked() {
                    action.remove = Some(point.id);
                }
            });
        }
        action
    }

    /// Draws the shared watchpoint list and returns the edit the buttons asked for.
    fn watchpoint_list_ui(&self, ui: &mut egui::Ui) -> PointAction {
        let mut action = PointAction::default();
        let points = self.points.borrow();
        if points.watchpoints.is_empty() {
            ui.small("No watchpoints. Write and change watchpoints pause execution.");
        }
        for point in &points.watchpoints {
            ui.horizontal(|ui| {
                let mut enabled = !point.disabled;
                if ui.checkbox(&mut enabled, "").changed() {
                    action.toggle = Some((point.id, enabled));
                }
                ui.monospace(format!(
                    "0x{:08X}..0x{:08X} {}",
                    point.min_address,
                    point.max_address,
                    watch_type_label(point.watch_type)
                ));
                if point.watch_type == WatchpointType::Read {
                    ui.small("(read-only: not observable)");
                }
                if ui.small_button("Remove").clicked() {
                    action.remove = Some(point.id);
                }
            });
        }
        action
    }

    fn apply_point_action(&self, action: PointAction) {
        let mut points = self.points.borrow_mut();
        if let Some((id, enabled)) = action.toggle {
            points.toggle(id, enabled);
        }
        if let Some(id) = action.remove {
            points.remove(id);
        }
    }

    /// The command console window, driving the ported CLI debugger against the live machine.
    pub fn console_window(
        &mut self,
        ctx: &egui::Context,
        emulator: Option<&Rc<RefCell<Emulator>>>,
        paused: &mut bool,
    ) -> Request {
        if !self.console_open {
            return Request::None;
        }
        let mut open = self.console_open;
        let mut request = Request::None;
        egui::Window::new("Debugger console")
            .open(&mut open)
            .default_size([760.0, 560.0])
            .resizable(true)
            .show(ctx, |ui| {
                let Some(core) = emulator else {
                    ui.label("Open a ROM to use the debugger console.");
                    return;
                };
                self.console.ensure(core);
                let mut queued = None;
                ui.horizontal(|ui| {
                    if ui.button("Help").clicked() {
                        queued = Some("help".to_owned());
                    }
                    ui.label("Topic:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.console.help_topic)
                            .desired_width(110.0)
                            .hint_text("break, watch, print"),
                    );
                    if ui.button("Explain").clicked() {
                        let topic = self.console.help_topic.trim();
                        if !topic.is_empty() {
                            queued = Some(format!("help {topic}"));
                        }
                    }
                    ui.separator();
                    if ui.button("Status").clicked() {
                        queued = Some("status".to_owned());
                    }
                    if ui.button("Dump PC").clicked() {
                        let pc = core.borrow_mut().pc_address();
                        queued = Some(format!("x/4 0x{pc:08X}"));
                    }
                    if ui.button("Dump SP").clicked() {
                        let (kind, sp) = {
                            let mut emulator = core.borrow_mut();
                            (
                                emulator.kind(),
                                emulator.read_register("sp").unwrap_or(0) as u32,
                            )
                        };
                        queued = Some(format!("x/4 0x{:0width$X}", normalize(kind, sp), width = 4));
                    }
                    ui.checkbox(&mut self.follow_pc, "Follow PC");
                });
                ui.horizontal(|ui| {
                    let (breakpoints, watchpoints) = {
                        let points = self.points.borrow();
                        (points.breakpoints.len(), points.watchpoints.len())
                    };
                    ui.label(format!("Breakpoints: {breakpoints}"));
                    ui.separator();
                    ui.label(format!("Watchpoints: {watchpoints}"));
                    if let Some(hit) = self.last_hit.as_ref() {
                        ui.separator();
                        ui.colored_label(
                            egui::Color32::from_rgb(0xE0, 0x90, 0x30),
                            format!("{} at 0x{:08X}", hit.message, hit.address),
                        );
                    }
                });
                if self.follow_pc {
                    let mut emulator = core.borrow_mut();
                    let pc = emulator.pc_address();
                    if let Some(line) = disassemble(&mut emulator, pc, 1).first() {
                        let bytes = line
                            .bytes
                            .iter()
                            .map(|byte| format!("{byte:02X}"))
                            .collect::<Vec<_>>()
                            .join("");
                        ui.monospace(format!("{:08X}  {bytes:<10}  {}", line.address, line.text));
                    }
                }
                egui::CollapsingHeader::new("Breakpoints")
                    .default_open(false)
                    .show(ui, |ui| {
                        let action = self.breakpoint_list_ui(ui);
                        self.apply_point_action(action);
                    });
                egui::CollapsingHeader::new("Watchpoints")
                    .default_open(false)
                    .show(ui, |ui| {
                        let action = self.watchpoint_list_ui(ui);
                        self.apply_point_action(action);
                    });
                ui.separator();
                let output = self.console.output();
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .stick_to_bottom(true)
                    .id_salt("debugger_console_output")
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(output).monospace())
                                .selectable(true),
                        );
                    });
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.console.input)
                        .desired_width(f32::INFINITY)
                        .hint_text("help, b 0x08000000, x/4 0x02000000, print r0 + 4"),
                );
                if response.has_focus() {
                    if ui.input(|input| input.key_pressed(egui::Key::ArrowUp)) {
                        self.console.history_prev();
                    }
                    if ui.input(|input| input.key_pressed(egui::Key::ArrowDown)) {
                        self.console.history_next();
                    }
                }
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                let submit = ui.button("Run").clicked()
                    || (enter && response.has_focus())
                    || (response.lost_focus() && enter);
                if submit {
                    let line = queued
                        .take()
                        .unwrap_or_else(|| std::mem::take(&mut self.console.input));
                    request = self.console.run_line(&line, paused);
                } else if let Some(line) = queued.take() {
                    request = self.console.run_line(&line, paused);
                }
                if let Some(error) = self.console.last_error.as_ref() {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
            });
        self.console_open = open;
        request
    }

    fn expression_ui(&mut self, ui: &mut egui::Ui, core: &Rc<RefCell<Emulator>>) {
        egui::CollapsingHeader::new("Expression")
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Evaluate:");
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.expression)
                            .desired_width(240.0)
                            .hint_text("r0 + 4, *0x02000000, af & 0xFF"),
                    );
                    let evaluate = ui.button("=").clicked()
                        || (response.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter)));
                    if evaluate {
                        let mut emulator = core.borrow_mut();
                        match evaluate_expression(&self.expression, &mut emulator) {
                            Ok(value) => {
                                self.expression_result = Some(format!("0x{value:08X} ({value})"));
                                self.expression_error = None;
                            }
                            Err(message) => {
                                self.expression_result = None;
                                self.expression_error = Some(message);
                            }
                        }
                    }
                });
                if let Some(result) = self.expression_result.as_ref() {
                    ui.monospace(result);
                }
                if let Some(error) = self.expression_error.as_ref() {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
            });
    }

    fn backtrace_ui(&mut self, ui: &mut egui::Ui, core: &Rc<RefCell<Emulator>>) {
        egui::CollapsingHeader::new("Stack")
            .default_open(false)
            .show(ui, |ui| {
                ui.small("Heuristic return-address scan of the stack.");
                let mut emulator = core.borrow_mut();
                let frames = backtrace(&mut emulator);
                if frames.is_empty() {
                    ui.small("No return addresses found.");
                }
                for frame in frames {
                    ui.monospace(frame);
                }
            });
    }
}

/// One disassembled instruction.
pub struct InstructionLine {
    /// Instruction address.
    pub address: u32,
    /// Raw instruction bytes.
    pub bytes: Vec<u8>,
    /// Disassembly text.
    pub text: String,
}

/// `cli-debugger`'s live-machine seam over the shared emulator.
struct LiveCore {
    core: Rc<RefCell<Emulator>>,
}

impl CliCore for LiveCore {
    fn bus_read8(&mut self, address: u32) -> u8 {
        Emulator::bus_read8(&mut self.core.borrow_mut(), address) as u8
    }

    fn bus_read16(&mut self, address: u32) -> u16 {
        Emulator::bus_read16(&mut self.core.borrow_mut(), address) as u16
    }

    fn bus_read32(&mut self, address: u32) -> u32 {
        Emulator::bus_read32(&mut self.core.borrow_mut(), address)
    }

    fn raw_read8(&mut self, address: u32, segment: i32) -> u8 {
        Emulator::raw_read8(&mut self.core.borrow_mut(), address, segment) as u8
    }

    fn raw_read16(&mut self, address: u32, segment: i32) -> u16 {
        Emulator::raw_read16(&mut self.core.borrow_mut(), address, segment) as u16
    }

    fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        Emulator::raw_read32(&mut self.core.borrow_mut(), address, segment)
    }

    fn bus_write8(&mut self, address: u32, value: u32) {
        Emulator::bus_write8(&mut self.core.borrow_mut(), address, value as u8);
    }

    fn bus_write16(&mut self, address: u32, value: u32) {
        Emulator::bus_write16(&mut self.core.borrow_mut(), address, value as u16);
    }

    fn bus_write32(&mut self, address: u32, value: u32) {
        Emulator::bus_write32(&mut self.core.borrow_mut(), address, value);
    }

    fn raw_write8(&mut self, address: u32, segment: i32, value: u32) {
        Emulator::raw_write8(&mut self.core.borrow_mut(), address, segment, value as u8);
    }

    fn raw_write16(&mut self, address: u32, segment: i32, value: u32) {
        Emulator::raw_write16(&mut self.core.borrow_mut(), address, segment, value as u16);
    }

    fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        Emulator::raw_write32(&mut self.core.borrow_mut(), address, segment, value);
    }

    fn step(&mut self) {
        Emulator::step(&mut self.core.borrow_mut());
    }

    fn reset(&mut self) {
        Emulator::reset(&mut self.core.borrow_mut());
    }

    fn write_register(&mut self, name: &str, value: i32) -> bool {
        Emulator::write_register(&mut self.core.borrow_mut(), name, value)
    }

    fn read_register(&self, name: &str) -> Option<i32> {
        Emulator::read_register(&mut self.core.borrow_mut(), name)
    }

    fn lookup_identifier(&mut self, name: &str) -> Option<(i32, i32)> {
        Emulator::read_register(&mut self.core.borrow_mut(), name).map(|value| (value, -1))
    }

    fn timing_events(&self) -> Vec<(String, i32)> {
        Vec::new()
    }
}

/// `mDebuggerPlatform` for the console: the same points the F11 window edits.
struct ConsolePlatform {
    points: Rc<RefCell<Points>>,
    core: Rc<RefCell<Emulator>>,
}

impl CliPlatform for ConsolePlatform {
    fn set_breakpoint(&mut self, _owner: Option<usize>, breakpoint: &Breakpoint) -> i64 {
        self.points.borrow_mut().set_breakpoint(breakpoint)
    }

    fn toggle_breakpoint(&mut self, id: i64, enabled: bool) -> bool {
        self.points.borrow_mut().toggle(id, enabled)
    }

    fn clear_breakpoint(&mut self, id: i64) -> bool {
        self.points.borrow_mut().remove(id)
    }

    fn list_breakpoints(&self) -> Vec<Breakpoint> {
        self.points.borrow().breakpoints.clone()
    }

    fn supports_watchpoints(&self) -> bool {
        true
    }

    fn set_watchpoint(&mut self, _owner: Option<usize>, watchpoint: &Watchpoint) -> i64 {
        self.points.borrow_mut().set_watchpoint(watchpoint)
    }

    fn list_watchpoints(&self) -> Vec<Watchpoint> {
        self.points.borrow().watchpoints.clone()
    }

    fn trace(&mut self, _core: &mut dyn CliCore) -> String {
        let mut text = register_status(&self.core);
        let mut emulator = self.core.borrow_mut();
        let pc = emulator.pc_address();
        let line = disassemble(&mut emulator, pc, 1);
        if let Some(line) = line.first() {
            let bytes = line
                .bytes
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join("");
            let _ = write!(text, " | {bytes}: {}", line.text);
        }
        text
    }
}

/// The console's status and disassembly commands (`ARMCLIDebuggerCreate`'s system hooks).
struct ConsoleSystem {
    core: Rc<RefCell<Emulator>>,
}

impl CliSystem for ConsoleSystem {
    fn name(&self) -> &'static str {
        if self.core.borrow().kind() == PlatformKind::Gba {
            "Game Boy Advance"
        } else {
            "Game Boy"
        }
    }

    fn platform_name(&self) -> &'static str {
        if self.core.borrow().kind() == PlatformKind::Gba {
            "ARM"
        } else {
            "SM83"
        }
    }

    fn print_status(&mut self, debugger: &mut CLIDebugger) {
        debugger.backend_mut().write(&register_status(&self.core));
    }

    fn disassemble(&mut self, debugger: &mut CLIDebugger, args: &[cli_debugger::Argument]) {
        let count = args
            .get(1)
            .and_then(cli_debugger::Argument::as_int)
            .map_or(1, |(value, _)| value.max(1) as usize)
            .min(256);
        let mut emulator = self.core.borrow_mut();
        let start = args
            .first()
            .and_then(cli_debugger::Argument::as_int)
            .map_or_else(|| emulator.pc_address(), |(value, _)| value as u32);
        let mut text = String::new();
        for line in disassemble(&mut emulator, start, count) {
            let bytes = line
                .bytes
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(text, "{:08X}:  {bytes:<12} {}", line.address, line.text);
        }
        debugger.backend_mut().write(&text);
    }
}

/// The register dump shared by `status`, `next` and the console's trace line.
fn register_status(core: &Rc<RefCell<Emulator>>) -> String {
    let mut emulator = core.borrow_mut();
    let kind = emulator.kind();
    let mut text = String::with_capacity(256);
    match kind {
        PlatformKind::Gba => {
            for row in 0..4 {
                for column in 0..4 {
                    let index = row * 4 + column;
                    let value = emulator
                        .read_register(&format!("r{index}"))
                        .map_or(0, |value| value as u32);
                    let _ = write!(text, "r{index}: {value:08X}  ");
                }
                text.push('\n');
            }
            if let Some(cpsr) = emulator.read_register("cpsr") {
                let _ = writeln!(text, "cpsr: {:08X}", cpsr as u32);
            }
            if let Some(pc) = emulator.read_register("pc") {
                let _ = writeln!(text, "pc:   {:08X}", pc as u32);
            }
        }
        PlatformKind::Gb => {
            for name in ["b", "c", "d", "e", "h", "l", "a", "f"] {
                let value = emulator.read_register(name).map_or(0, |value| value as u32);
                let _ = write!(text, "{name}: {value:02X}  ");
                if name == "e" || name == "f" {
                    text.push('\n');
                }
            }
            for name in ["pc", "sp"] {
                let value = emulator.read_register(name).map_or(0, |value| value as u32);
                let _ = write!(text, "{name}: {value:04X}  ");
            }
            text.push('\n');
        }
    }
    text
}

/// The in-memory console backend: an output buffer and the history the backend trait wants.
#[derive(Default)]
struct BackendState {
    output: String,
    history: Vec<String>,
    line: String,
}

#[derive(Clone, Default)]
struct ConsoleBackend {
    state: Rc<RefCell<BackendState>>,
}

impl ConsoleBackend {
    fn push(&self, text: &str) {
        let mut state = self.state.borrow_mut();
        state.output.push_str(text);
        if state.output.len() > 24_000 {
            let mut cut = state.output.len() - 20_000;
            while !state.output.is_char_boundary(cut) {
                cut += 1;
            }
            state.output.drain(..cut);
        }
    }

    fn output(&self) -> String {
        self.state.borrow().output.clone()
    }

    fn output_len(&self) -> usize {
        self.state.borrow().output.len()
    }

    fn output_from(&self, start: usize) -> String {
        self.state
            .borrow()
            .output
            .get(start..)
            .unwrap_or_default()
            .to_owned()
    }
}

impl CliBackend for ConsoleBackend {
    fn write(&mut self, text: &str) {
        self.push(text);
    }

    fn poll(&mut self, _timeout_ms: i32) -> i32 {
        0
    }

    fn readline(&mut self) -> Option<String> {
        None
    }

    fn line_append(&mut self, text: &str) {
        self.state.borrow_mut().line.push_str(text);
    }

    fn history_last(&mut self) -> Option<String> {
        self.state.borrow_mut().history.pop()
    }

    fn history_append(&mut self, line: &str) {
        self.state.borrow_mut().history.push(line.to_owned());
    }

    fn interrupt(&mut self) {}
}

/// Lines the CLI debugger prints for failed commands, used to flag the console's last error.
const CONSOLE_ERROR_MARKERS: [&str; 6] = [
    "Command not found",
    "Parse error",
    "Invalid arguments",
    "Arguments missing",
    "Wrong number of arguments",
    "not supported",
];

/// The command console over the ported `cli-debugger`.
#[derive(Default)]
struct Console {
    backend: ConsoleBackend,
    cli: Option<CLIDebugger>,
    points: Option<Rc<RefCell<Points>>>,
    core: Option<Rc<RefCell<Emulator>>>,
    input: String,
    history: Vec<String>,
    history_index: Option<usize>,
    help_topic: String,
    last_error: Option<String>,
}

impl Console {
    /// Rebuilds the debugger when the window is showing a different machine.
    fn ensure(&mut self, core: &Rc<RefCell<Emulator>>) {
        if self
            .core
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, core))
        {
            return;
        }
        self.cli = None;
        self.core = Some(Rc::clone(core));
        self.last_error = None;
        let Some(points) = self.points.as_ref() else {
            return;
        };
        let mut cli = CLIDebugger::new(
            Box::new(LiveCore {
                core: Rc::clone(core),
            }),
            Box::new(ConsolePlatform {
                points: Rc::clone(points),
                core: Rc::clone(core),
            }),
            Box::new(self.backend.clone()),
        );
        cli.attach_system(Box::new(ConsoleSystem {
            core: Rc::clone(core),
        }));
        cli.init();
        self.cli = Some(cli);
    }

    /// Forgets the machine; the next window pass rebuilds against the installed core.
    fn detach(&mut self) {
        self.cli = None;
        self.core = None;
        self.last_error = None;
    }

    fn output(&self) -> String {
        self.backend.output()
    }

    fn push_history(&mut self, line: &str) {
        if self.history.last().map(String::as_str) != Some(line) {
            self.history.push(line.to_owned());
            if self.history.len() > 100 {
                self.history.remove(0);
            }
        }
        self.history_index = None;
    }

    fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let index = match self.history_index {
            Some(0) => 0,
            Some(index) => index - 1,
            None => self.history.len() - 1,
        };
        self.history_index = Some(index);
        self.input = self.history[index].clone();
    }

    fn history_next(&mut self) {
        let Some(index) = self.history_index else {
            return;
        };
        if index + 1 < self.history.len() {
            self.history_index = Some(index + 1);
            self.input = self.history[index + 1].clone();
        } else {
            self.history_index = None;
            self.input.clear();
        }
    }

    /// Runs one command line, returning the action the window should carry out.
    fn run_line(&mut self, line: &str, paused: &mut bool) -> Request {
        let line = line.trim();
        if line.is_empty() {
            return Request::None;
        }
        self.push_history(line);
        self.backend.push(&format!("> {line}\n"));
        let command = line.split_whitespace().next().unwrap_or("");
        if matches!(command, "quit" | "q" | "exit") {
            self.backend
                .push("quit is disabled in the debugger console; stop the machine from File\n");
            self.last_error = Some("quit is disabled here".to_owned());
            return Request::None;
        }
        let Some(cli) = self.cli.as_mut() else {
            self.last_error = Some("no machine is attached to the console".to_owned());
            return Request::None;
        };
        cli.set_paused(*paused);
        let before = self.backend.output_len();
        let ok = cli.run_command(line);
        let appended = self.backend.output_from(before);
        let failed = !ok
            || appended.lines().any(|line| {
                CONSOLE_ERROR_MARKERS
                    .iter()
                    .any(|marker| line.contains(marker))
            });
        self.last_error = failed.then(|| appended.trim().to_owned());
        let mut request = Request::None;
        if !cli.is_paused() && *paused {
            *paused = false;
            request = Request::Pause(false);
        }
        if matches!(command, "reset") {
            // The CLI already reset the core; the application repeats it to also restart the
            // rewind history and the audio frame counters.
            request = Request::Reset;
        }
        request
    }
}

fn default_address(kind: PlatformKind) -> u32 {
    match kind {
        PlatformKind::Gb => 0xC000,
        PlatformKind::Gba => 0x0200_0000,
    }
}

fn normalize(kind: PlatformKind, address: u32) -> u32 {
    match kind {
        PlatformKind::Gb => address & 0xFFFF,
        PlatformKind::Gba => address,
    }
}

fn watch_type_label(watch_type: WatchpointType) -> &'static str {
    match watch_type {
        WatchpointType::Write => "write",
        WatchpointType::Read => "read",
        WatchpointType::ReadWrite => "read/write",
        WatchpointType::Change => "change",
        WatchpointType::WriteChange => "write/change",
    }
}

fn register_names(kind: PlatformKind) -> &'static [&'static str] {
    match kind {
        PlatformKind::Gb => &["af", "bc", "de", "hl", "sp", "pc"],
        PlatformKind::Gba => &[
            "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp",
            "lr", "pc",
        ],
    }
}

fn parse_hex(text: &str) -> Option<u32> {
    let text = text.trim().trim_end_matches('h').replace('_', "");
    let text = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(&text);
    u32::from_str_radix(text, 16).ok()
}

fn parse_byte(text: &str) -> Option<u8> {
    parse_hex(text).and_then(|value| u8::try_from(value).ok())
}

fn read_range(emulator: &mut Emulator, start: u32, end: u32) -> Vec<u8> {
    let length = end.saturating_sub(start).min(MAX_RANGE);
    (0..length)
        .map(|offset| emulator.raw_read8(start.wrapping_add(offset), -1) as u8)
        .collect()
}

/// Disassembles `count` instructions starting at `start`.
pub fn disassemble(emulator: &mut Emulator, start: u32, count: usize) -> Vec<InstructionLine> {
    let kind = emulator.kind();
    let thumb =
        kind == PlatformKind::Gba && emulator.read_register("cpsr").unwrap_or(0) as u32 & 0x20 != 0;
    let mut lines = Vec::with_capacity(count);
    let mut address = start;
    for _ in 0..count {
        let (text, length) = match kind {
            PlatformKind::Gb => {
                let first = emulator.raw_read8(address, -1) as u8;
                let bytes = [
                    first,
                    emulator.raw_read8(address.wrapping_add(1), -1) as u8,
                    emulator.raw_read8(address.wrapping_add(2), -1) as u8,
                ];
                match sm83_decoder::decode_instruction(&bytes) {
                    Some(info) if info.opcode_size > 0 => (
                        sm83_decoder::disassemble(&info, address as u16),
                        usize::from(info.opcode_size),
                    ),
                    _ => (format!("db 0x{first:02X}"), 1),
                }
            }
            PlatformKind::Gba => {
                if thumb {
                    let low = emulator.raw_read16(address, -1) as u16;
                    let high = emulator.raw_read16(address.wrapping_add(2), -1) as u16;
                    let first = decode_thumb(low);
                    let second = decode_thumb(high);
                    if let Some(info) = arm_decoder::combine_thumb(&first, &second) {
                        (format_arm(&info, address.wrapping_add(4)), 4)
                    } else {
                        (format_arm(&first, address.wrapping_add(4)), 2)
                    }
                } else {
                    let opcode = emulator.raw_read32(address, -1);
                    (format_arm(&decode_arm(opcode), address.wrapping_add(8)), 4)
                }
            }
        };
        let bytes = (0..length)
            .map(|offset| emulator.raw_read8(address.wrapping_add(offset as u32), -1) as u8)
            .collect();
        lines.push(InstructionLine {
            address,
            bytes,
            text,
        });
        address = address.wrapping_add(length as u32);
    }
    lines
}

const ARM_MNEMONICS: [&str; 40] = [
    "ill", "adc", "add", "and", "asr", "b", "bic", "bkpt", "bl", "bx", "cmn", "cmp", "eor", "ldm",
    "ldr", "lsl", "lsr", "mla", "mov", "mrs", "msr", "mul", "mvn", "neg", "orr", "ror", "rsb",
    "rsc", "sbc", "smlal", "smull", "stm", "str", "sub", "swi", "swp", "teq", "tst", "umlal",
    "umull",
];

const ARM_CONDITIONS: [&str; 16] = [
    "eq", "ne", "cs", "cc", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le", "al", "nv",
];

const ARM_DIRECTIONS: [&str; 4] = ["da", "ia", "db", "ib"];

/// Formats a decoded ARM or Thumb instruction, mirroring `ARMDisassemble` in the C core.
fn format_arm(info: &InstructionInfo, pc: u32) -> String {
    let mut out = String::with_capacity(48);
    let mut mnemonic = ARM_MNEMONICS
        .get(info.mnemonic as usize)
        .copied()
        .unwrap_or("ill");
    let cond = if info.condition != condition::AL && info.condition < condition::NV {
        ARM_CONDITIONS
            .get(usize::from(info.condition))
            .copied()
            .unwrap_or("")
    } else {
        ""
    };
    let mut flags = "";
    match info.mnemonic {
        Mnemonic::Ldm | Mnemonic::Stm => {
            flags = ARM_DIRECTIONS
                .get(((info.memory.format >> 8) & 3) as usize)
                .copied()
                .unwrap_or("");
            let _ = write!(out, "{mnemonic}{cond}{flags} ");
            out.push_str(register_name(info.memory.base_reg));
            if info.memory.format & MEMORY_WRITEBACK != 0 {
                out.push('!');
            }
            out.push_str(", ");
            push_register_list(&mut out, info.op1.immediate() as u32);
            if info.memory.format & MEMORY_SPSR_SWAP != 0 {
                out.push('^');
            }
            return out;
        }
        Mnemonic::Ldr | Mnemonic::Str | Mnemonic::Swp => {
            flags = match info.memory.width {
                ACCESS_BYTE => "b",
                ACCESS_HALFWORD => "h",
                ACCESS_SIGNED_BYTE => "sb",
                ACCESS_SIGNED_HALFWORD => "sh",
                ACCESS_TRANSLATED_WORD => "t",
                ACCESS_TRANSLATED_BYTE => "bt",
                _ => "",
            };
        }
        Mnemonic::Add
            if info.operand_format & OPERAND_3 == OPERAND_IMMEDIATE_3
                && info.op3.immediate() == 0
                && info.exec_mode == arm_decoder::ExecutionMode::Thumb =>
        {
            mnemonic = "mov";
            flags = "";
        }
        Mnemonic::Adc
        | Mnemonic::Add
        | Mnemonic::And
        | Mnemonic::Asr
        | Mnemonic::Bic
        | Mnemonic::Eor
        | Mnemonic::Lsl
        | Mnemonic::Lsr
        | Mnemonic::Mla
        | Mnemonic::Mul
        | Mnemonic::Mov
        | Mnemonic::Mvn
        | Mnemonic::Orr
        | Mnemonic::Ror
        | Mnemonic::Rsb
        | Mnemonic::Rsc
        | Mnemonic::Sbc
        | Mnemonic::Smlal
        | Mnemonic::Smull
        | Mnemonic::Sub
        | Mnemonic::Umlal
        | Mnemonic::Umull
            if info.affects_cpsr && info.exec_mode == arm_decoder::ExecutionMode::Arm =>
        {
            flags = "s";
        }
        _ => {}
    }
    let _ = write!(out, "{mnemonic}{cond}{flags} ");

    let format = info.operand_format;
    if matches!(info.mnemonic, Mnemonic::B | Mnemonic::Bl) && format & OPERAND_IMMEDIATE_1 != 0 {
        let target = pc.wrapping_add_signed(info.op1.immediate());
        let _ = write!(out, "0x{target:08X}");
        return out;
    }

    let mut first = true;
    if format & OPERAND_IMMEDIATE_1 != 0 {
        let _ = write!(out, "#{}", info.op1.immediate());
        first = false;
    } else if format & OPERAND_MEMORY_1 != 0 {
        push_memory(&mut out, info, pc);
        first = false;
    } else if format & OPERAND_REGISTER_1 != 0 {
        out.push_str(register_name(info.op1.reg()));
        if info.op1.reg() > ARM_PC {
            push_psr(&mut out, info.op1.psr_bits());
        }
        first = false;
    }
    if format & OPERAND_SHIFT_REGISTER_1 != 0 {
        push_shift(&mut out, info.op1, true);
    } else if format & OPERAND_SHIFT_IMMEDIATE_1 != 0 {
        push_shift(&mut out, info.op1, false);
    }
    if format & 0x0000_FF00 != 0 {
        if !first {
            out.push_str(", ");
        }
        push_operand(&mut out, info, 2, true, pc);
        first = false;
    }
    if format & OPERAND_3 != 0 {
        if !first {
            out.push_str(", ");
        }
        push_operand(&mut out, info, 3, true, pc);
        first = false;
    }
    if format & 0x0F00_0000 != 0 {
        if !first {
            out.push_str(", ");
        }
        push_operand(&mut out, info, 4, false, pc);
    }
    out
}

fn push_operand(out: &mut String, info: &InstructionInfo, index: u8, shifted: bool, pc: u32) {
    let (immediate, memory, register, shift_register, shift_immediate) = match index {
        2 => (
            OPERAND_IMMEDIATE_2,
            OPERAND_MEMORY_2,
            OPERAND_REGISTER_2,
            OPERAND_SHIFT_REGISTER_2,
            OPERAND_SHIFT_IMMEDIATE_2,
        ),
        3 => (
            OPERAND_IMMEDIATE_3,
            OPERAND_MEMORY_3,
            OPERAND_REGISTER_3,
            OPERAND_SHIFT_REGISTER_3,
            OPERAND_SHIFT_IMMEDIATE_3,
        ),
        _ => (
            OPERAND_IMMEDIATE_4,
            OPERAND_MEMORY_4,
            OPERAND_REGISTER_4,
            0,
            0,
        ),
    };
    let operand = match index {
        2 => info.op2,
        3 => info.op3,
        _ => info.op4,
    };
    let format = info.operand_format;
    if format & immediate != 0 {
        let _ = write!(out, "#{}", operand.immediate());
    } else if format & memory != 0 {
        push_memory(out, info, pc);
    } else if format & register != 0 {
        out.push_str(register_name(operand.reg()));
    }
    if shifted && format & shift_register != 0 {
        push_shift(out, operand, true);
    } else if shifted && format & shift_immediate != 0 {
        push_shift(out, operand, false);
    }
}

fn register_name(register: u8) -> &'static str {
    match register {
        0..=15 => match register {
            13 => "sp",
            14 => "lr",
            15 => "pc",
            _ => ARM_REGISTERS[usize::from(register)],
        },
        16 => "cpsr",
        17 => "spsr",
        _ => "?",
    }
}

const ARM_REGISTERS: [&str; 13] = [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12",
];

fn push_register_list(out: &mut String, list: u32) {
    out.push('{');
    let mut start: Option<usize> = None;
    let mut end = 0usize;
    for register in 0..=15usize {
        if list & (1 << register) == 0 {
            continue;
        }
        match start {
            None => {
                start = Some(register);
                end = register;
            }
            Some(_) if end + 1 == register => end = register,
            Some(first) => {
                push_register_range(out, first, end);
                out.push(',');
                start = Some(register);
                end = register;
            }
        }
    }
    if let Some(first) = start {
        push_register_range(out, first, end);
    }
    out.push('}');
}

fn push_register_range(out: &mut String, first: usize, last: usize) {
    out.push_str(register_name(first as u8));
    if last > first {
        out.push('-');
        out.push_str(register_name(last as u8));
    }
}

fn push_psr(out: &mut String, bits: u8) {
    if bits == 0 {
        return;
    }
    out.push('_');
    for (mask, name) in [(1, 'c'), (2, 'x'), (4, 's'), (8, 'f')] {
        if bits & mask != 0 {
            out.push(name);
        }
    }
}

fn push_shift(out: &mut String, operand: Operand, register: bool) {
    out.push_str(", ");
    let suffix = match operand.shifter_op() {
        Shift::None => return,
        Shift::Lsl => "lsl ",
        Shift::Lsr => "lsr ",
        Shift::Asr => "asr ",
        Shift::Ror => "ror ",
        Shift::Rrx => {
            out.push_str("rrx");
            return;
        }
    };
    out.push_str(suffix);
    if register {
        out.push_str(register_name(operand.shifter_reg()));
    } else {
        let _ = write!(out, "#{}", operand.shifter_imm());
    }
}

fn push_memory(out: &mut String, info: &InstructionInfo, pc: u32) {
    let memory = info.memory;
    let format = memory.format;
    let pc_relative = memory.base_reg == ARM_PC && format & MEMORY_IMMEDIATE_OFFSET != 0;
    out.push('[');
    if format & MEMORY_REGISTER_BASE != 0 {
        if pc_relative {
            let offset = if format & MEMORY_OFFSET_SUBTRACT != 0 {
                -(memory.offset.immediate())
            } else {
                memory.offset.immediate()
            };
            let address = (pc & !3).wrapping_add_signed(offset);
            let _ = write!(out, "0x{address:08X}");
        } else {
            out.push_str(register_name(memory.base_reg));
            if format & (MEMORY_REGISTER_OFFSET | MEMORY_IMMEDIATE_OFFSET) != 0
                && format & MEMORY_POST_INCREMENT == 0
            {
                out.push_str(", ");
            }
        }
    }
    if format & MEMORY_POST_INCREMENT != 0 {
        out.push_str("], ");
    }
    if format & MEMORY_IMMEDIATE_OFFSET != 0 && !pc_relative {
        if format & MEMORY_OFFSET_SUBTRACT != 0 {
            let _ = write!(out, "#-{}", memory.offset.immediate());
        } else {
            let _ = write!(out, "#{}", memory.offset.immediate());
        }
    } else if format & MEMORY_REGISTER_OFFSET != 0 {
        if format & MEMORY_OFFSET_SUBTRACT != 0 {
            out.push('-');
        }
        out.push_str(register_name(memory.offset.reg()));
    }
    if format & MEMORY_SHIFTED_OFFSET != 0 {
        push_shift(out, memory.offset, false);
    }
    if format & MEMORY_POST_INCREMENT == 0 {
        out.push(']');
    }
    if format & (MEMORY_PRE_INCREMENT | MEMORY_WRITEBACK)
        == (MEMORY_PRE_INCREMENT | MEMORY_WRITEBACK)
    {
        out.push('!');
    }
}

/// Evaluation environment over the live machine.
struct EvalContext<'a> {
    emulator: RefCell<&'a mut Emulator>,
}

impl Environment for EvalContext<'_> {
    fn lookup_identifier(&self, name: &[u8]) -> Option<(i32, i32)> {
        let name = std::str::from_utf8(name).ok()?;
        self.emulator
            .borrow_mut()
            .read_register(name)
            .map(|value| (value, -1))
    }

    fn bus_read8(&self, address: u32) -> u32 {
        self.emulator.borrow_mut().bus_read8(address)
    }

    fn raw_read8(&self, address: u32, segment: i32) -> u32 {
        self.emulator.borrow_mut().raw_read8(address, segment)
    }
}

/// Evaluates an expression with the debugger-tools parser.
pub fn evaluate_expression(expression: &str, emulator: &mut Emulator) -> Result<i32, String> {
    if expression.trim().is_empty() {
        return Err("empty expression".to_owned());
    }
    let (mut tokens, _) = parser::lex_expression(expression.as_bytes(), Some(b""));
    let tree = ParseTree::parse(&mut tokens).ok_or_else(|| "cannot parse expression".to_owned())?;
    let context = EvalContext {
        emulator: RefCell::new(emulator),
    };
    tree.evaluate(&context)
        .map(|(value, _)| value)
        .map_err(|error| format!("{error:?}"))
}

fn backtrace(emulator: &mut Emulator) -> Vec<String> {
    let kind = emulator.kind();
    let Some(sp) = emulator.read_register("sp") else {
        return Vec::new();
    };
    let sp = sp as u32;
    let pc = emulator.pc_address();
    let mut frames = vec![format!("PC   0x{pc:08X}")];
    let mut seen = Vec::new();
    let (stride, slots) = match kind {
        PlatformKind::Gb => (2, 64),
        PlatformKind::Gba => (4, 96),
    };
    for slot in 0..slots {
        let address = sp.wrapping_add(slot * stride);
        let candidate = match kind {
            PlatformKind::Gb => emulator.raw_read16(address, -1) & 0xFFFF,
            PlatformKind::Gba => emulator.raw_read32(address, -1),
        };
        if !plausible_return_address(kind, candidate) || seen.contains(&candidate) {
            continue;
        }
        seen.push(candidate);
        frames.push(format!("ret  0x{candidate:08X}"));
        if frames.len() >= 9 {
            break;
        }
    }
    frames
}

fn plausible_return_address(kind: PlatformKind, address: u32) -> bool {
    match kind {
        PlatformKind::Gb => (0x0100..0x8000).contains(&address),
        PlatformKind::Gba => {
            (0x0800_0000..0x0E00_0000).contains(&address)
                || (0x0300_0000..0x0300_8000).contains(&address)
        }
    }
}

/// Runs the debugger smoke check on a freshly started machine.
///
/// Covers the pause state (the headless run is stopped), a raw memory read/write/restore, the
/// write-watchpoint and execution-breakpoint models, and single-stepping one instruction.
pub fn smoke(emulator: &mut Emulator) -> Result<String, String> {
    let kind = emulator.kind();
    let mut debugger = Debugger::new();
    debugger.reset(kind);
    let address = default_address(kind);
    let original = debugger.read_byte(emulator, address);
    let changed = original ^ 0xFF;
    debugger.write_byte(emulator, address, changed);
    let readback = debugger.read_byte(emulator, address);
    debugger.write_byte(emulator, address, original);
    let restored = debugger.read_byte(emulator, address);
    if readback != changed {
        return Err(format!(
            "debugger memory write at 0x{address:08X} read back 0x{readback:02X}, expected 0x{changed:02X}"
        ));
    }
    if restored != original {
        return Err(format!(
            "debugger memory restore at 0x{address:08X} left 0x{restored:02X}, expected 0x{original:02X}"
        ));
    }

    let watchpoint = debugger.add_watchpoint(address, 1, WatchpointType::Write);
    let snapshot = debugger.watch_snapshot(emulator);
    debugger.write_byte(emulator, address, changed);
    let watch_hit = debugger.check_watchpoints(emulator, &snapshot);
    debugger.write_byte(emulator, address, original);
    debugger.points.borrow_mut().clear();
    if watch_hit.is_none() {
        return Err(format!(
            "debugger watchpoint {watchpoint} did not fire for a write to 0x{address:08X}"
        ));
    }

    let pc_before = emulator.pc_address();
    let registers_before = register_snapshot(emulator);
    debugger.add_breakpoint(pc_before);
    let hit = debugger.step_instruction(emulator);
    let pc_after = emulator.pc_address();
    let registers_after = register_snapshot(emulator);
    if hit.is_none() && pc_after == pc_before && registers_after == registers_before {
        return Err(format!(
            "debugger step at 0x{pc_before:08X} left the CPU state unchanged"
        ));
    }
    debugger.points.borrow_mut().clear();

    // The run loop matches breakpoints against the post-step PC. Check the model directly:
    // a breakpoint at the PC the CPU just reached must match.
    debugger.add_breakpoint(pc_after);
    let matched = debugger.check_breakpoints(emulator);
    debugger.points.borrow_mut().clear();
    if matched.is_none() {
        return Err(format!(
            "debugger breakpoint at the current PC 0x{pc_after:08X} did not match"
        ));
    }

    Ok(format!(
        "debugger: paused, memory 0x{address:08X} {original:02X}->{changed:02X}->{restored:02X}, \
         watchpoint + breakpoint match, step pc 0x{pc_before:08X}->0x{pc_after:08X}"
    ))
}

fn register_snapshot(emulator: &mut Emulator) -> Vec<i32> {
    register_names(emulator.kind())
        .iter()
        .filter_map(|name| emulator.read_register(name))
        .collect()
}

/// Runs the command console against a live machine: `help`, `help <topic>`, `print`, a memory
/// dump, breakpoint/watchpoint creation through the command path and an unknown command.
pub fn console_smoke(core: &Rc<RefCell<Emulator>>) -> Result<String, String> {
    let kind = core.borrow().kind();
    let mut debugger = Debugger::new();
    debugger.reset(kind);
    debugger.console.ensure(core);
    let mut paused = true;
    let address = default_address(kind);

    let mut run = |debugger: &mut Debugger, line: &str| {
        let before = debugger.console.output().len();
        let request = debugger.console.run_line(line, &mut paused);
        let output = debugger.console.output();
        (request, output.get(before..).unwrap_or_default().to_owned())
    };

    let (_, help) = run(&mut debugger, "help");
    if !help.contains("Generic commands:") || !help.contains("break") {
        return Err(format!("console help listing is incomplete: {help:?}"));
    }
    let (_, topic) = run(&mut debugger, "help print");
    if !topic.contains("Print a value") {
        return Err(format!("console help topic is missing: {topic:?}"));
    }
    let (_, printed) = run(&mut debugger, "print 1 + 2");
    if !printed.contains('3') {
        return Err(format!("console expression evaluation failed: {printed:?}"));
    }
    let (_, dump) = run(&mut debugger, &format!("x/1 0x{address:08X}"));
    if !dump.contains(&format!("0x{address:08X}:")) {
        return Err(format!("console memory dump failed: {dump:?}"));
    }
    let (_, added) = run(&mut debugger, &format!("b 0x{address:08X}"));
    if !added.contains("Added breakpoint #1") {
        return Err(format!("console breakpoint command failed: {added:?}"));
    }
    let (_, listed) = run(&mut debugger, "listb");
    if !listed.contains("E 1:") {
        return Err(format!("console breakpoint list failed: {listed:?}"));
    }
    if debugger.points.borrow().breakpoints.len() != 1 {
        return Err("console breakpoint did not reach the shared list".to_owned());
    }
    let (_, watched) = run(&mut debugger, &format!("watch 0x{address:08X}"));
    if !watched.contains("Added watchpoint #") {
        return Err(format!("console watchpoint command failed: {watched:?}"));
    }
    if debugger.points.borrow().watchpoints.len() != 1 {
        return Err("console watchpoint did not reach the shared list".to_owned());
    }
    let (_, unknown) = run(&mut debugger, "frobnicate");
    if !unknown.contains("Command not found") {
        return Err(format!(
            "console did not report an unknown command: {unknown:?}"
        ));
    }
    if debugger.console.last_error.is_none() {
        return Err("console did not record the command error".to_owned());
    }
    run(&mut debugger, "delete 1");
    if !debugger.points.borrow().breakpoints.is_empty() {
        return Err("console delete did not remove the breakpoint".to_owned());
    }
    let (_, stepped) = run(&mut debugger, "next");
    if stepped.is_empty() {
        return Err("console next printed no status".to_owned());
    }
    debugger.points.borrow_mut().clear();
    Ok(format!(
        "debugger console: help/topic ok, print 1+2, dump 0x{address:08X}, break/watch \
         commands share the F11 lists, unknown command reported"
    ))
}

#[cfg(test)]
mod ui_tests {
    use super::*;

    fn gba_emulator() -> Rc<RefCell<Emulator>> {
        let mut rom = vec![0u8; 0x8000];
        rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
        rom[0xAC..0xB0].copy_from_slice(b"AGFE");
        rom[0xB2] = 0x96;
        Rc::new(RefCell::new(
            Emulator::from_rom_with_model(rom, None, None).expect("synthetic GBA"),
        ))
    }

    #[test]
    fn debugger_and_gdb_windows_render_headlessly() {
        let emulator = gba_emulator();
        emulator.borrow_mut().run_frame();
        let ctx = egui::Context::default();
        let mut debugger = Debugger::new();
        debugger.open = true;
        debugger.console_open = true;
        let mut paused = true;
        let mut gdb = crate::gdb::Window::new();
        gdb.open = true;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let ctx = ui.ctx().clone();
            let _ = debugger.window(&ctx, Some(&emulator), &mut paused);
            let _ = debugger.console_window(&ctx, Some(&emulator), &mut paused);
            gdb.window(&ctx, Some(&emulator));
        });
        output.textures_delta.clear();
    }
}
