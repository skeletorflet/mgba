//! Builds the C original into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust. The C
//! file is compiled without the vendored SQLite amalgamation: its `sqlite3_*` references resolve
//! against the same bundled SQLite that `rusqlite` links, so both sides exercise one SQLite
//! implementation and there is no second copy in the test binary.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        root.join("src/feature/sqlite3/no-intro.c"),
        root.join("src/util/string.c"),
        root.join("src/util/gbk-table.c"),
    ];
    for source in &sources {
        println!("cargo:rerun-if-changed={}", source.display());
    }

    let mut build = cc::Build::new();
    build
        .include(root.join("include"))
        .include(root.join("src"))
        .include(root.join("src/third-party/sqlite3"));
    for source in sources {
        build.file(source);
    }
    build
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false)
        .compile("no_intro_oracle");
}
