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

    // patch-ups.c reads through mCircleBuffer and both patch-ups.c and patch.c validate
    // checksums with the CRC-32 helper, so link those units alongside the patch parsers.
    let sources = [
        "src/util/patch.c",
        "src/util/patch-ips.c",
        "src/util/patch-ups.c",
        "src/util/crc32.c",
        "src/util/circle-buffer.c",
        "src/util/memory.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.file(manifest.join("tests/support/oracle.c"));
    build.compile("mgba_patch_oracle");
}
