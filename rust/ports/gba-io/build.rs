//! Builds the C original into the test oracle.
//!
//! `src/gba/io.c` is compiled unmodified together with the unit files its arms call:
//! `timer.c`, `dma.c`, `video.c`, `audio.c` (and its PSG core `gb/audio.c`), `sio.c`, the
//! GBP driver and `savedata.c` (linked by DMA), plus the real timing, circle-buffer,
//! audio-buffer and hash utilities. The oracle supplies the emulator core seams (allocation,
//! `struct ARMCore`, flat memory blocks,
//! IRQ/HALT/STOP/DEBUG/waitstate callbacks, logging).
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gba/io.c",
        "src/gba/timer.c",
        "src/gba/dma.c",
        "src/gba/video.c",
        "src/gba/audio.c",
        "src/gba/sio.c",
        "src/gba/sio/gbp.c",
        "src/gba/savedata.c",
        "src/gb/audio.c",
        "src/core/timing.c",
        "src/util/audio-buffer.c",
        "src/util/circle-buffer.c",
        "src/util/hash.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        .define("BUILD_STATIC", None)
        // The GBA audio wrapper is the unit under test; the PSG's own timing event is not
        // compiled in a GBA-only build.
        .define("M_CORE_GBA", None)
        .warnings(false);
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("gba_io_oracle");
}
