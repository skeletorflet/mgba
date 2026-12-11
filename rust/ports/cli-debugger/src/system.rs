//! System seam, replacing `struct CLIDebuggerSystem`.
//!
//! The C CLI lets the GBA/GB system layer append its own command tables,
//! disassembly and status output. The same hooks are expressed as a trait with
//! static command tables. A command's `action` value is opaque to the CLI and
//! passed back to [`System::run_command`].

use crate::debugger::{Argument, CLIDebugger};

/// A command abbreviation (`struct CLIDebuggerCommandAlias`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandAlias {
    /// The abbreviation as typed.
    pub name: &'static str,
    /// The command it resolves to.
    pub original: &'static str,
}

/// A system-provided command (`struct CLIDebuggerCommandSummary`).
#[derive(Clone, Copy, Debug)]
pub struct SystemCommand {
    /// Command name.
    pub name: &'static str,
    /// Argument format; see the C `_tryCommands` parser.
    pub format: &'static str,
    /// One-line help text.
    pub summary: &'static str,
    /// Identifier passed to [`System::run_command`].
    pub action: usize,
}

/// The bank/CPU-specific half of the CLI debugger.
pub trait System {
    /// C `system->init`.
    fn init(&mut self) {}
    /// C `system->deinit`.
    fn deinit(&mut self) {}
    /// C `system->custom`; returning `true` keeps the debugger's callback
    /// flag set.
    fn custom(&mut self, _debugger: &mut CLIDebugger) -> bool {
        true
    }
    /// C `system->disassemble`.
    fn disassemble(&mut self, _debugger: &mut CLIDebugger, _args: &[Argument]) {}
    /// C `system->printStatus`.
    fn print_status(&mut self, _debugger: &mut CLIDebugger) {}
    /// Name used in the help header (`system->name`).
    fn name(&self) -> &'static str {
        ""
    }
    /// Platform name used in the help header (`system->platformName`).
    fn platform_name(&self) -> &'static str {
        ""
    }
    /// System commands (`system->commands`).
    fn commands(&self) -> &'static [SystemCommand] {
        &[]
    }
    /// System command aliases (`system->commandAliases`).
    fn command_aliases(&self) -> &'static [CommandAlias] {
        &[]
    }
    /// Platform commands (`system->platformCommands`).
    fn platform_commands(&self) -> &'static [SystemCommand] {
        &[]
    }
    /// Platform command aliases (`system->platformCommandAliases`).
    fn platform_command_aliases(&self) -> &'static [CommandAlias] {
        &[]
    }
    /// Executes a command previously offered by [`Self::commands`] or
    /// [`Self::platform_commands`].
    fn run_command(&mut self, _action: usize, _debugger: &mut CLIDebugger, _args: &[Argument]) {}
}
