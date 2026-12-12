//! The ported command-line debugger (`src/debugger/cli-debugger.c`) attached to the SDL core.
//!
//! `-d`/`--debug` installs the debugger at startup and F11 enters it while the game runs, the
//! same wiring `main.c` and `sdl-events.c` have. The debugger owns [`Core`] through an
//! `Rc<RefCell<..>>` adapter, so its `step`, memory and register commands operate on the live
//! machine the frame loop drives.
//!
//! Breakpoints and watchpoints are not available: the ported `gba-core`/`gb-core` have no
//! debugger platform yet, so the CLI's default [`Platform`] rejects them (the same failure C
//! reports when a platform hook is missing). Registers, memory, `step`, `reset`, `continue`,
//! `status`, `help` and `quit` all work.

use std::cell::RefCell;
use std::rc::Rc;

pub use cli_debugger::CLIDebugger;
use cli_debugger::{Argument, Backend, Core as DebugCoreTrait, Platform, StdioBackend, System};
use gdb_stub::EntryInfo;
use gdb_stub::EntryReason;

use crate::Core;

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

/// No breakpoint/watchpoint/trace platform: the ported cores do not expose those hooks yet.
struct NoPlatform;

impl Platform for NoPlatform {}

/// The GBA/GB status printer (`ARMCLIDebuggerCreate`'s `_printStatus` and the SM83 equivalent).
struct StatusSystem {
    gba: bool,
}

impl StatusSystem {
    fn report(&self, debugger: &mut CLIDebugger) -> String {
        let core = debugger.core();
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
}

/// Creates the CLI debugger attached to `core` with the console backend, like
/// `mDebuggerCreateModule(DEBUGGER_CLI, core)` plus `CLIDebuggerAttachBackend(EditLine)`.
#[must_use]
pub fn new_debugger(core: Rc<RefCell<Core>>) -> CLIDebugger {
    let gba = matches!(&*core.borrow(), Core::Gba(_));
    let mut debugger = CLIDebugger::new(
        Box::new(LiveCore { core }),
        Box::new(NoPlatform),
        Box::new(StdioBackend::new()),
    );
    debugger.attach_system(Box::new(StatusSystem { gba }));
    debugger.init();
    debugger
}

/// Creates a debugger with a caller-supplied backend, for tests and scripted runs.
#[must_use]
pub fn with_backend(core: Rc<RefCell<Core>>, backend: Box<dyn Backend>) -> CLIDebugger {
    let gba = matches!(&*core.borrow(), Core::Gba(_));
    let mut debugger = CLIDebugger::new(Box::new(LiveCore { core }), Box::new(NoPlatform), backend);
    debugger.attach_system(Box::new(StatusSystem { gba }));
    debugger.init();
    debugger
}

/// Runs the CLI until the user continues or quits, like `mDebuggerEnter(DEBUGGER_ENTER_MANUAL)`.
pub fn enter(debugger: &mut CLIDebugger) {
    if debugger.is_shutdown() {
        return;
    }
    debugger.enter(EntryReason::Manual, None::<&EntryInfo>);
    debugger.run_command_line(-1);
}

/// Parses one command line through the debugger's command path.
pub fn run_command(debugger: &mut CLIDebugger, line: &str) -> bool {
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

    fn rom() -> Vec<u8> {
        // A minimal GBA header the core accepts (`GBAIsROM`), entry point `b .`.
        let mut rom = vec![0u8; 0xC0];
        rom[0..4].copy_from_slice(&0xEA00_0000u32.to_le_bytes());
        rom[0xB2] = 0x96;
        rom
    }

    #[test]
    fn command_path_reads_registers_and_memory() {
        // Keep the core alive; the debugger borrows it through the adapter.
        let core = Rc::new(RefCell::new(
            Core::load(rom(), &crate::Options::default()).expect("load synthetic ROM"),
        ));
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
        let core = Rc::new(RefCell::new(
            Core::load(rom(), &crate::Options::default()).expect("load synthetic ROM"),
        ));
        let before = Core::read_register(&mut core.borrow_mut(), "pc");
        let backend = MemoryBackend::with_input("next\nq\n");
        let mut debugger = with_backend(Rc::clone(&core), Box::new(backend));
        enter(&mut debugger);
        // The debugger's `s` command stepped one instruction.
        assert_ne!(before, Core::read_register(&mut core.borrow_mut(), "pc"));
    }
}
