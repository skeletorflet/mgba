//! Builds the C original into a differential-test oracle.
//!
//! `src/sm83/sm83.c` and `src/sm83/isa-sm83.c` are compiled unmodified against the real mGBA
//! headers. `tests/support/oracle.c` supplies the fake memory callbacks and interrupt handler
//! tables, plus the one-instruction driver the integration tests compare tick for tick. The
//! oracle is linked into the integration tests only; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/oracle.h");

    let sources = [
        "src/sm83/sm83.c",
        "src/sm83/isa-sm83.c",
        "include/mgba/internal/sm83/sm83.h",
        "include/mgba/internal/sm83/isa-sm83.h",
        "include/mgba/internal/sm83/emitter-sm83.h",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        .define("BUILD_STATIC", None)
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        if source.ends_with(".c") {
            build.file(path);
        }
    }
    build.compile("sm83_oracle");
}
