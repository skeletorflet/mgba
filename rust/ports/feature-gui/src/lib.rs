#![forbid(unsafe_code)]
//! Rust port of mGBA's generic GUI helpers.
//!
//! The C files in `src/feature/gui` sit between a platform GUI and the emulator core:
//!
//! - [`config`] reproduces `gui-config.c`: the option menu, its state loading and the save
//!   rules, including the BIOS pickers, the GB palette table and the recent-file values.
//! - [`remap`] reproduces `remap.c`: the remap rows and the final binding pass, plus
//!   conflict reporting.
//! - [`cheats`] reproduces `cheats.c` on top of the [`cheats`] crate, which owns parsing.
//! - [`runner`] reproduces the observable parts of `gui-runner.c`: frame scheduling, input
//!   actions, the pause commands and the callback wiring, behind traits instead of the
//!   platform's menu and window APIs.
//!
//! Integration tests drive the C originals through scripted menus (config, remap, cheats)
//! and the Rust runner through a fake core.

pub mod cheats;
pub mod config;
pub mod remap;
pub mod runner;
