//! Safe Rust port of mGBA's debugger support code.
//!
//! This crate covers the four debugger files that do not need the emulator
//! core: the expression parser, the symbol table, stack traces, and the access
//! logger. Each module replaces its C core/debugger dependency with a small
//! trait ([`parser::Environment`], [`access_logger::DebuggerHost`],
//! [`access_logger::MemorySource`]) so the logic can be tested in isolation.

#![forbid(unsafe_code)]

pub mod access_logger;
pub mod parser;
pub mod stack_trace;
pub mod symbols;

pub use access_logger::{
    AccessLogger, AccessRegion, AccessSource, DebuggerHost, EntryInfo, EntryReason,
    InstructionInfo, MemoryBlock, MemorySource, OpenMode, RegionInfo, Watchpoint,
};
pub use parser::{Environment, EvalError, Operation, ParseNode, ParseTree, Token, lex_expression};
pub use stack_trace::{StackFrame, StackTrace};
pub use symbols::SymbolTable;
