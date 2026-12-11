//! Builds the C audio unit and its PSG core into the differential-test oracle.
//!
//! `src/gba/audio.c` and `src/gb/audio.c` are compiled unmodified against the real mGBA
//! headers. `tests/support/oracle.c` supplies the emulator-core pieces they reach through
//! `struct GBA`/`struct GB`: IO memory, the timing scheduler, DMA descriptors and the
//! FIFO-DMA request seam, sync/stream hooks, logging and interrupts. Timing, the audio ring
//! buffer and the circle buffer are compiled from the real mGBA implementations so the
//! scheduler and buffer semantics are the reference instead of a reimplementation.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    // audio.c plus its PSG core, with the real timing and audio-buffer machinery.
    let sources = [
        "src/gba/audio.c",
        "src/gb/audio.c",
        "src/core/timing.c",
        "src/util/audio-buffer.c",
        "src/util/circle-buffer.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        .define("BUILD_STATIC", None)
        // Only the GBA side is under test. Without M_CORE_GB the PSG's own timing event is
        // not compiled in, exactly as in a GBA-only build; `_updateFrame` still routes its
        // sampling through GBAAudioSample.
        .define("M_CORE_GBA", None)
        .warnings(false);
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("gba_audio_oracle");
}
