//! The ported command-line debugger (`src/debugger/cli-debugger.c`) attached to the SDL core.
//!
//! `-d`/`--debug` installs the debugger at startup and F11 enters it while the game runs, the
//! same wiring `main.c` and `sdl-events.c` have. The debugger owns [`Core`] through an
//! `Rc<RefCell<..>>` adapter, so its `step`, memory and register commands operate on the live
//! machine the frame loop drives.
//!
//! `gba-core`/`gb-core` expose stepping and raw memory but no execution hook, so breakpoints,
//! watchpoints and tracing are enforced by the frontend the same way `mgba-ui`'s debugger does:
//! while any point or a trace is active, the run loop executes one instruction at a time,
//! compares the new program counter against the breakpoints, diffs the watched bytes and calls
//! the debugger's per-instruction callback (`CLIDebugger::custom`) for tracing. Read watchpoints
//! are listed but cannot fire, because nothing in the ports reports a bus read.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;

pub use cli_debugger::CLIDebugger;
use cli_debugger::{Argument, Backend, Core as DebugCoreTrait, Platform, StdioBackend, System};
use gdb_stub::{
    Breakpoint, BreakpointType, EntryInfo, EntryKind, EntryReason, MemoryAccessSource, Watchpoint,
    WatchpointType,
};

use crate::Core;

/// Largest watched range, guarding against a bogus address.
const MAX_WATCH: u32 = 0x1000;

/// The live machine, seen through the debugger's `mCore` seam.
struct LiveCore {
    core: Rc<RefCell<Core>>,
}

impl DebugCoreTrait for LiveCore {
    fn bus_read8(&mut self, address: u32) -> u8 {
        Core::bus_read8(&mut self.core.borrow_mut(), address)
    }

    fn bus_read16(&mut self, address: u32) -> u16 {
        Core::bus_read16(&mut self.core.borrow_mut(), address)
    }

    fn bus_read32(&mut self, address: u32) -> u32 {
        Core::bus_read32(&mut self.core.borrow_mut(), address)
    }

    fn raw_read8(&mut self, address: u32, segment: i32) -> u8 {
        Core::raw_read8(&mut self.core.borrow_mut(), address, segment)
    }

    fn raw_read16(&mut self, address: u32, segment: i32) -> u16 {
        Core::raw_read16(&mut self.core.borrow_mut(), address, segment)
    }

    fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        Core::raw_read32(&mut self.core.borrow_mut(), address, segment)
    }

    fn bus_write8(&mut self, address: u32, value: u32) {
        Core::bus_write8(&mut self.core.borrow_mut(), address, value as u8);
    }

    fn bus_write16(&mut self, address: u32, value: u32) {
        Core::bus_write16(&mut self.core.borrow_mut(), address, value as u16);
    }

    fn bus_write32(&mut self, address: u32, value: u32) {
        Core::bus_write32(&mut self.core.borrow_mut(), address, value);
    }

    fn raw_write8(&mut self, address: u32, segment: i32, value: u32) {
        Core::raw_write8(&mut self.core.borrow_mut(), address, segment, value as u8);
    }

    fn raw_write16(&mut self, address: u32, segment: i32, value: u32) {
        Core::raw_write16(&mut self.core.borrow_mut(), address, segment, value as u16);
    }

    fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        Core::raw_write32(&mut self.core.borrow_mut(), address, segment, value);
    }

    fn step(&mut self) {
        Core::step(&mut self.core.borrow_mut());
    }

    fn reset(&mut self) {
        Core::reset(&mut self.core.borrow_mut());
    }

    fn write_register(&mut self, name: &str, value: i32) -> bool {
        Core::write_register(&mut self.core.borrow_mut(), name, value)
    }

    fn read_register(&self, name: &str) -> Option<i32> {
        Core::read_register(&mut self.core.borrow_mut(), name)
    }
}

/// The points the debugger installed, shared with the frontend's stepping loop.
struct PlatformState {
    breakpoints: Vec<Breakpoint>,
    watchpoints: Vec<Watchpoint>,
    next_id: i64,
}

impl PlatformState {
    fn new() -> Self {
        Self {
            breakpoints: Vec::new(),
            watchpoints: Vec::new(),
            next_id: 1,
        }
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

    fn clear(&mut self, id: i64) -> bool {
        let breakpoint = self.breakpoints.len();
        self.breakpoints.retain(|point| point.id != id);
        if self.breakpoints.len() != breakpoint {
            return true;
        }
        let watchpoint = self.watchpoints.len();
        self.watchpoints.retain(|point| point.id != id);
        self.watchpoints.len() != watchpoint
    }
}

/// The ARM/SM83 debugger platform: breakpoints, watchpoints and the trace line.
struct SdlPlatform {
    state: Rc<RefCell<PlatformState>>,
    gba: bool,
}

impl Platform for SdlPlatform {
    fn set_breakpoint(&mut self, _owner: Option<usize>, breakpoint: &Breakpoint) -> i64 {
        self.state.borrow_mut().set_breakpoint(breakpoint)
    }

    fn toggle_breakpoint(&mut self, id: i64, enabled: bool) -> bool {
        self.state.borrow_mut().toggle(id, enabled)
    }

    fn clear_breakpoint(&mut self, id: i64) -> bool {
        self.state.borrow_mut().clear(id)
    }

    fn list_breakpoints(&self) -> Vec<Breakpoint> {
        self.state.borrow().breakpoints.clone()
    }

    fn supports_watchpoints(&self) -> bool {
        true
    }

    fn set_watchpoint(&mut self, _owner: Option<usize>, watchpoint: &Watchpoint) -> i64 {
        self.state.borrow_mut().set_watchpoint(watchpoint)
    }

    fn list_watchpoints(&self) -> Vec<Watchpoint> {
        self.state.borrow().watchpoints.clone()
    }

    fn trace(&mut self, core: &mut dyn DebugCoreTrait) -> String {
        if self.gba {
            gba_trace(core)
        } else {
            gb_trace(core)
        }
    }
}

/// `ARMDebuggerTrace`: every register, then the instruction about to execute.
fn gba_trace(core: &mut dyn DebugCoreTrait) -> String {
    let mut text = String::with_capacity(160);
    for index in 0..16 {
        let value = core.read_register(&format!("r{index}")).unwrap_or(0) as u32;
        let _ = write!(text, "{value:08X} ");
    }
    let cpsr = core.read_register("cpsr").unwrap_or(0) as u32;
    let _ = write!(text, "cpsr: {cpsr:08X}");
    let thumb = cpsr & 0x20 != 0;
    // `r15` is the pipeline PC: one instruction past the one about to execute.
    let pc = (core.read_register("pc").unwrap_or(0) as u32).wrapping_sub(if thumb { 2 } else { 4 });
    let line = crate::disasm::gba_instruction(core, pc, thumb);
    let _ = write!(text, " | {}: {}", line.raw, line.text);
    text
}

/// `SM83DebuggerTrace`: every register, then the instruction about to execute.
fn gb_trace(core: &mut dyn DebugCoreTrait) -> String {
    let mut text = String::with_capacity(160);
    for name in ["a", "f", "b", "c", "d", "e", "h", "l"] {
        let value = core.read_register(name).unwrap_or(0) as u32;
        let _ = write!(text, "{}: {value:02X} ", name.to_ascii_uppercase());
    }
    let sp = core.read_register("sp").unwrap_or(0) as u32;
    let pc = core.read_register("pc").unwrap_or(0) as u32;
    let _ = write!(text, "SP: {sp:04X} PC: {pc:04X}");
    let line = crate::disasm::gb_instruction(core, pc);
    let _ = write!(text, " | {}: {}", line.raw, line.text);
    text
}

/// The GBA/GB status printer (`ARMCLIDebuggerCreate`'s `_printStatus` and the SM83 equivalent).
struct StatusSystem {
    gba: bool,
}

impl StatusSystem {
    fn report(&self, debugger: &mut CLIDebugger) -> String {
        let core = debugger.core_mut();
        if self.gba {
            let mut text = String::new();
            for row in 0..4 {
                let mut line = String::new();
                for column in 0..4 {
                    let index = row * 4 + column;
                    let value = core
                        .read_register(&format!("r{index}"))
                        .map_or(0, |value| value as u32);
                    line.push_str(&format!("r{index}: {value:08X}  "));
                }
                text.push_str(&line);
                text.push('\n');
            }
            if let Some(cpsr) = core.read_register("cpsr") {
                text.push_str(&format!("cpsr: {:08X}\n", cpsr as u32));
            }
            if let Some(pc) = core.read_register("pc") {
                text.push_str(&format!("pc:   {:08X}\n", pc as u32));
            }
            text
        } else {
            let mut text = String::new();
            for name in ["b", "c", "d", "e", "h", "l", "a", "f"] {
                let value = core.read_register(name).map_or(0, |value| value as u32);
                text.push_str(&format!("{name}: {value:02X}  "));
                if name == "e" || name == "f" {
                    text.push('\n');
                }
            }
            for name in ["pc", "sp"] {
                let value = core.read_register(name).map_or(0, |value| value as u32);
                text.push_str(&format!("{name}: {value:04X}  "));
            }
            text.push('\n');
            text
        }
    }
}

impl System for StatusSystem {
    fn name(&self) -> &'static str {
        if self.gba {
            "Game Boy Advance"
        } else {
            "Game Boy"
        }
    }

    fn platform_name(&self) -> &'static str {
        if self.gba { "ARM" } else { "SM83" }
    }

    fn print_status(&mut self, debugger: &mut CLIDebugger) {
        let text = self.report(debugger);
        debugger.backend_mut().write(&text);
    }

    /// The `disassemble`/`dis` command (`ARMSystemDisassemble`/`SM83SystemDisassemble`).
    fn disassemble(&mut self, debugger: &mut CLIDebugger, args: &[Argument]) {
        let mut address = args
            .first()
            .and_then(Argument::as_int)
            .map(|(value, _)| value as u32);
        let count = args
            .get(1)
            .and_then(Argument::as_int)
            .map_or(1, |(value, _)| value.max(1) as usize);
        if address.is_none() {
            let pc = debugger.core_mut().read_register("pc").unwrap_or(0) as u32;
            address = Some(if self.gba {
                let thumb =
                    debugger.core_mut().read_register("cpsr").unwrap_or(0) as u32 & 0x20 != 0;
                pc.wrapping_sub(if thumb { 2 } else { 4 })
            } else {
                pc
            });
        }
        let mut address = address.unwrap_or(0);
        let mut text = String::new();
        for _ in 0..count {
            if self.gba {
                let thumb =
                    debugger.core_mut().read_register("cpsr").unwrap_or(0) as u32 & 0x20 != 0;
                let line = crate::disasm::gba_instruction(debugger.core_mut(), address, thumb);
                let _ = writeln!(text, "{address:08X}:  {}\t{}", line.raw, line.text);
                address = address.wrapping_add(line.width);
            } else {
                let line = crate::disasm::gb_instruction(debugger.core_mut(), address);
                let _ = writeln!(
                    text,
                    "{:04X}:  {}\t{}",
                    address & 0xFFFF,
                    line.raw,
                    line.text
                );
                address = address.wrapping_add(line.width);
            }
        }
        debugger.backend_mut().write(&text);
    }
}

/// One debugger stop found by the stepping loop.
enum Stop {
    /// `pc` matched an enabled breakpoint.
    Breakpoint { id: i64, address: u32 },
    /// Watched memory changed under an enabled watchpoint.
    Watchpoint {
        id: i64,
        address: u32,
        old_value: u32,
        new_value: u32,
        watch_type: WatchpointType,
    },
}

/// A debugger attached to the live machine, with the frontend's breakpoint/watchpoint driver.
pub struct Debugger {
    cli: CLIDebugger,
    platform: Rc<RefCell<PlatformState>>,
}

impl Debugger {
    fn with_parts(core: Rc<RefCell<Core>>, backend: Box<dyn Backend>) -> Self {
        let gba = matches!(&*core.borrow(), Core::Gba(_));
        let platform = Rc::new(RefCell::new(PlatformState::new()));
        let mut cli = CLIDebugger::new(
            Box::new(LiveCore { core }),
            Box::new(SdlPlatform {
                state: Rc::clone(&platform),
                gba,
            }),
            backend,
        );
        cli.attach_system(Box::new(StatusSystem { gba }));
        cli.init();
        Self { cli, platform }
    }

    /// Runs the CLI until the user continues or quits, like
    /// `mDebuggerEnter(DEBUGGER_ENTER_MANUAL)`.
    pub fn enter(&mut self) {
        if self.cli.is_shutdown() {
            return;
        }
        self.cli.enter(EntryReason::Manual, None::<&EntryInfo>);
        self.cli.run_command_line(-1);
    }

    /// Parses one command line through the debugger's command path.
    pub fn run_command(&mut self, line: &str) -> bool {
        self.cli.run_command(line)
    }

    /// Whether `quit` shut the debugger down.
    #[must_use]
    pub fn is_shutdown(&self) -> bool {
        self.cli.is_shutdown()
    }

    /// Runs one emulated frame through the debugger's hooks.
    ///
    /// With enabled breakpoints, write/change watchpoints or a pending `trace`, the frame is
    /// executed one instruction at a time so the checks can run; otherwise the core runs the
    /// whole frame. A stop enters the command line, and continuing resumes the same frame.
    pub fn run_frame(&mut self, core: &Rc<RefCell<Core>>) {
        if self.cli.is_shutdown() || !self.active() {
            core.borrow_mut().run_frame();
            return;
        }
        let frame = core.borrow().frame_counter();
        let mut snapshot = self.snapshot(core);
        loop {
            if self.cli.is_shutdown() {
                return;
            }
            if self.cli.needs_callback() {
                self.cli.custom();
                if self.cli.is_shutdown() {
                    return;
                }
                if self.cli.is_paused() {
                    self.cli.run_command_line(-1);
                    if self.cli.is_shutdown() {
                        return;
                    }
                    if self.cli.is_paused() {
                        return;
                    }
                }
            }
            core.borrow_mut().step();
            if let Some(stop) = self.check(core, &snapshot) {
                self.enter_stop(stop);
                if self.cli.is_shutdown() {
                    return;
                }
            }
            if core.borrow().frame_counter() != frame {
                break;
            }
            snapshot = self.snapshot(core);
        }
        core.borrow_mut().apply_cheats();
    }

    /// Whether the frame must be stepped instruction by instruction.
    fn active(&self) -> bool {
        let state = self.platform.borrow();
        let points = state.breakpoints.iter().any(|point| !point.disabled)
            || state
                .watchpoints
                .iter()
                .any(|point| !point.disabled && point.watch_type != WatchpointType::Read);
        drop(state);
        points || self.cli.needs_callback()
    }

    /// Reads the bytes covered by every enabled write/change watchpoint.
    fn snapshot(&self, core: &Rc<RefCell<Core>>) -> Vec<(i64, u32, Vec<u8>)> {
        let points: Vec<(i64, u32, u32)> = self
            .platform
            .borrow()
            .watchpoints
            .iter()
            .filter(|point| !point.disabled && point.watch_type != WatchpointType::Read)
            .map(|point| (point.id, point.min_address, point.max_address))
            .collect();
        if points.is_empty() {
            return Vec::new();
        }
        let mut machine = core.borrow_mut();
        points
            .into_iter()
            .map(|(id, start, end)| {
                let length = end.saturating_sub(start).min(MAX_WATCH);
                let bytes = (0..length)
                    .map(|offset| machine.raw_read8(start.wrapping_add(offset), -1))
                    .collect();
                (id, start, bytes)
            })
            .collect()
    }

    /// Checks the breakpoints and then the watchpoints against the machine's current state.
    fn check(&self, core: &Rc<RefCell<Core>>, snapshot: &[(i64, u32, Vec<u8>)]) -> Option<Stop> {
        let address = {
            let mut machine = core.borrow_mut();
            let pc = machine.read_register("pc").unwrap_or(0) as u32;
            if matches!(&*machine, Core::Gba(_)) {
                let thumb = machine.read_register("cpsr").unwrap_or(0) as u32 & 0x20 != 0;
                pc.wrapping_sub(if thumb { 2 } else { 4 })
            } else {
                pc
            }
        };
        {
            let mut state = self.platform.borrow_mut();
            if let Some(index) = state
                .breakpoints
                .iter()
                .position(|point| !point.disabled && point.address == address)
            {
                let id = state.breakpoints[index].id;
                if state.breakpoints[index].is_temporary {
                    state.breakpoints.remove(index);
                }
                return Some(Stop::Breakpoint { id, address });
            }
        }
        if snapshot.is_empty() {
            return None;
        }
        let mut state = self.platform.borrow_mut();
        for (id, start, previous) in snapshot {
            let Some(point) = state
                .watchpoints
                .iter_mut()
                .find(|point| point.id == *id && !point.disabled)
            else {
                continue;
            };
            let length = previous.len() as u32;
            if length == 0 {
                continue;
            }
            let current: Vec<u8> = {
                let mut machine = core.borrow_mut();
                (0..length)
                    .map(|offset| machine.raw_read8(start.wrapping_add(offset), -1))
                    .collect()
            };
            let Some(offset) = current
                .iter()
                .zip(previous.iter())
                .position(|(new, old)| new != old)
            else {
                continue;
            };
            let address = start.wrapping_add(offset as u32);
            let old_value = value_at(previous, offset);
            let new_value = value_at(&current, offset);
            return Some(Stop::Watchpoint {
                id: *id,
                address,
                old_value,
                new_value,
                watch_type: point.watch_type,
            });
        }
        None
    }

    /// Reports a stop and runs the command line until the user continues.
    fn enter_stop(&mut self, stop: Stop) {
        let info = match stop {
            Stop::Breakpoint { id, address } => EntryInfo {
                address,
                segment: -1,
                width: 4,
                point_id: Some(id),
                target: None,
                kind: EntryKind::Breakpoint {
                    opcode: 0,
                    break_type: BreakpointType::Hardware,
                },
            },
            Stop::Watchpoint {
                id,
                address,
                old_value,
                new_value,
                watch_type,
            } => EntryInfo {
                address,
                segment: -1,
                width: 4,
                point_id: Some(id),
                target: None,
                kind: EntryKind::Watchpoint {
                    old_value,
                    new_value,
                    watch_type,
                    access_type: WatchpointType::Write,
                    access_source: MemoryAccessSource::Program,
                },
            },
        };
        let reason = match info.kind {
            EntryKind::Breakpoint { .. } => EntryReason::Breakpoint,
            _ => EntryReason::Watchpoint,
        };
        self.cli.enter(reason, Some(&info));
        self.cli.run_command_line(-1);
    }
}

/// Little-endian word at `offset`, clamped to the available bytes.
fn value_at(bytes: &[u8], offset: usize) -> u32 {
    let mut value = 0u32;
    for (shift, byte) in bytes[offset..].iter().take(4).enumerate() {
        value |= u32::from(*byte) << (shift * 8);
    }
    value
}

/// Creates the CLI debugger attached to `core` with the console backend, like
/// `mDebuggerCreateModule(DEBUGGER_CLI, core)` plus `CLIDebuggerAttachBackend(EditLine)`.
#[must_use]
pub fn new_debugger(core: Rc<RefCell<Core>>) -> Debugger {
    Debugger::with_parts(core, Box::new(StdioBackend::new()))
}

/// Creates a debugger with a caller-supplied backend, for tests and scripted runs.
#[must_use]
pub fn with_backend(core: Rc<RefCell<Core>>, backend: Box<dyn Backend>) -> Debugger {
    Debugger::with_parts(core, backend)
}

/// Runs the CLI until the user continues or quits, like `mDebuggerEnter(DEBUGGER_ENTER_MANUAL)`.
pub fn enter(debugger: &mut Debugger) {
    debugger.enter();
}

/// Parses one command line through the debugger's command path.
pub fn run_command(debugger: &mut Debugger, line: &str) -> bool {
    debugger.run_command(line)
}

/// Unused argument helper kept for parity with the C signature.
#[allow(dead_code)]
fn _argument_to_int(argument: &Argument) -> Option<i32> {
    argument.as_int().map(|(value, _)| value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cli_debugger::MemoryBackend;

    /// A GBA ROM header the core accepts (`GBAIsROM`), with `code` at the entry point.
    fn rom_with(code: &[u32]) -> Vec<u8> {
        let mut rom = vec![0u8; 0xC0];
        for (index, instruction) in code.iter().enumerate() {
            let offset = index * 4;
            rom[offset..offset + 4].copy_from_slice(&instruction.to_le_bytes());
        }
        rom[0xB2] = 0x96;
        rom
    }

    fn core(rom: Vec<u8>) -> Rc<RefCell<Core>> {
        Rc::new(RefCell::new(
            Core::load(rom, &crate::Options::default()).expect("load synthetic ROM"),
        ))
    }

    #[test]
    fn command_path_reads_registers_and_memory() {
        let core = core(rom_with(&[0xEAFF_FFFE]));
        let backend = MemoryBackend::with_input("status\nx/4 0x08000000\nq\n");
        let handle = backend.clone();
        let mut debugger = with_backend(Rc::clone(&core), Box::new(backend));
        enter(&mut debugger);
        let output = handle.output();
        assert!(output.contains("cpsr:"), "status output: {output}");
        assert!(output.contains("pc:"), "status output: {output}");
    }

    #[test]
    fn step_and_register_commands_reach_the_core() {
        // `b 0x08000008`: one step moves the pipeline PC past the next instruction.
        let core = core(rom_with(&[0xEA00_0000]));
        let before = Core::read_register(&mut core.borrow_mut(), "pc");
        let backend = MemoryBackend::with_input("next\nq\n");
        let mut debugger = with_backend(Rc::clone(&core), Box::new(backend));
        enter(&mut debugger);
        assert_ne!(before, Core::read_register(&mut core.borrow_mut(), "pc"));
    }

    #[test]
    fn breakpoint_stops_the_stepping_loop() {
        let core = core(rom_with(&[0xEAFF_FFFE]));
        // Set a breakpoint at the self-branch, continue into it, then quit from the prompt.
        let backend = MemoryBackend::with_input("b 0x08000000\nc\nq\n");
        let handle = backend.clone();
        let mut debugger = with_backend(Rc::clone(&core), Box::new(backend));
        enter(&mut debugger);
        debugger.run_frame(&core);
        let output = handle.output();
        assert!(
            output.contains("Added breakpoint #1"),
            "breakpoint not created: {output}"
        );
        assert!(
            output.contains("Hit breakpoint 1 at 0x08000000"),
            "breakpoint did not fire: {output}"
        );
        assert!(debugger.is_shutdown());
    }

    #[test]
    fn watchpoint_stops_on_the_changed_word() {
        // b 0x08000008; then mov r0, #0x03000000; str r0, [r0]; b .
        let core = core(rom_with(&[
            0xEA00_0000,
            0,
            0xE3A0_0403,
            0xE580_0000,
            0xEAFF_FFFE,
        ]));
        let backend =
            MemoryBackend::with_input("next\nwatch-range/w 0x03000000 0x03000004\nc\nq\n");
        let handle = backend.clone();
        let mut debugger = with_backend(Rc::clone(&core), Box::new(backend));
        enter(&mut debugger);
        debugger.run_frame(&core);
        let output = handle.output();
        assert!(
            output.contains("Added watchpoint #1"),
            "watchpoint not created: {output}"
        );
        assert!(
            output.contains("Hit watchpoint 1 at 0x03000003"),
            "watchpoint did not fire: {output}"
        );
        assert!(debugger.is_shutdown());
    }

    #[test]
    fn trace_prints_registers_and_the_instruction() {
        let core = core(rom_with(&[0xEAFF_FFFE]));
        let backend = MemoryBackend::with_input("trace 2\nq\n");
        let handle = backend.clone();
        let mut debugger = with_backend(Rc::clone(&core), Box::new(backend));
        enter(&mut debugger);
        debugger.run_frame(&core);
        let output = handle.output();
        assert_eq!(
            output.matches(" | ").count(),
            2,
            "trace lines missing: {output}"
        );
        assert!(
            output.contains("EAFFFFFE: b 0x08000000"),
            "trace disassembly missing: {output}"
        );
    }
}
