//! Builds the C originals into a differential-test oracle.
//!
//! `src/gb/audio.c` and the audio half of `src/gb/io.c` are compiled unmodified against the
//! real mGBA headers, together with the real timing scheduler, audio buffer and circle buffer.
//! `tests/support/oracle.c` supplies the machine around them: a `struct GB` with working IO
//! memory and audio wiring, no-op video/timer/serial stubs, and a recording stream/sync sink.
//! The resulting archive is linked into the integration tests only; the crate itself is safe
//! Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gb/audio.c",
        "src/gb/io.c",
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
    build.compile("gb_audio_oracle");
}
