//! Builds the C DMA controller and its fake GBA core into the test oracle.
//!
//! `src/gba/dma.c` is compiled unmodified against the real mGBA headers. `oracle.c` supplies
//! the IO/memory helpers `dma.c` reaches through `ARMCore` (load/store callbacks over flat GBA
//! region buffers), plus timing, IRQ, waitstate and savedata pieces. Those are emulator core
//! responsibilities, not part of `dma.c`. The oracle is linked only into the integration tests;
//! the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = ["src/gba/dma.c"];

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
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("gba_dma_oracle");
}
