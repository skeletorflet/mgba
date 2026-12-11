//! Deterministic mocks for the CLI debugger traits.
//!
//! The fake state matches the C oracle in `tests/support/oracle.c`:
//! 64 KiB of memory filled with `(index * 7 + 3)`, four general registers,
//! PC `0x08000000`, two timing events and two system command tables. Clones
//! share state so tests keep handles for assertions.

#![allow(dead_code)]

use std::cell::RefCell;
use std::rc::Rc;

use cli_debugger::{
    Argument, CLIDebugger, CommandAlias, Core, MemoryBackend, Platform, System, SystemCommand,
};
use gdb_stub::{Breakpoint, EntryInfo, EntryReason, StackTraceMode, Watchpoint};

const MEMORY_SIZE: usize = 0x10000;

struct CoreState {
    mem: Box<[u8; MEMORY_SIZE]>,
    regs: [u32; 4],
    pc: u32,
    symbols_available: bool,
}

impl CoreState {
    fn new() -> Self {
        let mut mem = Box::new([0u8; MEMORY_SIZE]);
        for (index, byte) in mem.iter_mut().enumerate() {
            *byte = (index
                .wrapping_mul(7)
                .wrapping_add(index >> 8)
                .wrapping_add(3)
                & 0xFF) as u8;
        }
        Self {
            mem,
            regs: [1, 2, 3, 4],
            pc: 0x0800_0000,
            symbols_available: true,
        }
    }

    fn index(&self, address: u32, segment: i32) -> usize {
        let mut index = (address as usize) & 0xFFFF;
        if segment >= 0 {
            index = (index + (segment as usize) * 0x100) & 0xFFFF;
        }
        index
    }

    fn read8(&self, address: u32, segment: i32) -> u8 {
        self.mem[self.index(address, segment)]
    }

    fn write8(&mut self, address: u32, segment: i32, value: u8) {
        let index = self.index(address, segment);
        self.mem[index] = value;
    }

    fn read16(&self, address: u32, segment: i32) -> u16 {
        u16::from(self.read8(address, segment))
            | (u16::from(self.read8(address.wrapping_add(1), segment)) << 8)
    }

    fn read32(&self, address: u32, segment: i32) -> u32 {
        u32::from(self.read16(address, segment))
            | (u32::from(self.read16(address.wrapping_add(2), segment)) << 16)
    }

    fn write16(&mut self, address: u32, segment: i32, value: u32) {
        self.write8(address, segment, value as u8);
        self.write8(address.wrapping_add(1), segment, (value >> 8) as u8);
    }

    fn write32(&mut self, address: u32, segment: i32, value: u32) {
        self.write16(address, segment, value & 0xFFFF);
        self.write16(address.wrapping_add(2), segment, value >> 16);
    }
}

/// A mock `mCore`.
#[derive(Clone)]
pub struct MockCore {
    state: Rc<RefCell<CoreState>>,
}

impl Default for MockCore {
    fn default() -> Self {
        Self::new()
    }
}

impl MockCore {
    /// Creates the shared mock core.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(CoreState::new())),
        }
    }

    /// Current program counter.
    #[must_use]
    pub fn pc(&self) -> u32 {
        self.state.borrow().pc
    }

    /// Sets the program counter.
    pub fn set_pc(&self, pc: u32) {
        self.state.borrow_mut().pc = pc;
    }

    /// A general-purpose register.
    #[must_use]
    pub fn reg(&self, index: usize) -> u32 {
        self.state.borrow().regs[index]
    }

    /// A byte at the bus address.
    #[must_use]
    pub fn mem8(&self, address: u32) -> u8 {
        self.state.borrow().read8(address, -1)
    }

    /// A byte at the raw address and segment.
    #[must_use]
    pub fn raw8(&self, address: u32, segment: i32) -> u8 {
        self.state.borrow().read8(address, segment)
    }

    /// Overrides a byte at the bus address.
    pub fn set_mem8(&self, address: u32, value: u8) {
        self.state.borrow_mut().write8(address, -1, value);
    }

    /// Toggles the `core->symbolTable` presence.
    pub fn set_symbols_available(&self, available: bool) {
        self.state.borrow_mut().symbols_available = available;
    }
}

impl Core for MockCore {
    fn bus_read8(&mut self, address: u32) -> u8 {
        self.state.borrow().read8(address, -1)
    }

    fn bus_read16(&mut self, address: u32) -> u16 {
        self.state.borrow().read16(address, -1)
    }

    fn bus_read32(&mut self, address: u32) -> u32 {
        self.state.borrow().read32(address, -1)
    }

    fn raw_read8(&mut self, address: u32, segment: i32) -> u8 {
        self.state.borrow().read8(address, segment)
    }

    fn raw_read16(&mut self, address: u32, segment: i32) -> u16 {
        self.state.borrow().read16(address, segment)
    }

    fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        self.state.borrow().read32(address, segment)
    }

    fn bus_write8(&mut self, address: u32, value: u32) {
        self.state.borrow_mut().write8(address, -1, value as u8);
    }

    fn bus_write16(&mut self, address: u32, value: u32) {
        self.state.borrow_mut().write16(address, -1, value);
    }

    fn bus_write32(&mut self, address: u32, value: u32) {
        self.state.borrow_mut().write32(address, -1, value);
    }

    fn raw_write8(&mut self, address: u32, segment: i32, value: u32) {
        self.state
            .borrow_mut()
            .write8(address, segment, value as u8);
    }

    fn raw_write16(&mut self, address: u32, segment: i32, value: u32) {
        self.state.borrow_mut().write16(address, segment, value);
    }

    fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        self.state.borrow_mut().write32(address, segment, value);
    }

    fn step(&mut self) {
        let pc = self.state.borrow().pc;
        self.state.borrow_mut().pc = pc.wrapping_add(4);
    }

    fn reset(&mut self) {
        self.state.borrow_mut().pc = 0;
    }

    fn write_register(&mut self, name: &str, value: i32) -> bool {
        let mut state = self.state.borrow_mut();
        match name {
            "r0" => state.regs[0] = value as u32,
            "r1" => state.regs[1] = value as u32,
            "r2" => state.regs[2] = value as u32,
            "r3" => state.regs[3] = value as u32,
            "pc" => state.pc = value as u32,
            _ => return false,
        }
        true
    }

    fn read_register(&self, name: &str) -> Option<i32> {
        let state = self.state.borrow();
        match name {
            "r0" => Some(state.regs[0] as i32),
            "r1" => Some(state.regs[1] as i32),
            "r2" => Some(state.regs[2] as i32),
            "r3" => Some(state.regs[3] as i32),
            "pc" => Some(state.pc as i32),
            _ => None,
        }
    }

    fn lookup_identifier(&mut self, name: &str) -> Option<(i32, i32)> {
        match name {
            "main" => Some((0x1234, -1)),
            "data" => Some((0x2345, 8)),
            _ => None,
        }
    }

    fn timing_events(&self) -> Vec<(String, i32)> {
        vec![("VBlank".to_string(), 100), ("Timer".to_string(), 200)]
    }

    fn has_symbol_table(&self) -> bool {
        self.state.borrow().symbols_available
    }
}

struct PlatformState {
    breakpoints: Vec<Breakpoint>,
    watchpoints: Vec<Watchpoint>,
    next_id: i64,
    stack_trace_supported: bool,
    stack_trace_mode: StackTraceMode,
    watchpoints_supported: bool,
}

/// A mock `mDebuggerPlatform`.
#[derive(Clone)]
pub struct MockPlatform {
    state: Rc<RefCell<PlatformState>>,
}

impl Default for MockPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl MockPlatform {
    /// Creates the shared mock platform.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(PlatformState {
                breakpoints: Vec::new(),
                watchpoints: Vec::new(),
                next_id: 0,
                stack_trace_supported: true,
                stack_trace_mode: StackTraceMode::Disabled,
                watchpoints_supported: true,
            })),
        }
    }

    /// Number of stored breakpoints.
    #[must_use]
    pub fn breakpoint_count(&self) -> usize {
        self.state.borrow().breakpoints.len()
    }

    /// Number of stored watchpoints.
    #[must_use]
    pub fn watchpoint_count(&self) -> usize {
        self.state.borrow().watchpoints.len()
    }

    /// Whether stack tracing is advertised.
    pub fn set_stack_trace_supported(&self, supported: bool) {
        self.state.borrow_mut().stack_trace_supported = supported;
    }

    /// Whether watchpoints are advertised.
    pub fn set_watchpoints_supported(&self, supported: bool) {
        self.state.borrow_mut().watchpoints_supported = supported;
    }

    /// The current stack trace mode.
    #[must_use]
    pub fn stack_trace_mode_state(&self) -> StackTraceMode {
        self.state.borrow().stack_trace_mode
    }
}

impl Platform for MockPlatform {
    fn set_breakpoint(&mut self, _owner: Option<usize>, breakpoint: &Breakpoint) -> i64 {
        let mut state = self.state.borrow_mut();
        state.next_id += 1;
        let mut breakpoint = breakpoint.clone();
        breakpoint.id = state.next_id;
        state.breakpoints.push(breakpoint);
        state.next_id
    }

    fn toggle_breakpoint(&mut self, id: i64, enabled: bool) -> bool {
        let mut state = self.state.borrow_mut();
        for breakpoint in &mut state.breakpoints {
            if breakpoint.id == id {
                breakpoint.disabled = !enabled;
                return true;
            }
        }
        for watchpoint in &mut state.watchpoints {
            if watchpoint.id == id {
                watchpoint.disabled = !enabled;
                return true;
            }
        }
        false
    }

    fn clear_breakpoint(&mut self, id: i64) -> bool {
        let mut state = self.state.borrow_mut();
        if let Some(index) = state.breakpoints.iter().position(|bp| bp.id == id) {
            state.breakpoints.remove(index);
            return true;
        }
        if let Some(index) = state.watchpoints.iter().position(|wp| wp.id == id) {
            state.watchpoints.remove(index);
            return true;
        }
        false
    }

    fn list_breakpoints(&self) -> Vec<Breakpoint> {
        self.state.borrow().breakpoints.clone()
    }

    fn supports_watchpoints(&self) -> bool {
        self.state.borrow().watchpoints_supported
    }

    fn set_watchpoint(&mut self, _owner: Option<usize>, watchpoint: &Watchpoint) -> i64 {
        let mut state = self.state.borrow_mut();
        state.next_id += 1;
        let mut watchpoint = watchpoint.clone();
        watchpoint.id = state.next_id;
        state.watchpoints.push(watchpoint);
        state.next_id
    }

    fn list_watchpoints(&self) -> Vec<Watchpoint> {
        self.state.borrow().watchpoints.clone()
    }

    fn trace(&mut self, core: &mut dyn Core) -> String {
        let pc = core.read_register("pc").unwrap_or(0) as u32;
        format!("TRACE {pc:08X}")
    }

    fn stack_trace_mode(&self) -> Option<StackTraceMode> {
        let state = self.state.borrow();
        if state.stack_trace_supported {
            Some(state.stack_trace_mode)
        } else {
            None
        }
    }

    fn set_stack_trace_mode(&mut self, mode: StackTraceMode) -> bool {
        let mut state = self.state.borrow_mut();
        if !state.stack_trace_supported {
            return false;
        }
        state.stack_trace_mode = mode;
        true
    }

    fn update_stack_trace(
        &mut self,
        _core: &mut dyn Core,
        _stack: &mut debugger_tools::StackTrace,
    ) -> bool {
        false
    }

    fn entered(&mut self, _reason: EntryReason, _info: Option<&EntryInfo>) {}
}

static SYSTEM_COMMANDS: &[SystemCommand] = &[SystemCommand {
    name: "fake",
    format: "I",
    summary: "Fake system command",
    action: 0,
}];

static SYSTEM_ALIASES: &[CommandAlias] = &[CommandAlias {
    name: "f",
    original: "fake",
}];

static PLATFORM_COMMANDS: &[SystemCommand] = &[SystemCommand {
    name: "pfake",
    format: "",
    summary: "Fake platform command",
    action: 1,
}];

static PLATFORM_ALIASES: &[CommandAlias] = &[CommandAlias {
    name: "pf",
    original: "pfake",
}];

/// A mock `CLIDebuggerSystem`.
pub struct MockSystem;

impl System for MockSystem {
    fn name(&self) -> &'static str {
        "Fake"
    }

    fn platform_name(&self) -> &'static str {
        "FakePlatform"
    }

    fn commands(&self) -> &'static [SystemCommand] {
        SYSTEM_COMMANDS
    }

    fn command_aliases(&self) -> &'static [CommandAlias] {
        SYSTEM_ALIASES
    }

    fn platform_commands(&self) -> &'static [SystemCommand] {
        PLATFORM_COMMANDS
    }

    fn platform_command_aliases(&self) -> &'static [CommandAlias] {
        PLATFORM_ALIASES
    }

    fn print_status(&mut self, debugger: &mut CLIDebugger) {
        let pc = debugger.core().read_register("pc").unwrap_or(0) as u32;
        debugger
            .backend_mut()
            .write(&format!("STATUS PC={pc:08X}\n"));
    }

    fn disassemble(&mut self, debugger: &mut CLIDebugger, args: &[Argument]) {
        let address = args.first().and_then(Argument::as_int).map_or_else(
            || debugger.core().read_register("pc").unwrap_or(0) as u32,
            |(value, _)| value as u32,
        );
        debugger
            .backend_mut()
            .write(&format!("DIS {address:08X}\n"));
    }

    fn run_command(&mut self, action: usize, debugger: &mut CLIDebugger, _args: &[Argument]) {
        match action {
            0 => debugger.backend_mut().write("FAKE\n"),
            1 => debugger.backend_mut().write("PFAKE\n"),
            _ => {}
        }
    }
}

/// A debugger plus its shared fake state and scripted I/O.
pub struct Harness {
    /// The debugger under test.
    pub debugger: CLIDebugger,
    /// The backend handle; the debugger owns a clone.
    pub io: MemoryBackend,
    /// The core handle; the debugger owns a clone.
    pub core: MockCore,
    /// The platform handle; the debugger owns a clone.
    pub platform: MockPlatform,
}

impl Default for Harness {
    fn default() -> Self {
        Self::new()
    }
}

impl Harness {
    /// Creates a debugger with the mock system attached and initialised.
    #[must_use]
    pub fn new() -> Self {
        let io = MemoryBackend::new();
        let core = MockCore::new();
        let platform = MockPlatform::new();
        let mut debugger = CLIDebugger::new(
            Box::new(core.clone()),
            Box::new(platform.clone()),
            Box::new(io.clone()),
        );
        debugger.attach_system(Box::new(MockSystem));
        debugger.init();
        Self {
            debugger,
            io,
            core,
            platform,
        }
    }

    /// Runs one command line.
    pub fn run(&mut self, line: &str) -> bool {
        self.debugger.run_command(line)
    }

    /// The accumulated output.
    #[must_use]
    pub fn output(&self) -> String {
        self.io.output()
    }

    /// Clears the accumulated output.
    pub fn clear_output(&self) {
        self.io.clear_output();
    }

    /// Pushes a stack frame, newest last.
    pub fn push_frame(&mut self, call: u32, entry: u32, interrupt: bool) {
        let frame = self
            .debugger
            .stack_trace_mut()
            .push_segmented(-1, call, -1, entry, -1, 0, &[]);
        frame.interrupt = interrupt;
    }

    /// Pushes the two frames used by the backtrace tests.
    pub fn seed_frames(&mut self) {
        self.push_frame(0x900, 0x1000, false);
        self.push_frame(0x1010, 0x2000, false);
    }

    /// Queues lines, pauses the debugger and runs the command loop.
    pub fn run_session(&mut self, lines: &[&str]) {
        for line in lines {
            self.io.queue_line(line);
        }
        self.debugger.set_paused(true);
        self.debugger.run_command_line(0);
    }
}
