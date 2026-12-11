//! Builds the C original into a differential-test oracle.
//!
//! `src/gb/memory.c` is compiled unmodified against the real mGBA headers, together with the
//! real scheduler (`src/core/timing.c`). `tests/support/oracle.c` supplies the machine around
//! it: a fake `struct GB`/`SM83Core` with a flat ROM, SRAM, VRAM and OAM, a deterministic I/O
//! page, logging MBC hooks, the bank-switch entry points `memory.c` links against, and the
//! allocator used by `GBMemoryReset`. The resulting archive is linked into the integration
//! tests only; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = ["src/gb/memory.c", "src/core/timing.c"];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .define("BUILD_STATIC", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("gb_memory_oracle");
}
