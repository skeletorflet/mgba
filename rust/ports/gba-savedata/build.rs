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

    let source = "src/gba/savedata.c";
    println!("cargo:rerun-if-changed={}", root.join(source).display());

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .file(manifest.join("tests/support/oracle.c"))
        .file(root.join(source))
        .std("c11")
        .warnings(false);
    build.compile("gba_savedata_oracle");
}
