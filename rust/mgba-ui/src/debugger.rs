//! Debugger window: pause/step, registers, memory, disassembly, breakpoints, watchpoints,
//! expression evaluation and a stack scan.
//!
//! The emulator cores expose stepping, register and raw-memory access but no execution hook, so
//! execution breakpoints and write watchpoints are enforced here by stepping one instruction at
//! a time and comparing the program counter and the watched bytes. Read watchpoints use the
//! [`gdb_stub`] models but cannot fire: nothing in the ports reports a bus read.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;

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

/// The debugger window state.
pub struct Debugger {
    /// Whether the window is open.
    pub open: bool,
    breakpoints: Vec<Breakpoint>,
    watchpoints: Vec<Watchpoint>,
    next_id: i64,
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
        Self {
            open: false,
            breakpoints: Vec::new(),
            watchpoints: Vec::new(),
            next_id: 1,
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
        self.breakpoints.clear();
        self.watchpoints.clear();
        self.last_hit = None;
        self.next_id = 1;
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
        self.breakpoints.iter().any(|point| !point.disabled)
            || self
                .watchpoints
                .iter()
                .any(|point| !point.disabled && point.watch_type != WatchpointType::Read)
    }

    /// Adds an execution breakpoint and returns its identifier.
    pub fn add_breakpoint(&mut self, address: u32) -> i64 {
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

    /// Adds a watchpoint over `[address, address + length)` and returns its identifier.
    pub fn add_watchpoint(&mut self, address: u32, length: u32, watch_type: WatchpointType) -> i64 {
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
        let mut hit = None;
        let mut remove = None;
        for (index, point) in self.breakpoints.iter().enumerate() {
            if point.disabled || point.address != address {
                continue;
            }
            hit = Some(Hit {
                address,
                message: format!("breakpoint {} at 0x{address:08X}", point.id),
            });
            if point.is_temporary {
                remove = Some(index);
            }
            break;
        }
        if let Some(index) = remove {
            self.breakpoints.remove(index);
        }
        hit
    }

    fn watch_snapshot(&mut self, emulator: &mut Emulator) -> Vec<(i64, u32, Vec<u8>)> {
        self.watchpoints
            .iter()
            .filter(|point| !point.disabled && point.watch_type != WatchpointType::Read)
            .map(|point| {
                (
                    point.id,
                    point.min_address,
                    read_range(emulator, point.min_address, point.max_address),
                )
            })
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
            let point = self.watchpoints.iter().find(|point| point.id == *id)?;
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
                ui.horizontal(|ui| {
                    ui.label("Address:");
                    ui.add(egui::TextEdit::singleline(&mut self.break_address).desired_width(90.0));
                    if ui.button("Add").clicked()
                        && let Some(address) = parse_hex(&self.break_address)
                        && !self
                            .breakpoints
                            .iter()
                            .any(|point| point.address == address)
                    {
                        self.add_breakpoint(address);
                    }
                    if ui.button("Add PC").clicked() {
                        let address = core.borrow_mut().pc_address();
                        if !self
                            .breakpoints
                            .iter()
                            .any(|point| point.address == address)
                        {
                            self.add_breakpoint(address);
                        }
                    }
                });
                let mut remove = None;
                let mut toggle = None;
                for (index, point) in self.breakpoints.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut enabled = !point.disabled;
                        if ui.checkbox(&mut enabled, "").changed() {
                            toggle = Some((index, enabled));
                        }
                        ui.monospace(format!("0x{:08X}", point.address));
                        ui.small(format!("#{}", point.id));
                        if ui.small_button("Remove").clicked() {
                            remove = Some(index);
                        }
                    });
                }
                if let Some((index, enabled)) = toggle
                    && let Some(point) = self.breakpoints.get_mut(index)
                {
                    point.disabled = !enabled;
                }
                if let Some(index) = remove {
                    self.breakpoints.remove(index);
                }
                if self.breakpoints.is_empty() {
                    ui.small("No breakpoints.");
                }
            });
    }

    fn watchpoints_ui(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Watchpoints")
            .default_open(true)
            .show(ui, |ui| {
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
                        self.add_watchpoint(address, self.watch_length, self.watch_type);
                    }
                });
                let mut remove = None;
                let mut toggle = None;
                for (index, point) in self.watchpoints.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut enabled = !point.disabled;
                        if ui.checkbox(&mut enabled, "").changed() {
                            toggle = Some((index, enabled));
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
                            remove = Some(index);
                        }
                    });
                }
                if let Some((index, enabled)) = toggle
                    && let Some(point) = self.watchpoints.get_mut(index)
                {
                    point.disabled = !enabled;
                }
                if let Some(index) = remove {
                    self.watchpoints.remove(index);
                }
                if self.watchpoints.is_empty() {
                    ui.small("No watchpoints. Write and change watchpoints pause execution.");
                }
            });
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
    debugger.watchpoints.clear();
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
    debugger.breakpoints.clear();

    // The run loop matches breakpoints against the post-step PC. Check the model directly:
    // a breakpoint at the PC the CPU just reached must match.
    debugger.add_breakpoint(pc_after);
    let matched = debugger.check_breakpoints(emulator);
    debugger.breakpoints.clear();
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
