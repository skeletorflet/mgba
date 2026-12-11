//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//! `ENABLE_VFS` is deliberately left undefined: the parts of `config.c` it guards pull in
//! Windows shell APIs that the patterns under test never reach.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    // log.c needs mCoreConfig and the table/threading/VFile machinery; config.c and
    // configuration.c bring in the config tables, and vfs-mem.c backs the oracle's
    // VFileMemChunk.
    let sources = [
        "src/core/log.c",
        "src/core/config.c",
        "src/util/configuration.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/gbk-table.c",
        "src/util/formatting.c",
        "src/util/memory.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-mem.c",
        "src/third-party/inih/ini.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("core_log_oracle");

    // vfs.c's path helpers call into shlwapi on Windows.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
