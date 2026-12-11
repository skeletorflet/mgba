//! Port of mGBA's command-line debugger (`src/debugger/cli-debugger.c`), its
//! script engine (`src/debugger/cli-debugger-scripting.c`) and its console
//! backend (`src/debugger/cli-el-backend.c`).
//!
//! The emulator-facing surface is split into traits:
//!
//! * [`Backend`] replaces `struct CLIDebuggerBackend` (console input/output).
//! * [`Core`] replaces the `mCore` memory, register, execution and timing
//!   hooks used by the CLI.
//! * [`Platform`] replaces `struct mDebuggerPlatform` (breakpoints,
//!   watchpoints, tracing and stack traces).
//! * [`System`] replaces `struct CLIDebuggerSystem` (bank/CPU-specific
//!   commands and status output).
//! * [`ScriptingHost`] replaces the debugger-facing part of
//!   `struct mScriptBridge`.
//!
//! The expression parser, symbol table and stack trace are reused from
//! [`debugger_tools`]; breakpoint, watchpoint and entry types are reused from
//! [`gdb_stub`].

#![forbid(unsafe_code)]

pub mod backend;
pub mod debugger;
pub mod scripting;
pub mod system;

pub use backend::{Backend, MemoryBackend, StdioBackend};
pub use debugger::{
    Argument, CLIDebugger, Core, ERROR_INVALID_ARGS, ERROR_MISSING_ARGS, ERROR_OVERFLOW,
    INFO_BREAKPOINT_ADDED, INFO_WATCHPOINT_ADDED, Platform,
};
pub use scripting::{CliScriptEngine, ScriptBridge, ScriptEngine, ScriptingHost};
pub use system::{CommandAlias, System, SystemCommand};
