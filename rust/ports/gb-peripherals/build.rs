//! Builds the C originals into a differential-test oracle.
//!
//! `src/gb/input.c`, `src/gb/sio.c`, `src/gb/timer.c` and `src/gb/cheats.c` are compiled
//! unmodified against the real mGBA headers. `tests/support/oracle.c` supplies the machine
//! around them: a fake `struct GB`, the timing scheduler from `src/core/timing.c`, the cheat
//! device from `src/core/cheats.c`, the string helpers the parsers use, and a logging SIO
//! driver. The resulting archive is linked into the integration tests only; the crate itself is
//! safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gb/input.c",
        "src/gb/sio.c",
        "src/gb/timer.c",
        "src/gb/cheats.c",
        "src/core/timing.c",
        "src/core/cheats.c",
        "src/util/string.c",
        "src/util/table.c",
    ];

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
    build.compile("gb_peripherals_oracle");
}
