//! Builds the C BIOS SWI implementation and its fake GBA core into the test oracle.
//!
//! `src/gba/bios.c` is compiled unmodified against the real mGBA headers. `oracle.c` supplies
//! the emulator core pieces `bios.c` reaches through `struct GBA` and `struct ARMCore`: the ARM
//! CPU register file and banked registers, memory loads/stores over flat region buffers, the
//! video/audio buffers, the SWI vector, timing counters and logging. Those are emulator core
//! responsibilities, not part of `bios.c`. The oracle is linked only into the integration tests;
//! the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/oracle.h");

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        // Build the MGBA_EXPORT declarations as static definitions; the oracle never links a
        // DLL.
        .define("BUILD_STATIC", None)
        .warnings(false);
    let source = root.join("src/gba/bios.c");
    println!("cargo:rerun-if-changed={}", source.display());
    build.file(source);
    build.compile("gba_bios_oracle");
}
