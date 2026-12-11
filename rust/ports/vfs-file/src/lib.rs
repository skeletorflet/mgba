#![forbid(unsafe_code)]
//! Rust port of mGBA's `FILE*`-backed [`VFile`](struct.VFile).
//!
//! The module mirrors `src/util/vfs/vfs-file.c`: [`VFile::open`] replaces `VFileFOpen`,
//! including the `"r+b"` create-if-missing fallback, and the operations follow the same
//! semantics as the C function pointers. The built-in [`std::fs::File`] is always binary,
//! so text-mode (`b`-less) modes do not translate line endings the way `fopen` does on
//! Windows; binary modes behave identically.
//!
//! Integration tests link the C original as an oracle and compare return values and file
//! contents on generated operation sequences.

mod file;

pub use file::{VFile, Whence};
