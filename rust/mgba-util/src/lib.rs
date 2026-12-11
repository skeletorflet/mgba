#![forbid(unsafe_code)]
//! Idiomatic Rust ports of mGBA's utility modules.
//!
//! Each module replaces a C unit but exposes a Rust API instead of the C ABI; integration tests
//! link the C original as an oracle and compare results on fixed and generated inputs.

pub mod audio_buffer;
pub mod circle_buffer;
pub mod configuration;
pub mod disk;
pub mod formatting;
pub mod md5;
pub mod ring_fifo;
pub mod sha1;
pub mod string;
pub mod table;
pub mod timing;
pub mod vector;
pub mod vfs;
