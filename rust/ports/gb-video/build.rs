//! Builds `src/gb/video.c` into a differential-test oracle.
//!
//! The C original is compiled unmodified against the real mGBA headers, together with the real
//! scheduler from `src/core/timing.c`. `tests/support/oracle.c` supplies the machine around it: a
//! fake `struct GB` with the I/O page, model, CPU state and SGB controller registers, VRAM/OAM
//! storage, the IRQ/frame/hdma hooks, a logging `GBVideoRenderer` and the memory/cache/logging
//! symbols `video.c` references. The archive is linked into the integration tests only; the crate
//! itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = ["src/gb/video.c", "src/core/timing.c"];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .define("BUILD_STATIC", None)
        .define("HAVE_STRDUP", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("gb_video_oracle");
}
