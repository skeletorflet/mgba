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

    // `mInputMapInit` pulls in the table, configuration and memory VFS layers.
    let sources = [
        "src/gba/input.c",
        "src/core/input.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/configuration.c",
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
        .define("_CRT_SECURE_NO_WARNINGS", None)
        // `GBAInputInfo` is an exported data definition; without this MSVC sees `dllimport`.
        .define("BUILD_STATIC", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("gba_input_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // `vfs.c` resolves relative paths through shlwapi.
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
