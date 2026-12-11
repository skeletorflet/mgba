//! Builds the C original into a differential-test oracle.
//!
//! `src/sm83/decoder.c` is compiled unmodified against the real mGBA headers. It calls
//! `strlcpy` from `src/util/string.c`, so that translation unit is compiled too.
//! `tests/support/oracle.c` exposes the C decoder's stateful API to the tests. The oracle is
//! linked into the integration tests only; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/oracle.h");

    let sources = [
        "src/sm83/decoder.c",
        "include/mgba/internal/sm83/decoder.h",
        "include/mgba/internal/sm83/emitter-sm83.h",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        .define("BUILD_STATIC", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        if source.ends_with(".c") {
            build.file(path);
        }
    }
    build.compile("sm83_decoder_oracle");
}
