//! Port of `src/debugger/debugger.c`.
//!
//! The debugger is a CPU component that owns a platform adapter and a list of
//! modules (CLI, GDB stub, access logger, ...). Emulator access is expressed
//! through [`DebuggerCore`] rather than reaching into `mCore`/`ARMCore`.

use std::fmt;

/// `DEBUGGER_ID`, the component identifier registered with the CPU.
pub const DEBUGGER_ID: u32 = 0xDEAD_BEEF;

/// Debugger implementation requested by `mDebuggerCreateModule`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DebuggerType {
    None = 0,
    Custom,
    Cli,
    Gdb,
    AccessLogger,
    Max,
}

/// Debugger lifecycle state (`enum mDebuggerState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum DebuggerState {
    #[default]
    Created = 0,
    Paused,
    Running,
    Callback,
    Shutdown,
}

/// Reason a debugger entry was triggered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EntryReason {
    Manual = 0,
    Attached,
    Breakpoint,
    Watchpoint,
    IllegalOp,
    Stack,
}

/// Watchpoint access types (`enum mWatchpointType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum WatchpointType {
    #[default]
    Write = 1,
    Read = 2,
    ReadWrite = 3,
    Change = 4,
    WriteChange = 5,
}

impl WatchpointType {
    /// `watchType & WATCHPOINT_WRITE` from the C stub.
    #[must_use]
    pub fn includes_write(self) -> bool {
        (self as u8) & (WatchpointType::Write as u8) != 0
    }
}

/// Breakpoint kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum BreakpointType {
    #[default]
    Hardware = 0,
    Software,
}

/// Memory access source attached to watchpoint entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum MemoryAccessSource {
    #[default]
    Unknown = 0,
    Program,
    Dma,
    System,
    Decompress,
    Copy,
}

/// Stack trace behaviour flags (`enum mStackTraceMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum StackTraceMode {
    #[default]
    Disabled = 0,
    Enabled = 1,
    BreakOnReturn = 2,
    BreakOnCall = 4,
    BreakOnBoth = 6,
}

/// One breakpoint. The C `condition` parse tree is represented by the
/// optional expression text; evaluation belongs to the platform.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Breakpoint {
    /// Platform-assigned identifier.
    pub id: i64,
    /// Breakpoint address.
    pub address: u32,
    /// Address segment, or -1 for the default segment.
    pub segment: i32,
    /// Hardware or software breakpoint.
    pub break_type: BreakpointType,
    /// Optional condition expression.
    pub condition: Option<String>,
    /// Disabled breakpoints stay listed but do not fire.
    pub disabled: bool,
    /// Temporary breakpoints are removed after firing.
    pub is_temporary: bool,
}

/// One watchpoint over a half-open address range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Watchpoint {
    /// Platform-assigned identifier.
    pub id: i64,
    /// Address segment, or -1 for the default segment.
    pub segment: i32,
    /// First watched address.
    pub min_address: u32,
    /// One past the last watched address.
    pub max_address: u32,
    /// Access type that triggers the watchpoint.
    pub watch_type: WatchpointType,
    /// Optional condition expression.
    pub condition: Option<String>,
    /// Disabled watchpoints stay listed but do not fire.
    pub disabled: bool,
}

/// A memory block reported to the debugger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryBlock {
    /// Platform identifier.
    pub id: usize,
    /// First address.
    pub start: u32,
    /// One past the last address.
    pub end: u32,
    /// Size in bytes.
    pub size: u32,
    /// `mCORE_MEMORY_*` flags.
    pub flags: u32,
}

/// `mCORE_MEMORY_READ`.
pub const MEMORY_READ: u32 = 0x01;
/// `mCORE_MEMORY_WRITE`.
pub const MEMORY_WRITE: u32 = 0x02;
/// `mCORE_MEMORY_RW`.
pub const MEMORY_RW: u32 = 0x03;
/// `mCORE_MEMORY_WORM`.
pub const MEMORY_WORM: u32 = 0x04;
/// `mCORE_MEMORY_MAPPED`.
pub const MEMORY_MAPPED: u32 = 0x10;
/// `mCORE_MEMORY_VIRTUAL`.
pub const MEMORY_VIRTUAL: u32 = 0x20;

/// Per-access flags for an instruction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccessLogFlags {
    /// Entry was read.
    pub read: bool,
    /// Entry was written.
    pub write: bool,
    /// Entry was executed.
    pub execute: bool,
    /// Entry was aborted.
    pub abort: bool,
    /// 8-bit access.
    pub access8: bool,
    /// 16-bit access.
    pub access16: bool,
    /// 32-bit access.
    pub access32: bool,
    /// 64-bit access.
    pub access64: bool,
}

/// Instruction information gathered by a platform.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DebuggerInstructionInfo {
    /// Instruction address.
    pub address: u32,
    /// Address segment.
    pub segment: i32,
    /// Instruction width in bytes.
    pub width: u32,
    /// Per-beat access flags (`INSN_LENGTH_MAX` entries are kept in the port).
    pub flags: [AccessLogFlags; 4],
}

/// Data attached to a debugger entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum EntryKind {
    /// No extra data.
    #[default]
    None,
    /// Breakpoint hit.
    Breakpoint {
        /// Trapped opcode, when known.
        opcode: u32,
        /// Hardware or software breakpoint.
        break_type: BreakpointType,
    },
    /// Watchpoint hit.
    Watchpoint {
        /// Value before the access.
        old_value: u32,
        /// Value after the access.
        new_value: u32,
        /// Trigger condition.
        watch_type: WatchpointType,
        /// Actual access type.
        access_type: WatchpointType,
        /// Source of the access.
        access_source: MemoryAccessSource,
    },
    /// Stack trace event.
    StackTrace {
        /// Trace mode that fired.
        trace_type: StackTraceMode,
    },
}

/// Entry information passed to platforms and modules.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntryInfo {
    /// Entry address.
    pub address: u32,
    /// Address segment.
    pub segment: i32,
    /// Access width.
    pub width: i32,
    /// Related breakpoint/watchpoint identifier.
    pub point_id: Option<i64>,
    /// Module that should receive the entry, if any.
    pub target: Option<usize>,
    /// Reason-specific data.
    pub kind: EntryKind,
}

/// ARM execution mode (`MODE_ARM`/`MODE_THUMB`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ExecutionMode {
    #[default]
    Arm = 0,
    Thumb = 1,
}

/// Minimal ARM register file used by the GDB stub.
///
/// The C stub reaches into `ARMCore` for `gprs`, `cpsr.packed`, `cpsr.t` and
/// `executionMode`; [`DebuggerCore::cpu`] exposes exactly that surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArmCpu {
    /// General purpose registers, including the PC at index 15.
    pub gprs: [i32; 16],
    /// Packed CPSR.
    pub cpsr: u32,
    /// Current execution mode, tracked independently of the CPSR like `ARMCore`.
    pub execution_mode: ExecutionMode,
}

impl Default for ArmCpu {
    fn default() -> Self {
        Self::new()
    }
}

impl ArmCpu {
    /// Zeroed register file in ARM mode.
    #[must_use]
    pub fn new() -> Self {
        Self {
            gprs: [0; 16],
            cpsr: 0,
            execution_mode: ExecutionMode::Arm,
        }
    }

    /// True when the CPSR T bit is set.
    #[must_use]
    pub fn thumb(&self) -> bool {
        self.cpsr & (1 << 5) != 0
    }

    /// Program counter as GDB sees it (`gprs[15] - instruction size`).
    #[must_use]
    pub fn read_pc(&self) -> u32 {
        let size = if self.thumb() { 2 } else { 4 };
        (self.gprs[15] as u32).wrapping_sub(size)
    }

    /// Apply the architectural PC write: clear bit 0 and prefetch the next
    /// instruction (`ARMWritePC`/`ThumbWritePC`).
    pub fn write_pc(&mut self) {
        let size = match self.execution_mode {
            ExecutionMode::Arm => 4,
            ExecutionMode::Thumb => 2,
        };
        let pc = (self.gprs[15] as u32) & !1;
        self.gprs[15] = pc.wrapping_add(size) as i32;
    }
}

/// Emulator services required by the debugger core and GDB stub.
///
/// This trait replaces the C code's direct `mCore`/`ARMCore`/`mDebuggerPlatform`
/// access. Breakpoints and watchpoints live on the core because their storage
/// is architecture-specific in mGBA.
pub trait DebuggerCore {
    /// Mutable CPU register file.
    fn cpu(&mut self) -> &mut ArmCpu;

    /// Execute one instruction.
    fn step(&mut self);

    /// Run until the next breakpoint or event (C `runLoop`).
    fn run_loop(&mut self) {}

    /// Frame counter used by `mDebuggerRunFrame`.
    fn frame_counter(&self) -> u32 {
        0
    }

    /// Read one byte through the debugger memory interface.
    fn read8(&mut self, address: u32, segment: i32) -> u8;

    /// Write one byte through the patching interface.
    fn write8(&mut self, address: u32, segment: i32, value: u8);

    /// Memory blocks for `qXfer:memory-map:read`.
    fn list_memory_blocks(&self) -> Vec<MemoryBlock>;

    /// Add a breakpoint and return its identifier.
    fn set_breakpoint(&mut self, owner: Option<usize>, breakpoint: &Breakpoint) -> i64;

    /// Add a watchpoint and return its identifier.
    fn set_watchpoint(&mut self, owner: Option<usize>, watchpoint: &Watchpoint) -> i64;

    /// All breakpoints visible to the debugger.
    fn list_breakpoints(&self) -> Vec<Breakpoint>;

    /// All watchpoints visible to the debugger.
    fn list_watchpoints(&self) -> Vec<Watchpoint>;

    /// Remove a breakpoint or watchpoint by identifier.
    fn clear_breakpoint(&mut self, id: i64) -> bool;

    /// Reset the emulated machine (GDB `R` packet).
    fn reset(&mut self) {}

    /// Resolve a symbol or register name.
    fn lookup_identifier(&mut self, _name: &str) -> Option<(i32, i32)> {
        None
    }
}

/// Architecture-specific debugger behaviour.
pub trait DebuggerPlatform {
    /// Initialise against a CPU (`mDebuggerPlatform::init`).
    fn init(&mut self, _cpu: &mut ArmCpu) {}

    /// Tear down.
    fn deinit(&mut self) {}

    /// The debugger entered.
    fn entered(&mut self, _reason: EntryReason, _info: Option<&EntryInfo>) {}

    /// Whether a breakpoint check is needed each instruction.
    fn has_breakpoints(&self) -> bool {
        false
    }

    /// Check whether a breakpoint fired.
    fn check_breakpoints(&mut self, _core: &mut dyn DebuggerCore) {}

    /// Current stack trace mode.
    fn get_stack_trace_mode(&self) -> StackTraceMode {
        StackTraceMode::Disabled
    }

    /// Update the stack trace mode.
    fn set_stack_trace_mode(&mut self, _mode: StackTraceMode) {}

    /// Recompute the stack trace after stepping.
    fn update_stack_trace(&mut self, _core: &mut dyn DebuggerCore) -> bool {
        false
    }

    /// Resolve a symbol or register name.
    fn lookup_identifier(
        &mut self,
        _core: &mut dyn DebuggerCore,
        _name: &str,
    ) -> Option<(i32, i32)> {
        None
    }
}

/// One stack frame (`struct mStackFrame`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StackFrame {
    /// Segment of the call instruction.
    pub call_segment: i32,
    /// Address of the call instruction.
    pub call_address: u32,
    /// Segment of the frame entry point.
    pub entry_segment: i32,
    /// Address of the frame entry point.
    pub entry_address: u32,
    /// Segment of the frame base.
    pub frame_base_segment: i32,
    /// Address of the frame base.
    pub frame_base_address: u32,
    /// Opaque per-frame registers.
    pub regs: Vec<u8>,
    /// Frame has returned.
    pub finished: bool,
    /// Break when this frame returns.
    pub break_when_finished: bool,
    /// Interrupt when this frame returns.
    pub interrupt: bool,
}

type RegisterFormatter = Box<dyn FnMut(&StackFrame) -> String>;

/// Stack trace container (`struct mStackTrace`).
#[derive(Default)]
pub struct StackTrace {
    /// Frames, innermost first.
    pub stack: Vec<StackFrame>,
    /// Size of the per-frame register snapshot.
    pub registers_size: usize,
    formatter: Option<RegisterFormatter>,
}

impl StackTrace {
    /// Empty trace.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop all frames.
    pub fn clear(&mut self) {
        self.stack.clear();
    }

    /// Append a frame.
    pub fn push(&mut self, frame: StackFrame) {
        self.stack.push(frame);
    }

    /// Install the register formatter used by frontends.
    pub fn set_formatter(&mut self, formatter: RegisterFormatter) {
        self.formatter = Some(formatter);
    }

    /// Format one frame's registers, if a formatter is installed.
    pub fn format_registers(&mut self, frame: &StackFrame) -> Option<String> {
        self.formatter.as_mut().map(|formatter| formatter(frame))
    }
}

impl fmt::Debug for StackTrace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StackTrace")
            .field("stack", &self.stack)
            .field("registers_size", &self.registers_size)
            .field("has_formatter", &self.formatter.is_some())
            .finish()
    }
}

/// A debugger frontend attached as a module.
pub trait DebuggerModule {
    /// Initialise after the debugger attaches to a core.
    fn init(&mut self) {}
    /// Tear down.
    fn deinit(&mut self) {}
    /// Debugger is paused; the module may block waiting for commands.
    fn paused(&mut self, _timeout_ms: i32) {}
    /// Periodic update.
    fn update(&mut self) {}
    /// Debugger entered.
    fn entered(&mut self, _reason: EntryReason, _info: Option<&EntryInfo>) {}
    /// Callback requested through [`Debugger::set_needs_callback`].
    fn custom(&mut self) {}
    /// Interrupt requested.
    fn interrupt(&mut self) {}

    /// Whether this module currently holds the debugger paused.
    fn is_paused(&self) -> bool {
        false
    }

    /// Set the paused flag.
    fn set_paused(&mut self, _paused: bool) {}

    /// Whether this module wants a callback each step.
    fn needs_callback(&self) -> bool {
        false
    }

    /// Set the callback flag.
    fn set_needs_callback(&mut self, _needs: bool) {}
}

/// Debugger state machine and module list (`struct mDebugger`).
#[derive(Default)]
pub struct Debugger {
    /// Current state.
    pub state: DebuggerState,
    /// Attached modules, in attach order.
    pub modules: Vec<Box<dyn DebuggerModule>>,
    /// Stack trace data.
    pub stack_trace: StackTrace,
}

impl Debugger {
    /// Create a debugger in [`DebuggerState::Created`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Attach a module, returning its index.
    ///
    /// C's `mDebuggerAttachModule` immediately initialises modules attached
    /// after the debugger reached `DEBUGGER_CREATED`.
    pub fn attach_module(&mut self, module: Box<dyn DebuggerModule>) -> usize {
        self.modules.push(module);
        let id = self.modules.len() - 1;
        if self.state > DebuggerState::Created && self.state < DebuggerState::Shutdown {
            self.modules[id].init();
        }
        id
    }

    /// Detach the module at `id`, if present.
    pub fn detach_module(&mut self, id: usize) -> Option<Box<dyn DebuggerModule>> {
        if id >= self.modules.len() {
            return None;
        }
        if self.state > DebuggerState::Created && self.state < DebuggerState::Shutdown {
            self.modules[id].deinit();
        }
        Some(self.modules.remove(id))
    }

    /// Run one debugger iteration, mirroring `mDebuggerRunTimeout`.
    ///
    /// `timeout_ms` is handed to paused modules; the GDB stub uses it as a
    /// receive timeout.
    pub fn run_timeout(
        &mut self,
        core: &mut dyn DebuggerCore,
        platform: &mut dyn DebuggerPlatform,
        timeout_ms: i32,
    ) {
        match self.state {
            DebuggerState::Running => {
                if platform.has_breakpoints() {
                    core.step();
                    platform.check_breakpoints(core);
                } else {
                    core.run_loop();
                }
            }
            DebuggerState::Callback => {
                core.step();
                platform.check_breakpoints(core);
                for module in &mut self.modules {
                    if module.needs_callback() {
                        module.custom();
                    }
                }
            }
            DebuggerState::Paused => {
                let mut any_paused = false;
                for module in &mut self.modules {
                    if module.is_paused() {
                        module.paused(timeout_ms);
                        if module.is_paused() {
                            any_paused = true;
                        }
                    } else if module.needs_callback() {
                        module.custom();
                    }
                }
                if self.state == DebuggerState::Paused && !any_paused {
                    self.state = DebuggerState::Running;
                }
            }
            DebuggerState::Created => {
                // C logs "Attempted to run debugger before initialization".
            }
            DebuggerState::Shutdown => {}
        }
    }

    /// Run one iteration with the default 50 ms timeout.
    pub fn run(&mut self, core: &mut dyn DebuggerCore, platform: &mut dyn DebuggerPlatform) {
        self.run_timeout(core, platform, 50);
    }

    /// Run until the next frame boundary.
    pub fn run_frame(&mut self, core: &mut dyn DebuggerCore, platform: &mut dyn DebuggerPlatform) {
        let frame = core.frame_counter();
        loop {
            self.run(core, platform);
            if core.frame_counter() != frame {
                break;
            }
        }
    }

    /// Enter the debugger, notifying the platform and every module.
    pub fn enter(
        &mut self,
        platform: &mut dyn DebuggerPlatform,
        reason: EntryReason,
        info: Option<&EntryInfo>,
    ) {
        platform.entered(reason, info);

        let target = info.and_then(|info| info.target);
        if let Some(target) = target {
            // Deliver only to the requested module (C jumps to the last list
            // slot after finding it, which avoids entering it twice).
            if target < self.modules.len() {
                let module = &mut self.modules[target];
                module.set_paused(true);
                module.entered(reason, info);
            }
        } else {
            for module in &mut self.modules {
                module.set_paused(true);
                module.entered(reason, info);
            }
        }

        self.update_paused();
    }

    /// Raise interrupt handlers on every module.
    pub fn interrupt(&mut self) {
        for module in &mut self.modules {
            module.interrupt();
        }
    }

    /// Recompute [`Debugger::state`] from module flags.
    pub fn update_paused(&mut self) {
        if self.state == DebuggerState::Shutdown {
            return;
        }

        let mut any_paused = false;
        let mut any_callback = false;
        for module in &self.modules {
            any_paused |= module.is_paused();
            any_callback |= module.needs_callback();
        }
        self.state = if any_paused {
            DebuggerState::Paused
        } else if any_callback {
            DebuggerState::Callback
        } else {
            DebuggerState::Running
        };
    }

    /// Mark the debugger as shutting down.
    pub fn shutdown(&mut self) {
        self.state = DebuggerState::Shutdown;
    }

    /// Whether the debugger has shut down.
    #[must_use]
    pub fn is_shutdown(&self) -> bool {
        self.state == DebuggerState::Shutdown
    }

    /// Send a periodic update to every module.
    pub fn update(&mut self) {
        for module in &mut self.modules {
            module.update();
        }
    }

    /// Set a module's callback flag and refresh the debugger state
    /// (`mDebuggerModuleSetNeedsCallback`).
    pub fn set_needs_callback(&mut self, id: usize, needs: bool) {
        if let Some(module) = self.modules.get_mut(id) {
            module.set_needs_callback(needs);
        }
        self.update_paused();
    }

    /// Clear a module's callback flag and refresh the debugger state.
    pub fn clear_needs_callback(&mut self, id: usize) {
        self.set_needs_callback(id, false);
    }

    /// Resolve a name through the core, then the platform, mirroring
    /// `mDebuggerLookupIdentifier` (symbols, core registers, platform).
    pub fn lookup_identifier(
        &mut self,
        core: &mut dyn DebuggerCore,
        platform: &mut dyn DebuggerPlatform,
        name: &str,
    ) -> Option<(i32, i32)> {
        if let Some(result) = core.lookup_identifier(name) {
            return Some(result);
        }
        platform.lookup_identifier(core, name)
    }

    /// Notify the platform that the debugger was initialised and initialise
    /// all modules (`_mDebuggerInit`).
    pub fn init(&mut self, cpu: &mut ArmCpu, platform: &mut dyn DebuggerPlatform) {
        self.state = DebuggerState::Running;
        platform.init(cpu);
        for module in &mut self.modules {
            module.init();
        }
    }

    /// Deinitialise modules and the platform (`_mDebuggerDeinit`).
    pub fn deinit(&mut self, platform: &mut dyn DebuggerPlatform) {
        self.state = DebuggerState::Shutdown;
        for module in &mut self.modules {
            module.deinit();
        }
        platform.deinit();
    }
}
