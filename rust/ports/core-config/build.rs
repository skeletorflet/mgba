//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    // config.c is backed by the `Configuration` tables (and their INI reader) plus the
    // memory-backed `VFile` used to move configuration documents in and out of the oracle.
    let sources = [
        "src/core/config.c",
        "src/util/configuration.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/formatting.c",
        "src/util/memory.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-file.c",
        "src/util/vfs/vfs-mem.c",
        "src/third-party/inih/ini.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("ENABLE_VFS", None)
        .define("ENABLE_VFS_FILE", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .file(manifest.join("tests/support/oracle.c"));
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("core_config_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // config.c uses shlwapi (PathRemoveFileSpecW), shell32 (known folders) and ole32
        // (CoTaskMemFree); vfs.c's path helpers also use shlwapi.
        println!("cargo:rustc-link-lib=shlwapi");
        println!("cargo:rustc-link-lib=shell32");
        println!("cargo:rustc-link-lib=ole32");
    }
}
