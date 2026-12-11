//! Builds the C original into a test oracle.
//!
//! `src/gba/video.c` and `src/core/timing.c` are compiled unmodified. `tests/support/oracle.c`
//! supplies the rest of `struct GBA`: the renderer object, the memory map's OAM/PRAM/VRAM
//! storage, the DMA/IRQ/frame callbacks, and the `io.c` write path the tests drive. Those are
//! machine responsibilities, not `video.c`. The oracle is linked only into the integration
//! tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = ["src/gba/video.c", "src/core/timing.c"];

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
    build.compile("gba_video_oracle");
}
