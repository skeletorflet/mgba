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

    // sfo.c hashes names with the hash table (hash.c, table.c), the hash table's
    // strdup comes from string.c (which references the GBK table), and the oracle
    // writes through VFileMemChunk from the VFS implementation.
    let sources = [
        "src/util/sfo.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/memory.c",
        "src/util/gbk-table.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-mem.c",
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
    build.compile("mgba_sfo_oracle");

    // vfs.c uses PathIsRelativeW on Windows.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
