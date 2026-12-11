//! Builds the C memory bus into the test oracle.
//!
//! `src/gba/memory.c`, `src/gba/io.c` and `src/gba/savedata.c` are compiled unmodified against
//! the real mGBA headers. `tests/support/oracle.c` supplies the rest of the machine: the backing
//! region buffers, the renderer, the DMA/timing/audio/SIO hooks and the cart hardware stubs.
//! Those are emulator core responsibilities, not part of the bus. The oracle is linked only into
//! the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = ["src/gba/memory.c", "src/gba/io.c", "src/gba/savedata.c"];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        .define("BUILD_STATIC", None)
        .warnings(false);
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("gba_memory_oracle");
}
