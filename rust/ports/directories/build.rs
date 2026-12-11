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

    // `directories.c` needs the Windows `VDir` backend and the VFS path/file helpers.
    // `mCoreConfigDirectory` pulls in the configuration layer (and its INI parser and
    // hash table), which is what `mDirectorySetMapOptions` resolves relative paths against.
    let sources = [
        "src/core/directories.c",
        "src/core/config.c",
        "src/platform/windows/vfs-w32.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-file.c",
        "src/util/memory.c",
        "src/util/string.c",
        "src/util/gbk-table.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/configuration.c",
        "src/util/formatting.c",
        "src/third-party/inih/ini.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("ENABLE_VFS", None)
        .define("ENABLE_VFS_FILE", None)
        .define("ENABLE_DIRECTORIES", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .file(manifest.join("tests/support/oracle.c"));
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("directories_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // vfs.c / config.c use shlwapi; config.c uses the known-folder and COM allocators.
        println!("cargo:rustc-link-lib=shlwapi");
        println!("cargo:rustc-link-lib=shell32");
        println!("cargo:rustc-link-lib=ole32");
    }
}
