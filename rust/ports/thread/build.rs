//! Builds the C original into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//! `thread.c` is compiled with the real platform threading primitives, so the oracle's
//! mutexes and condition variables behave exactly like the ones mGBA uses.
//!
//! Only the emulator-core boundary is stubbed. `struct mCore` is laid out by the real
//! headers, but the oracle drives a fake core instead of a GBA/GB core: reset, run-loop,
//! core callbacks and the audio buffer all come from `tests/support/oracle.c`. The rewind
//! rewind and logging entry points are stubbed there too, because the port's tests do not
//! enable rewind and only use the thread logger's fatal path, which is handled before
//! delegation. `sync.c` is compiled for real so a fake core can park a producer in
//! `mCoreSyncPostFrame` and exercise the pause path's condition-variable wakeups.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    for header in [
        "include/mgba/core/thread.h",
        "include/mgba/core/core.h",
        "include/mgba/core/config.h",
        "include/mgba/core/interface.h",
        "include/mgba/core/log.h",
        "include/mgba/core/rewind.h",
        "include/mgba/core/sync.h",
        "include/mgba-util/threading.h",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(header).display());
    }
    for source in [
        "src/core/thread.c",
        "src/core/sync.c",
        "src/util/audio-buffer.c",
        "src/util/circle-buffer.c",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
    }

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .file(root.join("src/core/thread.c"))
        .file(root.join("src/core/sync.c"))
        .file(root.join("src/util/audio-buffer.c"))
        .file(root.join("src/util/circle-buffer.c"))
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    build.compile("mgba_thread_oracle");
}
