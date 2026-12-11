//! Builds the C original into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = ["src/gba/sio.c", "src/core/timing.c"];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("BUILD_STATIC", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("gba_sio_oracle");
}
