//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//!
//! `proxy-backend.c` and `thread-proxy.c` are compiled unmodified. They need the real
//! `RingFIFO` (`src/util/ring-fifo.c`) and its allocator (`src/util/memory.c`), plus the
//! platform threading primitives; on Windows those are the inline `CRITICAL_SECTION` /
//! `CONDITION_VARIABLE` helpers in `include/mgba-util/platform/windows/threading.h`, not a
//! `.c` file.
//!
//! `thread-proxy.c` calls two `mVideoLogger` entry points and the log categories:
//! - `mVideoLoggerRendererCreate`/`mVideoLoggerRendererRun` are the playback half of
//!   `video-logger.c`, which is a separate unit (and a separate port). `tests/support/oracle.c`
//!   supplies the same `parsePacket` dispatch used with no attached log channel; the thread
//!   proxy only relies on `readData`/`parsePacket`, so the queue handoff under test is the
//!   real one.
//! - `_mLOG_CAT_VIDEO`/`_mLOG_CAT_GBA_VIDEO` and `mLog` are stubbed so diagnostics do not
//!   print and the categories stay disabled.
//!
//! `tests/support/oracle.c` also exports the driver used by the differential tests: a
//! recording `struct VideoBackend`, a runner thread for the command proxy, and a recording
//! logger sink plus accessors for the thread proxy's state and traces.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/feature/proxy-backend.c",
        "src/feature/thread-proxy.c",
        "src/util/ring-fifo.c",
        "src/util/memory.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("BUILD_STATIC", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .file(manifest.join("tests/support/oracle.c"));
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("mgba_feature_proxy_oracle");
}
