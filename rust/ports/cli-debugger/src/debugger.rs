//! Port of `src/debugger/cli-debugger.c`.
//!
//! [`CLIDebugger`] owns the command loop, command tables, expression argument
//! handling and the debugger module state machine. Emulator state is reached
//! through [`Core`], [`Platform`] and [`System`].

use std::cell::RefCell;
use std::fs::{File, OpenOptions};
use std::io::Write;

use debugger_tools::parser::{Environment, ParseTree, lex_expression};
use debugger_tools::{StackTrace, SymbolTable};
use gdb_stub::{
    Breakpoint, BreakpointType, DebuggerState, EntryInfo, EntryKind, EntryReason, StackTraceMode,
    Watchpoint, WatchpointType,
};

use crate::backend::Backend;
use crate::scripting::ScriptingHost;
use crate::system::{CommandAlias, System, SystemCommand};

/// `ERROR_MISSING_ARGS`.
pub const ERROR_MISSING_ARGS: &str = "Arguments missing";
/// `ERROR_OVERFLOW`.
pub const ERROR_OVERFLOW: &str = "Arguments overflow";
/// `ERROR_INVALID_ARGS`.
pub const ERROR_INVALID_ARGS: &str = "Invalid arguments";
/// Prefix of `INFO_BREAKPOINT_ADDED`; the identifier and newline are appended.
pub const INFO_BREAKPOINT_ADDED: &str = "Added breakpoint #";
/// Prefix of `INFO_WATCHPOINT_ADDED`; the identifier and newline are appended.
pub const INFO_WATCHPOINT_ADDED: &str = "Added watchpoint #";

/// Emulator hooks used by the CLI (a subset of `struct mCore`).
pub trait Core {
    /// `core->busRead8`.
    fn bus_read8(&mut self, address: u32) -> u8;
    /// `core->busRead16`.
    fn bus_read16(&mut self, address: u32) -> u16;
    /// `core->busRead32`.
    fn bus_read32(&mut self, address: u32) -> u32;
    /// `core->rawRead8`.
    fn raw_read8(&mut self, address: u32, segment: i32) -> u8;
    /// `core->rawRead16`.
    fn raw_read16(&mut self, address: u32, segment: i32) -> u16;
    /// `core->rawRead32`.
    fn raw_read32(&mut self, address: u32, segment: i32) -> u32;
    /// `core->busWrite8`.
    fn bus_write8(&mut self, address: u32, value: u32);
    /// `core->busWrite16`.
    fn bus_write16(&mut self, address: u32, value: u32);
    /// `core->busWrite32`.
    fn bus_write32(&mut self, address: u32, value: u32);
    /// `core->rawWrite8`.
    fn raw_write8(&mut self, address: u32, segment: i32, value: u32);
    /// `core->rawWrite16`.
    fn raw_write16(&mut self, address: u32, segment: i32, value: u32);
    /// `core->rawWrite32`.
    fn raw_write32(&mut self, address: u32, segment: i32, value: u32);
    /// `core->step`.
    fn step(&mut self);
    /// `core->reset`.
    fn reset(&mut self) {}
    /// `core->writeRegister`.
    fn write_register(&mut self, _name: &str, _value: i32) -> bool {
        false
    }
    /// `core->readRegister`.
    fn read_register(&self, _name: &str) -> Option<i32> {
        None
    }
    /// `core->lookupIdentifier`.
    fn lookup_identifier(&mut self, _name: &str) -> Option<(i32, i32)> {
        None
    }
    /// `core->timing` event list, as `(name, cycles until event)`.
    fn timing_events(&self) -> Vec<(String, i32)> {
        Vec::new()
    }
    /// Whether `core->symbolTable` exists. Real cores always have one; this
    /// keeps the "No symbol table available" path reachable.
    fn has_symbol_table(&self) -> bool {
        true
    }
}

/// Architecture-specific debugger hooks (a subset of
/// `struct mDebuggerPlatform`).
pub trait Platform {
    /// `platform->setBreakpoint`.
    fn set_breakpoint(&mut self, _owner: Option<usize>, _breakpoint: &Breakpoint) -> i64 {
        -1
    }
    /// `platform->toggleBreakpoint`.
    fn toggle_breakpoint(&mut self, _id: i64, _enabled: bool) -> bool {
        false
    }
    /// `platform->clearBreakpoint`.
    fn clear_breakpoint(&mut self, _id: i64) -> bool {
        false
    }
    /// `platform->listBreakpoints`.
    fn list_breakpoints(&self) -> Vec<Breakpoint> {
        Vec::new()
    }
    /// Whether `platform->setWatchpoint` exists.
    fn supports_watchpoints(&self) -> bool {
        false
    }
    /// `platform->setWatchpoint`.
    fn set_watchpoint(&mut self, _owner: Option<usize>, _watchpoint: &Watchpoint) -> i64 {
        -1
    }
    /// `platform->listWatchpoints`.
    fn list_watchpoints(&self) -> Vec<Watchpoint> {
        Vec::new()
    }
    /// `platform->trace`.
    fn trace(&mut self, _core: &mut dyn Core) -> String {
        String::new()
    }
    /// `platform->lookupIdentifier`.
    fn lookup_identifier(&mut self, _name: &str) -> Option<(i32, i32)> {
        None
    }
    /// `platform->getStackTraceMode`. `None` mirrors a null function pointer.
    fn stack_trace_mode(&self) -> Option<StackTraceMode> {
        None
    }
    /// `platform->setStackTraceMode`.
    fn set_stack_trace_mode(&mut self, _mode: StackTraceMode) -> bool {
        false
    }
    /// `platform->updateStackTrace`.
    fn update_stack_trace(&mut self, _core: &mut dyn Core, _stack: &mut StackTrace) -> bool {
        false
    }
    /// `platform->entered`.
    fn entered(&mut self, _reason: EntryReason, _info: Option<&EntryInfo>) {}
}

/// One parsed command argument (`struct CLIDebugVector`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Argument {
    /// Expression evaluation failed.
    Error,
    /// A parsed expression.
    Int {
        /// Expression value.
        value: i32,
        /// Raw segment, or `-1`.
        segment: i32,
    },
    /// A literal string argument.
    Str(String),
}

impl Argument {
    /// The integer value and segment, if this is an integer argument.
    #[must_use]
    pub fn as_int(&self) -> Option<(i32, i32)> {
        match self {
            Argument::Int { value, segment } => Some((*value, *segment)),
            Argument::Error | Argument::Str(_) => None,
        }
    }

    /// The string value, if this is a string argument.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Argument::Str(value) => Some(value),
            Argument::Error | Argument::Int { .. } => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Builtin {
    Backtrace,
    Break,
    Continue,
    Enable,
    Disable,
    Delete,
    Disassemble,
    Events,
    Finish,
    Help,
    ListBreakpoints,
    ListWatchpoints,
    LoadSymbols,
    Next,
    Print,
    PrintBin,
    PrintHex,
    Quit,
    Reset,
    ReadByte,
    ReadHalfword,
    ReadWord,
    SetSymbol,
    Source,
    Stack,
    Status,
    Symbol,
    Trace,
    WriteByte,
    WriteHalfword,
    WriteRegister,
    WriteWord,
    Watch,
    WatchChange,
    WatchRead,
    WatchWrite,
    WatchRange,
    WatchRangeChange,
    WatchRangeRead,
    WatchRangeWrite,
    DumpByte,
    DumpHalfword,
    DumpWord,
}

struct CommandDef {
    name: &'static str,
    format: &'static str,
    summary: &'static str,
    action: Builtin,
}

const COMMANDS: &[CommandDef] = &[
    CommandDef {
        name: "backtrace",
        format: "i",
        summary: "Print backtrace of all or specified frames",
        action: Builtin::Backtrace,
    },
    CommandDef {
        name: "break",
        format: "Is",
        summary: "Set a breakpoint",
        action: Builtin::Break,
    },
    CommandDef {
        name: "continue",
        format: "",
        summary: "Continue execution",
        action: Builtin::Continue,
    },
    CommandDef {
        name: "enable",
        format: "I+",
        summary: "Enable a breakpoint or watchpoint",
        action: Builtin::Enable,
    },
    CommandDef {
        name: "disable",
        format: "I+",
        summary: "Disable a breakpoint or watchpoint",
        action: Builtin::Disable,
    },
    CommandDef {
        name: "delete",
        format: "I",
        summary: "Delete a breakpoint or watchpoint",
        action: Builtin::Delete,
    },
    CommandDef {
        name: "disassemble",
        format: "Ii",
        summary: "Disassemble instructions",
        action: Builtin::Disassemble,
    },
    CommandDef {
        name: "events",
        format: "",
        summary: "Print list of scheduled events",
        action: Builtin::Events,
    },
    CommandDef {
        name: "finish",
        format: "",
        summary: "Execute until current stack frame returns",
        action: Builtin::Finish,
    },
    CommandDef {
        name: "help",
        format: "S",
        summary: "Print help",
        action: Builtin::Help,
    },
    CommandDef {
        name: "listb",
        format: "",
        summary: "List breakpoints",
        action: Builtin::ListBreakpoints,
    },
    CommandDef {
        name: "listw",
        format: "",
        summary: "List watchpoints",
        action: Builtin::ListWatchpoints,
    },
    CommandDef {
        name: "load-symbols",
        format: "S",
        summary: "Load symbols from an external file",
        action: Builtin::LoadSymbols,
    },
    CommandDef {
        name: "next",
        format: "",
        summary: "Execute next instruction",
        action: Builtin::Next,
    },
    CommandDef {
        name: "print",
        format: "S+",
        summary: "Print a value",
        action: Builtin::Print,
    },
    CommandDef {
        name: "print/t",
        format: "S+",
        summary: "Print a value as binary",
        action: Builtin::PrintBin,
    },
    CommandDef {
        name: "print/x",
        format: "S+",
        summary: "Print a value as hexadecimal",
        action: Builtin::PrintHex,
    },
    CommandDef {
        name: "quit",
        format: "",
        summary: "Quit the emulator",
        action: Builtin::Quit,
    },
    CommandDef {
        name: "reset",
        format: "",
        summary: "Reset the emulation",
        action: Builtin::Reset,
    },
    CommandDef {
        name: "r/1",
        format: "I",
        summary: "Read a byte from a specified offset",
        action: Builtin::ReadByte,
    },
    CommandDef {
        name: "r/2",
        format: "I",
        summary: "Read a halfword from a specified offset",
        action: Builtin::ReadHalfword,
    },
    CommandDef {
        name: "r/4",
        format: "I",
        summary: "Read a word from a specified offset",
        action: Builtin::ReadWord,
    },
    CommandDef {
        name: "set",
        format: "SI",
        summary: "Assign a symbol to an address",
        action: Builtin::SetSymbol,
    },
    CommandDef {
        name: "source",
        format: "S",
        summary: "Load a script",
        action: Builtin::Source,
    },
    CommandDef {
        name: "stack",
        format: "S",
        summary: "Change the stack tracing mode",
        action: Builtin::Stack,
    },
    CommandDef {
        name: "status",
        format: "",
        summary: "Print the current status",
        action: Builtin::Status,
    },
    CommandDef {
        name: "symbol",
        format: "I",
        summary: "Find the symbol name for an address",
        action: Builtin::Symbol,
    },
    CommandDef {
        name: "trace",
        format: "Is",
        summary: "Trace a number of instructions",
        action: Builtin::Trace,
    },
    CommandDef {
        name: "w/1",
        format: "II",
        summary: "Write a byte at a specified offset",
        action: Builtin::WriteByte,
    },
    CommandDef {
        name: "w/2",
        format: "II",
        summary: "Write a halfword at a specified offset",
        action: Builtin::WriteHalfword,
    },
    CommandDef {
        name: "w/r",
        format: "SI",
        summary: "Write a register",
        action: Builtin::WriteRegister,
    },
    CommandDef {
        name: "w/4",
        format: "II",
        summary: "Write a word at a specified offset",
        action: Builtin::WriteWord,
    },
    CommandDef {
        name: "watch",
        format: "Is",
        summary: "Set a watchpoint",
        action: Builtin::Watch,
    },
    CommandDef {
        name: "watch/c",
        format: "Is",
        summary: "Set a change watchpoint",
        action: Builtin::WatchChange,
    },
    CommandDef {
        name: "watch/r",
        format: "Is",
        summary: "Set a read watchpoint",
        action: Builtin::WatchRead,
    },
    CommandDef {
        name: "watch/w",
        format: "Is",
        summary: "Set a write watchpoint",
        action: Builtin::WatchWrite,
    },
    CommandDef {
        name: "watch-range",
        format: "IIs",
        summary: "Set a range watchpoint",
        action: Builtin::WatchRange,
    },
    CommandDef {
        name: "watch-range/c",
        format: "IIs",
        summary: "Set a change range watchpoint",
        action: Builtin::WatchRangeChange,
    },
    CommandDef {
        name: "watch-range/r",
        format: "IIs",
        summary: "Set a read range watchpoint",
        action: Builtin::WatchRangeRead,
    },
    CommandDef {
        name: "watch-range/w",
        format: "IIs",
        summary: "Set a write range watchpoint",
        action: Builtin::WatchRangeWrite,
    },
    CommandDef {
        name: "x/1",
        format: "Ii",
        summary: "Examine bytes at a specified offset",
        action: Builtin::DumpByte,
    },
    CommandDef {
        name: "x/2",
        format: "Ii",
        summary: "Examine halfwords at a specified offset",
        action: Builtin::DumpHalfword,
    },
    CommandDef {
        name: "x/4",
        format: "Ii",
        summary: "Examine words at a specified offset",
        action: Builtin::DumpWord,
    },
];

const ALIASES: &[CommandAlias] = &[
    CommandAlias {
        name: "b",
        original: "break",
    },
    CommandAlias {
        name: "bt",
        original: "backtrace",
    },
    CommandAlias {
        name: "c",
        original: "continue",
    },
    CommandAlias {
        name: "eb",
        original: "enable",
    },
    CommandAlias {
        name: "db",
        original: "disable",
    },
    CommandAlias {
        name: "d",
        original: "delete",
    },
    CommandAlias {
        name: "dis",
        original: "disassemble",
    },
    CommandAlias {
        name: "disasm",
        original: "disassemble",
    },
    CommandAlias {
        name: "fin",
        original: "finish",
    },
    CommandAlias {
        name: "h",
        original: "help",
    },
    CommandAlias {
        name: "i",
        original: "status",
    },
    CommandAlias {
        name: "info",
        original: "status",
    },
    CommandAlias {
        name: "loadsyms",
        original: "load-symbols",
    },
    CommandAlias {
        name: "lb",
        original: "listb",
    },
    CommandAlias {
        name: "lw",
        original: "listw",
    },
    CommandAlias {
        name: "n",
        original: "next",
    },
    CommandAlias {
        name: "p",
        original: "print",
    },
    CommandAlias {
        name: "p/t",
        original: "print/t",
    },
    CommandAlias {
        name: "p/x",
        original: "print/x",
    },
    CommandAlias {
        name: "q",
        original: "quit",
    },
    CommandAlias {
        name: "w",
        original: "watch",
    },
    CommandAlias {
        name: "watchr",
        original: "watch-range",
    },
    CommandAlias {
        name: "wr",
        original: "watch-range",
    },
    CommandAlias {
        name: "watchr/c",
        original: "watch-range/c",
    },
    CommandAlias {
        name: "wr/c",
        original: "watch-range/c",
    },
    CommandAlias {
        name: "watchr/r",
        original: "watch-range/r",
    },
    CommandAlias {
        name: "wr/r",
        original: "watch-range/r",
    },
    CommandAlias {
        name: "watchr/w",
        original: "watch-range/w",
    },
    CommandAlias {
        name: "wr/w",
        original: "watch-range/w",
    },
    CommandAlias {
        name: ".",
        original: "source",
    },
];

enum ArgError {
    WrongNumber,
    ParseError,
}

struct EvalEnv<'a> {
    symbols: &'a SymbolTable,
    core: RefCell<&'a mut dyn Core>,
    scripting: RefCell<&'a mut Option<Box<dyn ScriptingHost>>>,
}

impl Environment for EvalEnv<'_> {
    fn lookup_identifier(&self, name: &[u8]) -> Option<(i32, i32)> {
        let text = std::str::from_utf8(name).ok();
        if let Some(text) = text {
            let mut host = self.scripting.borrow_mut();
            if let Some(host) = host.as_mut()
                && let Some(value) = host.lookup_symbol(text)
            {
                return Some((value, -1));
            }
        }
        if let Some(found) = self.symbols.lookup_bytes(name) {
            return Some(found);
        }
        let text = text?;
        let mut core = self.core.borrow_mut();
        if let Some(found) = core.lookup_identifier(text) {
            return Some(found);
        }
        core.read_register(text).map(|value| (value, -1))
    }

    fn bus_read8(&self, address: u32) -> u32 {
        u32::from(self.core.borrow_mut().bus_read8(address))
    }

    fn raw_read8(&self, address: u32, segment: i32) -> u32 {
        u32::from(self.core.borrow_mut().raw_read8(address, segment))
    }
}

/// The command-line debugger (`struct CLIDebugger`).
pub struct CLIDebugger {
    backend: Box<dyn Backend>,
    system: Option<Box<dyn System>>,
    core: Box<dyn Core>,
    platform: Box<dyn Platform>,
    symbols: SymbolTable,
    stack_trace: StackTrace,
    scripting: Option<Box<dyn ScriptingHost>>,
    state: DebuggerState,
    is_paused: bool,
    needs_callback: bool,
    trace_remaining: i32,
    trace_output: Option<File>,
    skip_status: bool,
}

impl CLIDebugger {
    /// Creates a debugger in the running state, mirroring a freshly attached
    /// `mDebugger`.
    #[must_use]
    pub fn new(
        core: Box<dyn Core>,
        platform: Box<dyn Platform>,
        backend: Box<dyn Backend>,
    ) -> Self {
        Self {
            backend,
            system: None,
            core,
            platform,
            symbols: SymbolTable::new(),
            stack_trace: StackTrace::new(0),
            scripting: None,
            state: DebuggerState::Running,
            is_paused: false,
            needs_callback: false,
            trace_remaining: 0,
            trace_output: None,
            skip_status: false,
        }
    }

    /// C `CLIDebuggerAttachSystem`. Does not initialise the system; call
    /// [`Self::init`] as the debugger attach path does.
    pub fn attach_system(&mut self, system: Box<dyn System>) {
        if let Some(mut old) = self.system.take() {
            old.deinit();
        }
        self.system = Some(system);
    }

    /// C `CLIDebuggerAttachBackend`.
    pub fn attach_backend(&mut self, backend: Box<dyn Backend>) {
        let mut old = std::mem::replace(&mut self.backend, backend);
        old.deinit();
    }

    /// Installs a scripting bridge used by `source` and identifier lookup.
    pub fn set_scripting_host(&mut self, host: Box<dyn ScriptingHost>) {
        self.scripting = Some(host);
    }

    /// C `_cliDebuggerInit`.
    pub fn init(&mut self) {
        self.trace_remaining = 0;
        self.trace_output = None;
        self.skip_status = false;
        self.backend.init();
        if let Some(system) = self.system.as_mut() {
            system.init();
        }
    }

    /// C `_cliDebuggerDeinit`.
    pub fn deinit(&mut self) {
        self.trace_output = None;
        if let Some(mut system) = self.system.take() {
            system.deinit();
        }
        self.backend.deinit();
    }

    /// The debugger state.
    #[must_use]
    pub fn state(&self) -> DebuggerState {
        self.state
    }

    /// C `mDebuggerIsShutdown`.
    #[must_use]
    pub fn is_shutdown(&self) -> bool {
        self.state == DebuggerState::Shutdown
    }

    /// Whether the module currently holds the debugger paused.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.is_paused
    }

    /// Sets the paused flag.
    pub fn set_paused(&mut self, paused: bool) {
        self.is_paused = paused;
    }

    /// Whether the module requested a per-instruction callback.
    #[must_use]
    pub fn needs_callback(&self) -> bool {
        self.needs_callback
    }

    /// Sets the callback flag.
    pub fn set_needs_callback(&mut self, needs: bool) {
        self.needs_callback = needs;
    }

    /// The backend.
    #[must_use]
    pub fn backend(&self) -> &dyn Backend {
        self.backend.as_ref()
    }

    /// The backend, mutably.
    #[must_use]
    pub fn backend_mut(&mut self) -> &mut dyn Backend {
        self.backend.as_mut()
    }

    /// The emulator core.
    #[must_use]
    pub fn core(&self) -> &dyn Core {
        self.core.as_ref()
    }

    /// The emulator core, mutably.
    #[must_use]
    pub fn core_mut(&mut self) -> &mut dyn Core {
        self.core.as_mut()
    }

    /// The platform.
    #[must_use]
    pub fn platform(&self) -> &dyn Platform {
        self.platform.as_ref()
    }

    /// The platform, mutably.
    #[must_use]
    pub fn platform_mut(&mut self) -> &mut dyn Platform {
        self.platform.as_mut()
    }

    /// The symbol table.
    #[must_use]
    pub fn symbols(&self) -> &SymbolTable {
        &self.symbols
    }

    /// The symbol table, mutably.
    #[must_use]
    pub fn symbols_mut(&mut self) -> &mut SymbolTable {
        &mut self.symbols
    }

    /// The stack trace.
    #[must_use]
    pub fn stack_trace(&self) -> &StackTrace {
        &self.stack_trace
    }

    /// The stack trace, mutably.
    #[must_use]
    pub fn stack_trace_mut(&mut self) -> &mut StackTrace {
        &mut self.stack_trace
    }

    /// C `mDebuggerUpdatePaused`.
    pub fn update_paused(&mut self) {
        if self.state == DebuggerState::Shutdown {
            return;
        }
        self.state = if self.is_paused {
            DebuggerState::Paused
        } else if self.needs_callback {
            DebuggerState::Callback
        } else {
            DebuggerState::Running
        };
    }

    /// C `CLIDebuggerContinue`.
    pub fn continue_execution(&mut self) {
        self.needs_callback = self.trace_remaining != 0;
        self.is_paused = false;
    }

    /// C `CLIDebuggerRunCommand`.
    pub fn run_command(&mut self, line: &str) -> bool {
        self.run_command_len(line, line.len())
    }

    /// C `CLIDebuggerRunCommand` with an explicit byte count.
    pub fn run_command_len(&mut self, line: &str, count: usize) -> bool {
        let line = truncate_to_count(line, count);
        let (command, args) = match line.find(' ') {
            Some(index) => (&line[..index], Some(&line[index + 1..])),
            None => (line, None),
        };
        if let Some(index) = find_generic_command(command) {
            return self.run_generic(index, args);
        }
        let mut system_command = None;
        if let Some(system) = self.system.as_ref() {
            let commands = system.commands();
            let aliases = system.command_aliases();
            if let Some(index) = find_system_command(commands, aliases, command) {
                system_command = Some((commands[index].action, commands[index].format));
            } else {
                let commands = system.platform_commands();
                let aliases = system.platform_command_aliases();
                if let Some(index) = find_system_command(commands, aliases, command) {
                    system_command = Some((commands[index].action, commands[index].format));
                }
            }
        }
        if let Some((action, format)) = system_command {
            let Some(args) = self.parse_or_report(format, args) else {
                return false;
            };
            let mut system = self.system.take().expect("system command table exists");
            system.run_command(action, self, &args);
            self.system = Some(system);
            return true;
        }
        self.backend.write("Command not found\n");
        false
    }

    fn run_generic(&mut self, index: usize, args: Option<&str>) -> bool {
        let command = &COMMANDS[index];
        let Some(args) = self.parse_or_report(command.format, args) else {
            return false;
        };
        self.execute(command.action, &args);
        true
    }

    fn parse_or_report(&mut self, format: &str, args: Option<&str>) -> Option<Vec<Argument>> {
        match self.parse_args(format, args) {
            Ok(args) => Some(args),
            Err(ArgError::WrongNumber) => {
                self.backend.write("Wrong number of arguments\n");
                None
            }
            Err(ArgError::ParseError) => {
                self.backend.write("Parse error\n");
                None
            }
        }
    }

    fn parse_args(&mut self, format: &str, args: Option<&str>) -> Result<Vec<Argument>, ArgError> {
        let mut parsed = Vec::new();
        let Some(mut remaining) = args else {
            return Ok(parsed);
        };
        if remaining.is_empty() {
            return Ok(parsed);
        }
        let formats: Vec<char> = format.chars().collect();
        let mut last_format = None;
        let mut format_index = 0usize;
        let mut suppress_leftover = false;
        while format_index < formats.len() && !remaining.is_empty() {
            remaining = remaining.trim_start();
            if remaining.is_empty() {
                return Err(ArgError::WrongNumber);
            }
            let end = remaining.find(' ').unwrap_or(remaining.len());
            let token = &remaining[..end];
            let rest = &remaining[end..];
            let (value, mandatory) = if formats[format_index] == '+' {
                let value = last_format.and_then(|kind| self.parse_arg(kind, token));
                (value, false)
            } else {
                let kind = formats[format_index];
                let mandatory = kind.is_ascii_uppercase() || kind == '*';
                last_format = Some(kind);
                format_index += 1;
                (self.parse_arg(kind, token), mandatory)
            };
            remaining = rest;
            match value {
                None => {
                    if !mandatory {
                        suppress_leftover = true;
                    }
                    break;
                }
                Some(Argument::Error) => return Err(ArgError::ParseError),
                Some(argument) => parsed.push(argument),
            }
        }
        if !suppress_leftover && !remaining.trim_start().is_empty() {
            return Err(ArgError::WrongNumber);
        }
        Ok(parsed)
    }

    fn parse_arg(&mut self, kind: char, token: &str) -> Option<Argument> {
        match kind {
            'I' | 'i' | '*' => Some(self.parse_int(token)),
            'S' | 's' => Some(Argument::Str(token.to_string())),
            _ => None,
        }
    }

    fn parse_int(&mut self, token: &str) -> Argument {
        let (mut tokens, adjusted) = lex_expression(token.as_bytes(), Some(b" "));
        if adjusted == 0 || adjusted > token.len() {
            return Argument::Error;
        }
        let Some(tree) = ParseTree::parse(&mut tokens) else {
            return Argument::Error;
        };
        match self.evaluate_tree(&tree) {
            Some((value, segment)) => Argument::Int { value, segment },
            None => Argument::Error,
        }
    }

    fn evaluate_tree(&mut self, tree: &ParseTree) -> Option<(i32, i32)> {
        let environment = EvalEnv {
            symbols: &self.symbols,
            core: RefCell::new(self.core.as_mut()),
            scripting: RefCell::new(&mut self.scripting),
        };
        tree.evaluate(&environment).ok()
    }

    fn parse_expression(&mut self, args: &[Argument]) -> Option<(i32, i32)> {
        let mut tokens = Vec::new();
        for argument in args {
            let Argument::Str(text) = argument else {
                continue;
            };
            let (mut lexed, adjusted) = lex_expression(text.as_bytes(), None);
            if adjusted == 0 || adjusted > text.len() {
                return None;
            }
            tokens.append(&mut lexed);
        }
        let tree = ParseTree::parse(&mut tokens)?;
        self.evaluate_tree(&tree)
    }

    fn valid_condition(&self, text: &str) -> bool {
        let (mut tokens, adjusted) = lex_expression(text.as_bytes(), None);
        if adjusted == 0 || adjusted > text.len() {
            return false;
        }
        ParseTree::parse(&mut tokens).is_some()
    }

    fn missing_args(&mut self) {
        self.backend.write(&format!("{ERROR_MISSING_ARGS}\n"));
    }

    fn invalid_args(&mut self) {
        self.backend.write(&format!("{ERROR_INVALID_ARGS}\n"));
    }

    fn print_status(&mut self) {
        if let Some(mut system) = self.system.take() {
            system.print_status(self);
            self.system = Some(system);
        }
    }

    fn disassemble(&mut self, args: &[Argument]) {
        if let Some(mut system) = self.system.take() {
            system.disassemble(self, args);
            self.system = Some(system);
        }
    }

    fn execute(&mut self, action: Builtin, args: &[Argument]) {
        match action {
            Builtin::Backtrace => self.backtrace(args),
            Builtin::Break => self.set_breakpoint(args),
            Builtin::Continue => self.continue_execution(),
            Builtin::Enable => self.toggle_breakpoints(args, true),
            Builtin::Disable => self.toggle_breakpoints(args, false),
            Builtin::Delete => self.delete_breakpoint(args),
            Builtin::Disassemble => self.disassemble(args),
            Builtin::Events => self.events(),
            Builtin::Finish => self.finish(args),
            Builtin::Help => self.help(args),
            Builtin::ListBreakpoints => self.list_breakpoints(),
            Builtin::ListWatchpoints => self.list_watchpoints(),
            Builtin::LoadSymbols => self.load_symbols(args),
            Builtin::Next => self.next(),
            Builtin::Print => self.print_value(args),
            Builtin::PrintBin => self.print_binary(args),
            Builtin::PrintHex => self.print_hex(args),
            Builtin::Quit => self.quit(),
            Builtin::Reset => self.reset(),
            Builtin::ReadByte => self.read_byte(args),
            Builtin::ReadHalfword => self.read_halfword(args),
            Builtin::ReadWord => self.read_word(args),
            Builtin::SetSymbol => self.set_symbol(args),
            Builtin::Source => self.source(args),
            Builtin::Stack => self.set_stack_trace_mode(args),
            Builtin::Status => self.print_status(),
            Builtin::Symbol => self.find_symbol(args),
            Builtin::Trace => self.trace(args),
            Builtin::WriteByte => self.write_byte(args),
            Builtin::WriteHalfword => self.write_halfword(args),
            Builtin::WriteRegister => self.write_register(args),
            Builtin::WriteWord => self.write_word(args),
            Builtin::Watch => self.set_watchpoint(args, WatchpointType::ReadWrite),
            Builtin::WatchChange => self.set_watchpoint(args, WatchpointType::Change),
            Builtin::WatchRead => self.set_watchpoint(args, WatchpointType::Read),
            Builtin::WatchWrite => self.set_watchpoint(args, WatchpointType::Write),
            Builtin::WatchRange => self.set_range_watchpoint(args, WatchpointType::ReadWrite),
            Builtin::WatchRangeChange => self.set_range_watchpoint(args, WatchpointType::Change),
            Builtin::WatchRangeRead => self.set_range_watchpoint(args, WatchpointType::Read),
            Builtin::WatchRangeWrite => self.set_range_watchpoint(args, WatchpointType::Write),
            Builtin::DumpByte => self.dump_byte(args),
            Builtin::DumpHalfword => self.dump_halfword(args),
            Builtin::DumpWord => self.dump_word(args),
        }
    }

    fn check_trace_mode(&mut self, require_enabled: bool) -> bool {
        match self.platform.stack_trace_mode() {
            None => {
                self.backend
                    .write("Stack tracing is not supported by this platform.\n");
                false
            }
            Some(StackTraceMode::Disabled) if require_enabled => {
                self.backend.write("Stack tracing is not enabled.\n");
                false
            }
            Some(_) => true,
        }
    }

    fn next(&mut self) {
        self.core.step();
        if let Some(mode) = self.platform.stack_trace_mode()
            && mode != StackTraceMode::Disabled
        {
            self.platform
                .update_stack_trace(self.core.as_mut(), &mut self.stack_trace);
        }
        self.print_status();
    }

    fn reset(&mut self) {
        self.stack_trace.clear();
        self.core.reset();
        self.print_status();
    }

    fn set_breakpoint(&mut self, args: &[Argument]) {
        let Some((value, segment)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        let mut breakpoint = Breakpoint {
            address: value as u32,
            segment,
            break_type: BreakpointType::Hardware,
            ..Breakpoint::default()
        };
        if let Some(Argument::Str(condition)) = args.get(1) {
            if !self.valid_condition(condition) {
                self.invalid_args();
                return;
            }
            breakpoint.condition = Some(condition.clone());
        }
        let id = self.platform.set_breakpoint(None, &breakpoint);
        if id > 0 {
            self.backend
                .write(&format!("{INFO_BREAKPOINT_ADDED}{id}\n"));
        }
    }

    fn toggle_breakpoints(&mut self, args: &[Argument], enabled: bool) {
        if args.first().and_then(Argument::as_int).is_none() {
            self.missing_args();
            return;
        }
        for argument in args {
            if let Some((id, _)) = argument.as_int() {
                self.platform.toggle_breakpoint(i64::from(id), enabled);
            }
        }
    }

    fn delete_breakpoint(&mut self, args: &[Argument]) {
        let Some((id, _)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        self.platform.clear_breakpoint(i64::from(id));
    }

    fn set_watchpoint(&mut self, args: &[Argument], watch_type: WatchpointType) {
        let Some((value, segment)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        if !self.platform.supports_watchpoints() {
            self.backend
                .write("Watchpoints are not supported by this platform.\n");
            return;
        }
        let mut watchpoint = Watchpoint {
            segment,
            min_address: value as u32,
            max_address: (value as u32).wrapping_add(1),
            watch_type,
            ..Watchpoint::default()
        };
        if let Some(Argument::Str(condition)) = args.get(1) {
            if !self.valid_condition(condition) {
                self.invalid_args();
                return;
            }
            watchpoint.condition = Some(condition.clone());
        }
        let id = self.platform.set_watchpoint(None, &watchpoint);
        if id > 0 {
            self.backend
                .write(&format!("{INFO_WATCHPOINT_ADDED}{id}\n"));
        }
    }

    fn set_range_watchpoint(&mut self, args: &[Argument], watch_type: WatchpointType) {
        let Some((start, start_segment)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        let Some((end, end_segment)) = args.get(1).and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        if !self.platform.supports_watchpoints() {
            self.backend
                .write("Watchpoints are not supported by this platform.\n");
            return;
        }
        if start >= end {
            self.backend.write(
                "Range watchpoint end is before start. Note that the end of the range is not included.\n",
            );
            return;
        }
        if start_segment != end_segment {
            self.backend
                .write("Range watchpoint does not start and end in the same segment.\n");
            return;
        }
        let mut watchpoint = Watchpoint {
            segment: start_segment,
            min_address: start as u32,
            max_address: end as u32,
            watch_type,
            ..Watchpoint::default()
        };
        if let Some(Argument::Str(condition)) = args.get(2) {
            if !self.valid_condition(condition) {
                self.invalid_args();
                return;
            }
            watchpoint.condition = Some(condition.clone());
        }
        let id = self.platform.set_watchpoint(None, &watchpoint);
        if id > 0 {
            self.backend
                .write(&format!("{INFO_WATCHPOINT_ADDED}{id}\n"));
        }
    }

    fn list_breakpoints(&mut self) {
        for breakpoint in self.platform.list_breakpoints() {
            let status = if breakpoint.disabled { 'D' } else { 'E' };
            let id = breakpoint.id;
            let text = if breakpoint.segment >= 0 {
                format!(
                    "{status} {id}: {:02X}:{:X}\n",
                    breakpoint.segment, breakpoint.address
                )
            } else {
                format!("{status} {id}: 0x{:X}\n", breakpoint.address)
            };
            self.backend.write(&text);
        }
    }

    fn list_watchpoints(&mut self) {
        for watchpoint in self.platform.list_watchpoints() {
            let status = if watchpoint.disabled { 'D' } else { 'E' };
            let id = watchpoint.id;
            let single = watchpoint.max_address == watchpoint.min_address.wrapping_add(1);
            let text = if watchpoint.segment >= 0 {
                if single {
                    format!(
                        "{status} {id}: {:02X}:{:X}\n",
                        watchpoint.segment, watchpoint.min_address
                    )
                } else {
                    format!(
                        "{status} {id}: {:02X}:{:X}-{:X}\n",
                        watchpoint.segment, watchpoint.min_address, watchpoint.max_address
                    )
                }
            } else if single {
                format!("{status} {id}: 0x{:X}\n", watchpoint.min_address)
            } else {
                format!(
                    "{status} {id}: 0x{:X}-0x{:X}\n",
                    watchpoint.min_address, watchpoint.max_address
                )
            };
            self.backend.write(&text);
        }
    }

    fn read_byte(&mut self, args: &[Argument]) {
        let Some((address, segment)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        let value = if segment >= 0 {
            u32::from(self.core.raw_read8(address as u32, segment))
        } else {
            u32::from(self.core.bus_read8(address as u32))
        };
        self.backend.write(&format!(" 0x{value:02X}\n"));
    }

    fn read_halfword(&mut self, args: &[Argument]) {
        let Some((address, segment)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        let address = address as u32;
        let value = if segment >= 0 {
            u32::from(self.core.raw_read16(address, segment))
        } else {
            u32::from(self.core.bus_read16(address & !1))
        };
        self.backend.write(&format!(" 0x{value:04X}\n"));
    }

    fn read_word(&mut self, args: &[Argument]) {
        let Some((address, segment)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        let address = address as u32;
        let value = if segment >= 0 {
            self.core.raw_read32(address & !3, segment)
        } else {
            self.core.bus_read32(address & !3)
        };
        self.backend.write(&format!(" 0x{value:08X}\n"));
    }

    fn write_byte(&mut self, args: &[Argument]) {
        let Some((address, value)) = self.write_arguments(args, 0xFF) else {
            return;
        };
        let segment = args[0].as_int().map_or(-1, |(_, segment)| segment);
        if segment >= 0 {
            self.core.raw_write8(address, segment, value);
        } else {
            self.core.bus_write8(address, value);
        }
    }

    fn write_halfword(&mut self, args: &[Argument]) {
        let Some((address, value)) = self.write_arguments(args, 0xFFFF) else {
            return;
        };
        let segment = args[0].as_int().map_or(-1, |(_, segment)| segment);
        if segment >= 0 {
            self.core.raw_write16(address, segment, value);
        } else {
            self.core.bus_write16(address, value);
        }
    }

    fn write_word(&mut self, args: &[Argument]) {
        let Some((address, value)) = self.write_arguments(args, u32::MAX) else {
            return;
        };
        let segment = args[0].as_int().map_or(-1, |(_, segment)| segment);
        if segment >= 0 {
            self.core.raw_write32(address, segment, value);
        } else {
            self.core.bus_write32(address, value);
        }
    }

    fn write_arguments(&mut self, args: &[Argument], maximum: u32) -> Option<(u32, u32)> {
        if args.len() < 2 {
            self.missing_args();
            return None;
        }
        let (Some((address, _)), Some((value, _))) = (args[0].as_int(), args[1].as_int()) else {
            self.invalid_args();
            return None;
        };
        let value = value as u32;
        if maximum != u32::MAX && value > maximum {
            self.backend.write(&format!("{ERROR_OVERFLOW}\n"));
            return None;
        }
        Some((address as u32, value))
    }

    fn write_register(&mut self, args: &[Argument]) {
        if args.len() < 2 {
            self.missing_args();
            return;
        }
        let (Some(name), Some((value, _))) = (args[0].as_str(), args[1].as_int()) else {
            self.invalid_args();
            return;
        };
        if !self.core.write_register(name, value) {
            self.invalid_args();
        }
    }

    fn dump_byte(&mut self, args: &[Argument]) {
        let Some((address, segment)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        let mut address = address as u32;
        let mut words = args
            .get(1)
            .and_then(Argument::as_int)
            .map_or(16, |(value, _)| value as u32);
        while words > 0 {
            let line = words.min(16);
            self.backend.write(&format!("0x{address:08X}:"));
            for _ in 0..line {
                let value = if segment >= 0 {
                    u32::from(self.core.raw_read8(address, segment))
                } else {
                    u32::from(self.core.bus_read8(address))
                };
                self.backend.write(&format!(" {value:02X}"));
                address = address.wrapping_add(1);
            }
            self.backend.write("\n");
            words -= line;
        }
    }

    fn dump_halfword(&mut self, args: &[Argument]) {
        let Some((address, segment)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        let mut address = address as u32;
        let mut words = args
            .get(1)
            .and_then(Argument::as_int)
            .map_or(8, |(value, _)| value as u32);
        while words > 0 {
            let line = words.min(8);
            self.backend.write(&format!("0x{address:08X}:"));
            for _ in 0..line {
                let value = if segment >= 0 {
                    u32::from(self.core.raw_read16(address, segment))
                } else {
                    u32::from(self.core.bus_read16(address))
                };
                self.backend.write(&format!(" {value:04X}"));
                address = address.wrapping_add(2);
            }
            self.backend.write("\n");
            words -= line;
        }
    }

    fn dump_word(&mut self, args: &[Argument]) {
        let Some((address, segment)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        let mut address = address as u32;
        let mut words = args
            .get(1)
            .and_then(Argument::as_int)
            .map_or(4, |(value, _)| value as u32);
        while words > 0 {
            let line = words.min(4);
            self.backend.write(&format!("0x{address:08X}:"));
            for _ in 0..line {
                let value = if segment >= 0 {
                    self.core.raw_read32(address, segment)
                } else {
                    self.core.bus_read32(address)
                };
                self.backend.write(&format!(" {value:08X}"));
                address = address.wrapping_add(4);
            }
            self.backend.write("\n");
            words -= line;
        }
    }

    fn print_value(&mut self, args: &[Argument]) {
        match self.parse_expression(args) {
            Some((value, segment)) if segment >= 0 => {
                self.backend
                    .write(&format!(" ${segment:02X}:{value:04X}\n"));
            }
            Some((value, _)) => {
                self.backend.write(&format!(" {}\n", value as u32));
            }
            None => self.backend.write("Parse error\n"),
        }
    }

    fn print_binary(&mut self, args: &[Argument]) {
        let Some((value, _)) = self.parse_expression(args) else {
            self.backend.write("Parse error\n");
            return;
        };
        let mut text = String::from(" 0b");
        for bit in (0..32).rev() {
            text.push(if (value >> bit) & 1 == 1 { '1' } else { '0' });
        }
        text.push('\n');
        self.backend.write(&text);
    }

    fn print_hex(&mut self, args: &[Argument]) {
        let Some((value, _)) = self.parse_expression(args) else {
            self.backend.write("Parse error\n");
            return;
        };
        self.backend.write(&format!(" 0x{:08X}\n", value as u32));
    }

    fn backtrace(&mut self, args: &[Argument]) {
        if !self.check_trace_mode(true) {
            return;
        }
        let depth = self.stack_trace.depth() as i64;
        let frames = match args.first().and_then(Argument::as_int) {
            Some((value, _)) if i64::from(value) < depth => i64::from(value),
            _ => depth,
        };
        for frame in 0..frames.max(0) as u32 {
            let mut buffer = [0u8; 1024];
            let mut length = buffer.len() - 2;
            self.stack_trace
                .format_frame(&self.symbols, frame, &mut buffer, &mut length);
            let end = buffer
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(buffer.len());
            let text = String::from_utf8_lossy(&buffer[..end]).into_owned();
            self.backend.write(&text);
        }
    }

    fn finish(&mut self, _args: &[Argument]) {
        if !self.check_trace_mode(true) {
            return;
        }
        let Some(frame) = self.stack_trace.get_frame_mut(0) else {
            self.backend.write("No current stack frame.\n");
            return;
        };
        frame.break_when_finished = true;
        self.continue_execution();
    }

    fn set_stack_trace_mode(&mut self, args: &[Argument]) {
        if !self.check_trace_mode(false) {
            return;
        }
        if args.is_empty() {
            self.backend
                .write("off           disable stack tracing (default)\n");
            self.backend.write("trace-only    enable stack tracing\n");
            self.backend
                .write("break-call    break on function calls\n");
            self.backend
                .write("break-return  break on function returns\n");
            self.backend
                .write("break-all     break on function calls and returns\n");
            return;
        }
        let Some(text) = args[0].as_str() else {
            self.invalid_args();
            return;
        };
        let mode = match text {
            "off" => StackTraceMode::Disabled,
            "trace-only" => StackTraceMode::Enabled,
            "break-call" => StackTraceMode::BreakOnCall,
            "break-return" => StackTraceMode::BreakOnReturn,
            "break-all" => StackTraceMode::BreakOnBoth,
            _ => {
                self.invalid_args();
                return;
            }
        };
        self.platform.set_stack_trace_mode(mode);
    }

    fn load_symbols(&mut self, args: &[Argument]) {
        if !self.core.has_symbol_table() {
            self.backend.write("No symbol table available.\n");
            return;
        }
        if args.len() != 1 {
            self.missing_args();
            return;
        }
        let Some(path) = args[0].as_str() else {
            self.invalid_args();
            return;
        };
        let Ok(data) = std::fs::read(path) else {
            self.backend.write("Could not open symbol file\n");
            return;
        };
        self.symbols.load_armips_symbols(&data);
    }

    fn set_symbol(&mut self, args: &[Argument]) {
        if !self.core.has_symbol_table() {
            self.backend.write("No symbol table available.\n");
            return;
        }
        if args.len() < 2 {
            self.missing_args();
            return;
        }
        let (Some(name), Some((value, segment))) = (args[0].as_str(), args[1].as_int()) else {
            self.invalid_args();
            return;
        };
        self.symbols.add(name, value, segment);
    }

    fn find_symbol(&mut self, args: &[Argument]) {
        if !self.core.has_symbol_table() {
            self.backend.write("No symbol table available.\n");
            return;
        }
        let Some((value, segment)) = args.first().and_then(Argument::as_int) else {
            if args.is_empty() {
                self.missing_args();
            } else {
                self.invalid_args();
            }
            return;
        };
        let Some(name) = self.symbols.reverse_lookup(value, segment) else {
            self.backend.write("Not found.\n");
            return;
        };
        let name = String::from_utf8_lossy(name).into_owned();
        let text = if segment >= 0 {
            format!(" 0x{segment:02X}:{value:08X} = {name}\n")
        } else {
            format!(" 0x{value:08X} = {name}\n")
        };
        self.backend.write(&text);
    }

    fn events(&mut self) {
        for (name, cycles) in self.core.timing_events() {
            self.backend.write(&format!("{name} in {cycles} cycles\n"));
        }
    }

    fn trace(&mut self, args: &[Argument]) {
        let Some((value, _)) = args.first().and_then(Argument::as_int) else {
            self.missing_args();
            return;
        };
        if value < 0 {
            self.invalid_args();
            return;
        }
        self.trace_remaining = value;
        self.trace_output = None;
        self.needs_callback = self.trace_remaining != 0;
        if self.trace_remaining == 0 {
            return;
        }
        if let Some(Argument::Str(path)) = args.get(1)
            && let Ok(file) = OpenOptions::new().create(true).append(true).open(path)
        {
            self.trace_output = Some(file);
        }
        if self.do_trace() {
            self.is_paused = false;
            self.update_paused();
        } else {
            self.print_status();
        }
    }

    fn do_trace(&mut self) -> bool {
        let mut text = self.platform.trace(self.core.as_mut());
        if let Some((index, _)) = text.char_indices().find(|(index, _)| *index >= 1022) {
            text.truncate(index);
        }
        text.push('\n');
        if let Some(file) = self.trace_output.as_mut() {
            let _ = file.write_all(text.as_bytes());
        } else {
            self.backend.write(&text);
        }
        if self.trace_remaining > 0 {
            self.trace_remaining -= 1;
        }
        if self.trace_remaining == 0 {
            self.trace_output = None;
            self.needs_callback = false;
            false
        } else {
            true
        }
    }

    fn source(&mut self, args: &[Argument]) {
        let Some(path) = args.first().and_then(Argument::as_str) else {
            self.backend.write("Needs a filename\n");
            return;
        };
        let mut loaded = false;
        if let Some(mut host) = self.scripting.take() {
            loaded = host.load_script(path);
            if loaded {
                host.run(self);
            }
            self.scripting = Some(host);
        }
        if !loaded {
            self.backend.write("Failed to load script\n");
        }
    }

    fn quit(&mut self) {
        self.state = DebuggerState::Shutdown;
    }

    /// C `CLIDebuggerTabComplete`.
    pub fn tab_complete(&mut self, token: &str, _initial: bool, token_len: usize) -> bool {
        if token_len == 0 {
            return false;
        }
        let mut cmd = 0usize;
        let mut name: Option<&'static str> = None;
        let mut len = 0usize;
        loop {
            len += 1;
            if len > token_len {
                break;
            }
            loop {
                if cmd >= COMMANDS.len() {
                    name = None;
                    break;
                }
                let candidate = COMMANDS[cmd].name;
                match prefix_compare(candidate, token, len) {
                    ordering if ordering > 0 => return false,
                    0 => {
                        name = Some(candidate);
                        break;
                    }
                    _ => cmd += 1,
                }
            }
            if name.is_none() {
                return false;
            }
        }
        let Some(current) = name else {
            return false;
        };
        // `len` is one past the matched token length, as in the C loop.
        let next_name = (cmd + 1 < COMMANDS.len()).then(|| COMMANDS[cmd + 1].name);
        let branch = next_name.is_some_and(|next| {
            next.len() >= len && byte_at(current, len - 1) == byte_at(next, len - 1)
        });
        if branch {
            len -= 1;
            let mut next = None;
            let mut index = cmd + 1;
            while index < COMMANDS.len() {
                let candidate = COMMANDS[index].name;
                if prefix_compare(current, candidate, len) != 0 {
                    break;
                }
                next = Some(candidate);
                index += 1;
            }
            let Some(next) = next else {
                return false;
            };
            while len < current.len() {
                if byte_at(current, len) != byte_at(next, len) {
                    break;
                }
                self.backend.line_append(&current[len..len + 1]);
                len += 1;
            }
            true
        } else {
            self.backend
                .line_append(current.get(token_len..).unwrap_or(""));
            self.backend.line_append(" ");
            true
        }
    }

    /// C `_reportEntry`.
    pub fn enter(&mut self, reason: EntryReason, info: Option<&EntryInfo>) {
        self.platform.entered(reason, info);
        self.is_paused = true;
        self.report_entry(reason, info);
        if let Some(mut host) = self.scripting.take() {
            host.debugger_entered(reason, info);
            self.scripting = Some(host);
        }
        self.update_paused();
    }

    fn report_entry(&mut self, reason: EntryReason, info: Option<&EntryInfo>) {
        if self.trace_remaining > 0 {
            self.trace_remaining = 0;
        }
        self.skip_status = false;
        match reason {
            EntryReason::Manual | EntryReason::Attached => {}
            EntryReason::Breakpoint => match info {
                Some(info) => {
                    if let Some(point_id) = info.point_id
                        && point_id > 0
                    {
                        self.backend.write(&format!(
                            "Hit breakpoint {point_id} at 0x{:08X}\n",
                            info.address
                        ));
                    } else {
                        self.backend.write(&format!(
                            "Hit unknown breakpoint at 0x{:08X}\n",
                            info.address
                        ));
                    }
                }
                None => self.backend.write("Hit breakpoint\n"),
            },
            EntryReason::Watchpoint => match info {
                Some(info) => {
                    if let EntryKind::Watchpoint {
                        old_value,
                        new_value,
                        access_type,
                        ..
                    } = &info.kind
                    {
                        if access_type.includes_write() {
                            self.backend.write(&format!(
                                "Hit watchpoint {} at 0x{:08X}: (new value = 0x{:08X}, old value = 0x{:08X})\n",
                                info.point_id.unwrap_or(0),
                                info.address,
                                new_value,
                                old_value
                            ));
                        } else {
                            self.backend.write(&format!(
                                "Hit watchpoint {} at 0x{:08X}: (value = 0x{:08X})\n",
                                info.point_id.unwrap_or(0),
                                info.address,
                                old_value
                            ));
                        }
                    } else {
                        self.backend.write("Hit watchpoint\n");
                    }
                }
                None => self.backend.write("Hit watchpoint\n"),
            },
            EntryReason::IllegalOp => match info {
                Some(info) => {
                    let opcode = match &info.kind {
                        EntryKind::Breakpoint { opcode, .. } => *opcode,
                        _ => 0,
                    };
                    self.backend.write(&format!(
                        "Hit illegal opcode at 0x{:08X}: 0x{:08X}\n",
                        info.address, opcode
                    ));
                }
                None => self.backend.write("Hit illegal opcode\n"),
            },
            EntryReason::Stack => match info {
                Some(info) => {
                    let trace_type = match &info.kind {
                        EntryKind::StackTrace { trace_type } => *trace_type,
                        _ => StackTraceMode::Disabled,
                    };
                    if trace_type == StackTraceMode::BreakOnCall {
                        let interrupt = self
                            .stack_trace
                            .get_frame(0)
                            .is_some_and(|frame| frame.interrupt);
                        if interrupt {
                            self.backend
                                .write(&format!("Hit interrupt at at 0x{:08X}\n", info.address));
                        } else {
                            self.backend.write(&format!(
                                "Hit function call at at 0x{:08X}\n",
                                info.address
                            ));
                        }
                    } else {
                        self.backend.write(&format!(
                            "Hit function return at at 0x{:08X}\n",
                            info.address
                        ));
                    }
                }
                None => self.backend.write("Hit function call or return\n"),
            },
        }
        if reason == EntryReason::Stack {
            self.backtrace(&[]);
        }
    }

    /// C `_cliDebuggerCustom`.
    pub fn custom(&mut self) {
        if self.trace_remaining > 0 && !self.do_trace() {
            self.is_paused = true;
            self.needs_callback = false;
        }
        if let Some(mut system) = self.system.take() {
            let keep = system.custom(self);
            self.system = Some(system);
            self.needs_callback = keep || self.needs_callback;
        }
        self.update_paused();
    }

    /// C `_cliDebuggerInterrupt`.
    pub fn interrupt(&mut self) {
        self.backend.interrupt();
    }

    /// C `_commandLine`: prints status, then reads and executes commands until
    /// the debugger resumes or shuts down.
    pub fn run_command_line(&mut self, timeout_ms: i32) {
        if self.skip_status {
            self.skip_status = false;
        } else {
            self.print_status();
        }
        while self.is_paused && !self.is_shutdown() {
            let poll = self.backend.poll(timeout_ms);
            if poll <= 0 {
                if poll < 0 {
                    self.state = DebuggerState::Shutdown;
                } else {
                    self.skip_status = true;
                }
                return;
            }
            let Some(line) = self.backend.readline() else {
                self.state = DebuggerState::Shutdown;
                return;
            };
            if line.is_empty() {
                self.state = DebuggerState::Shutdown;
                return;
            }
            if line.starts_with('\n') {
                if let Some(previous) = self.backend.history_last()
                    && !previous.is_empty()
                {
                    self.run_command(&previous);
                }
            } else {
                if line.starts_with('#') {
                    self.skip_status = true;
                } else {
                    self.run_command(&line);
                }
                self.backend.history_append(&line);
            }
        }
    }

    fn help(&mut self, args: &[Argument]) {
        if args.is_empty() {
            self.backend.write("Generic commands:\n");
            write_command_table(
                self.backend.as_mut(),
                COMMANDS
                    .iter()
                    .map(|command| (command.name, command.summary)),
                ALIASES,
            );
            if let Some(system) = self.system.as_ref() {
                let platform_name = system.platform_name();
                let platform_commands = system.platform_commands();
                let platform_aliases = system.platform_command_aliases();
                let system_name = system.name();
                let system_commands = system.commands();
                let system_aliases = system.command_aliases();
                if !platform_commands.is_empty() {
                    self.backend
                        .write(&format!("\n{platform_name} commands:\n"));
                    write_command_table(
                        self.backend.as_mut(),
                        platform_commands
                            .iter()
                            .map(|command| (command.name, command.summary)),
                        platform_aliases,
                    );
                }
                if !system_commands.is_empty() {
                    self.backend.write(&format!("\n{system_name} commands:\n"));
                    write_command_table(
                        self.backend.as_mut(),
                        system_commands
                            .iter()
                            .map(|command| (command.name, command.summary)),
                        system_aliases,
                    );
                }
            }
        } else {
            let name = args.first().and_then(Argument::as_str).unwrap_or("");
            write_command_summary(
                self.backend.as_mut(),
                name,
                COMMANDS
                    .iter()
                    .map(|command| (command.name, command.summary)),
                ALIASES,
            );
            if let Some(system) = self.system.as_ref() {
                let platform_commands = system.platform_commands();
                let platform_aliases = system.platform_command_aliases();
                let system_commands = system.commands();
                let system_aliases = system.command_aliases();
                write_command_summary(
                    self.backend.as_mut(),
                    name,
                    platform_commands
                        .iter()
                        .map(|command| (command.name, command.summary)),
                    platform_aliases,
                );
                write_command_summary(
                    self.backend.as_mut(),
                    name,
                    system_commands
                        .iter()
                        .map(|command| (command.name, command.summary)),
                    system_aliases,
                );
            }
        }
    }
}

fn truncate_to_count(line: &str, count: usize) -> &str {
    let mut end = count.min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

fn resolve_alias<'a>(aliases: &[CommandAlias], command: &'a str) -> &'a str {
    let mut target = command;
    for alias in aliases {
        if alias.name.len() == target.len() && alias.name.eq_ignore_ascii_case(target) {
            target = alias.original;
        }
    }
    target
}

fn find_generic_command(command: &str) -> Option<usize> {
    let target = resolve_alias(ALIASES, command);
    COMMANDS
        .iter()
        .position(|candidate| candidate.name.eq_ignore_ascii_case(target))
}

fn find_system_command(
    commands: &[SystemCommand],
    aliases: &[CommandAlias],
    command: &str,
) -> Option<usize> {
    let target = resolve_alias(aliases, command);
    commands
        .iter()
        .position(|candidate| candidate.name.eq_ignore_ascii_case(target))
}

fn byte_at(text: &str, index: usize) -> u8 {
    text.as_bytes().get(index).copied().unwrap_or(0)
}

fn prefix_compare(name: &str, token: &str, len: usize) -> i32 {
    for index in 0..len {
        let a = name
            .as_bytes()
            .get(index)
            .copied()
            .unwrap_or(0)
            .to_ascii_lowercase();
        let b = token
            .as_bytes()
            .get(index)
            .copied()
            .unwrap_or(0)
            .to_ascii_lowercase();
        if a != b {
            return if a > b { 1 } else { -1 };
        }
    }
    0
}

fn write_aliases(backend: &mut dyn Backend, name: &str, aliases: &[CommandAlias], label: &str) {
    let mut printed = false;
    for alias in aliases.iter().filter(|alias| alias.original == name) {
        if !printed {
            backend.write(label);
            printed = true;
        }
        backend.write(" ");
        backend.write(alias.name);
    }
    if printed {
        backend.write("\n");
    }
}

fn write_command_table<'a>(
    backend: &mut dyn Backend,
    commands: impl Iterator<Item = (&'a str, &'a str)>,
    aliases: &[CommandAlias],
) {
    for (name, summary) in commands {
        backend.write(&format!("{name:<15}  {summary}\n"));
        write_aliases(backend, name, aliases, "                 Aliases:");
    }
}

fn write_command_summary<'a>(
    backend: &mut dyn Backend,
    name: &str,
    commands: impl Iterator<Item = (&'a str, &'a str)>,
    aliases: &[CommandAlias],
) {
    for (candidate, summary) in commands {
        if candidate == name {
            backend.write(&format!(" {summary}\n"));
            write_aliases(backend, name, aliases, " Aliases:");
            return;
        }
    }
}
