//! Builds the C original of the POSIX anonymous memory helpers into a test oracle.
//!
//! `src/platform/posix/memory.c` selects between `mmap`/`munmap` and a `calloc`/`free`
//! fallback. The fallback is the branch a sanitizer build takes, and it is the only branch
//! that compiles on Windows, so the oracle builds it with `DISABLE_ANON_MMAP` and compares
//! its zeroing/failure contract with the Rust port.
//!
//! `feature-cli`'s oracle already links `src/util/memory.c`, which defines the same two
//! symbols, so the oracle build renames them before they reach the linker.
//!
//! The rest of the oracle is host-side: it re-exposes `%g` formatting and the `strtoul` /
//! `strtol` conversions the perf, fuzz and headless option parsers rely on, so those ports
//! can be compared against the C library on the same machine.
//!
//! The three `main.c` files are not compiled: each reaches an emulator core through dozens
//! of `struct mCore` entry points, and stubbing the whole machine would test the stub. Their
//! argument validation and control flow are instead exercised against fake cores in the
//! integration tests, with the shared libc conversions checked differentially here.
//!
//! The oracle is linked only into this crate's tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let memory = root.join("src/platform/posix/memory.c");
    println!("cargo:rerun-if-changed={}", memory.display());

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        // `sys/mman.h` does not exist on Windows; this is the fallback a sanitizer build
        // selects, with identical zeroing and error behavior.
        .define("DISABLE_ANON_MMAP", None)
        // Keep clear of `src/util/memory.c`, which the `feature-cli` oracle also links.
        .define("anonymousMemoryMap", "platform_oracle_anonymous_memory_map")
        .define("mappedMemoryFree", "platform_oracle_mapped_memory_free")
        .warnings(false)
        .file(&memory)
        .file(manifest.join("tests/support/oracle.c"));
    build.compile("platform_tools_oracle");
}
