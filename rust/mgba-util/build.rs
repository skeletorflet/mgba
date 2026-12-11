//! Builds the C originals (`src/util/md5.c`, `src/util/sha1.c`) into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/util/md5.c").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/util/sha1.c").display()
    );

    cc::Build::new()
        .include(&include)
        .file(root.join("src/util/md5.c"))
        .file(root.join("src/util/sha1.c"))
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false)
        .compile("mgba_util_oracle");
}
