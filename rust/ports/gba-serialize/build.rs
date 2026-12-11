//! Builds the C original into a test oracle.
//!
//! `src/gba/serialize.c` is compiled unmodified against the real mGBA headers. The subsystem
//! serializers it calls (`GBAMemorySerialize`, `GBAIOSerialize`, ...) live in their own units and
//! are supplied by `tests/support/oracle.c` as deterministic slot writers, together with the
//! timing, logging and CPU memory-map seams the top-level save/load flow touches. The oracle is
//! linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = ["src/gba/serialize.c"];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        // Build the MGBA_EXPORT declarations as static definitions; the oracle never links a DLL.
        .define("BUILD_STATIC", None)
        .warnings(false);
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("gba_serialize_oracle");
}
