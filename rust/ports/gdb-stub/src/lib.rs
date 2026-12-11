#![forbid(unsafe_code)]
//! Safe Rust port of mGBA's debugger core (`src/debugger/debugger.c`) and GDB
//! remote stub (`src/debugger/gdb-stub.c`).
//!
//! The emulator-facing surface is [`DebuggerCore`], a trait replacing direct
//! access to `mCore`/`ARMCore`. [`GdbStub`] speaks the GDB remote serial
//! protocol over [`std::net::TcpListener`]/[`std::net::TcpStream`].

pub mod debugger;
pub mod gdb;

pub use debugger::{
    AccessLogFlags, ArmCpu, Breakpoint, BreakpointType, DEBUGGER_ID, Debugger, DebuggerCore,
    DebuggerInstructionInfo, DebuggerModule, DebuggerPlatform, DebuggerState, DebuggerType,
    EntryInfo, EntryKind, EntryReason, ExecutionMode, MEMORY_MAPPED, MEMORY_READ, MEMORY_RW,
    MEMORY_VIRTUAL, MEMORY_WORM, MEMORY_WRITE, MemoryAccessSource, MemoryBlock, StackFrame,
    StackTrace, StackTraceMode, Watchpoint, WatchpointType,
};
pub use gdb::{
    GDB_STUB_INTERVAL, GDB_STUB_MAX_LINE, GdbAckState, GdbError, GdbStub, GdbWatchpointsBehavior,
};
