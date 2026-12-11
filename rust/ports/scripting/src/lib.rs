#![forbid(unsafe_code)]
//! Safe Rust port of mGBA's scripting bridge (`src/core/scripting.c`) and the
//! Lua-facing pieces it needs from `src/script/`.
//!
//! The C file connects four things: an `mScriptBridge` holding named engines, a
//! Lua context with its globals, a `console` singleton, and an `emu` adapter
//! that exposes a `struct mCore` and its memory domains. This crate models the
//! same shape:
//!
//! * [`ScriptContext`] owns a vendored Lua 5.4.9 state and installs `console`,
//!   `callbacks`, `C`, `print`, `warn` and the per-chunk `script` table.
//! * [`ScriptContext::attach_core`] installs `emu` from a [`ScriptCore`].
//! * [`ScriptBridge`] / [`ScriptEngine`] mirror `mScriptBridge` and the
//!   `mScriptEngine` vtable; [`LuaEngine`] adapts a context to that interface.
//!
//! # Fidelity
//!
//! Function names, argument order, default values and return conventions follow
//! the Lua bindings in `scripting.c`:
//!
//! * `emu:read8/16/32`, `readRange`, `write8/16/32`, `readRegister`,
//!   `writeRegister`, keys, `runFrame`, `step`, `reset`, savestates and
//!   screenshots.
//! * `emu:frameCount`/`emu:cycleCount` are aliases for `emu:currentFrame` and
//!   `emu:currentCycle`.
//! * `emu.memory.<domain>` with `read8/16/32`, `readRange`, `write8/16/32`,
//!   `base`, `bound`, `size`, `name`; segment translation is the C macro pair.
//! * `emu:setBreakpoint`, `setWatchpoint`, `setRangeWatchpoint`,
//!   `clearBreakpoint`, `currentCycle`; callbacks receive the C info table
//!   (`address`, `width`, `segment`, `oldValue`, `newValue`, `accessType`).
//! * `console:log/warn/error/createBuffer`, `callbacks:add/oneshot/remove`,
//!   the `C` constant namespaces, and the `print`/`warn` shims, including the
//!   `console`-missing stdout fallback in `print`.
//!
//! Deliberately not implemented: the rotation and solar-sensor peripheral
//! adapters (`setRotationCallbacks`, `setSolarSensorCallback`), the socket
//! library, canvas/image drawing, and input devices. Those are separate
//! `src/script/` modules rather than `scripting.c`; the corresponding methods
//! are absent from `emu` instead of being stubbed. `screenshotToImage` returns a
//! table (`width`, `height`, `stride`, `format`, `pixels`) rather than a Lua
//! `mImage` userdata. The bridge also has no `mDebugger` pointer pair
//! (`mScriptBridgeSetDebugger`/`GetDebugger`); debugger entries go directly to
//! [`ScriptContext::debugger_entered`], which is what the Lua engine consumes.
//!
//! Lua's `debug` library is not opened because this crate forbids `unsafe` and
//! mlua only exposes it through its unsafe constructor. Everything else uses
//! `StdLib::ALL_SAFE`, the same Lua 5.4 base as mGBA.
//!
//! # Oracle
//!
//! A differential oracle was not practical: `scripting.c` needs the whole
//! `mScriptContext`/`mScriptValue` runtime, `mCore`, `mDebugger` and `VFile`,
//! and the ticket forbids using the C core. Behaviour is covered instead by
//! integration tests driving real Lua chunks against a mock [`ScriptCore`].

pub mod bridge;
pub mod console;
pub mod context;
pub mod core;

mod adapter;

pub use bridge::{LuaEngine, ScriptBridge, ScriptEngine};
pub use console::{LogLevel, LogRecord, Logger, MemoryLogger, StderrLogger, TextBuffer};
pub use context::{ScriptContext, ScriptError};
pub use core::{
    Breakpoint, BreakpointType, Checksum, ChecksumType, CoreEvent, CoreEventHandler,
    DebuggerEntryInfo, DebuggerEntryKind, DebuggerEntryReason, GameInfo, MemoryBlock,
    MemoryBlockFlags, PixelFormat, Platform, SavestateFlags, ScriptCore, Watchpoint,
    WatchpointType,
};

/// The vendored Lua library, for hosts that want to extend the environment.
pub use mlua;
