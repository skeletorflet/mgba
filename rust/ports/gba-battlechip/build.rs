//! Builds the C original into a test oracle.
//!
//! `src/gba/extra/battlechip.c` is compiled unmodified against the real mGBA headers.
//! `tests/support/oracle.c` supplies the fake machine it reaches into (`struct GBA` with an SIO
//! page) and the two logging symbols the file references. The oracle is linked only into this
//! crate's tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let source = root.join("src/gba/extra/battlechip.c");
    println!("cargo:rerun-if-changed={}", source.display());

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("BUILD_STATIC", None)
        .warnings(false)
        .file(manifest.join("tests/support/oracle.c"))
        .file(source);
    build.compile("gba_battlechip_oracle");
}
