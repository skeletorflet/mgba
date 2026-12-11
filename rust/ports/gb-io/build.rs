//! Builds the C originals into the differential-test oracle.
//!
//! `src/gb/io.c` is compiled unmodified together with the units its register arms call:
//! `audio.c`, `timer.c` and `video.c`, plus the real scheduler (`src/core/timing.c`) and the
//! circle/audio buffers the PSG needs. `tests/support/oracle.c` supplies the machine around
//! them: a fake `struct GB`/`SM83Core` with the I/O page, key source, SGB controller state, a
//! logging renderer, the IRQ/frame/sync hooks, the cache/memory allocation seams and the
//! serial and memory-entry stubs that belong to units outside this port.
//!
//! The archive is linked into the integration tests only; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gb/io.c",
        "src/gb/audio.c",
        "src/gb/timer.c",
        "src/gb/video.c",
        "src/core/timing.c",
        "src/util/audio-buffer.c",
        "src/util/circle-buffer.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .define("BUILD_STATIC", None)
        .define("HAVE_STRDUP", None)
        .define("M_CORE_GB", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("gb_io_oracle");
}
