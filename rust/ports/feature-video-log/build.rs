//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//!
//! `video-logger.c` is compiled with `USE_ZLIB` so its compressed paths are real. The zlib
//! sources are *not* compiled here: the test binary already links `libz-sys` through this
//! crate's `flate2` dependency, so the C oracle and the Rust port call the same zlib
//! implementation and compressed output can be compared byte for byte.
//!
//! `M_CORE_GBA` and `M_CORE_GB` are defined so `video-logger.c` builds its descriptor table.
//! The core factories themselves are supplied by `tests/support/oracle.c`, together with the
//! savestate entry points the logger calls and a stub for `mLogGenerateCategory`, which
//! `video-backend.c`'s category constructor references.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");
    let zlib = root.join("src/third-party/zlib");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        // The units under test.
        "src/feature/video-logger.c",
        "src/feature/video-backend.c",
        // The utility code they call through their real implementations.
        "src/util/circle-buffer.c",
        "src/util/memory.c",
        "src/util/geometry.c",
        "src/util/vfs/vfs-mem.c",
        "src/util/vfs/vfs-fifo.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .include(&zlib)
        .define("USE_ZLIB", None)
        .define("M_CORE_GBA", None)
        .define("M_CORE_GB", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("mgba_video_log_oracle");
}
