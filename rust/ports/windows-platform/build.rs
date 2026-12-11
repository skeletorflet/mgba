//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//! `vfs-w32.c` is the Windows directory backend, and `src/util/memory.c` plus the platform
//! memory file supply the allocation helpers used by `VFileMap`.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");
    let src = root.join("src");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }

    // `vfs-w32.c` supplies `VDirOpen`, `VDirCreate` and the directory/file operations.
    // `vfs.c` maps `O_*` flags to `fopen` modes, and `vfs-file.c` supplies the file backend.
    // `memory.c` is the platform allocator used by `_vffMap`; `string.c`/`gbk-table.c` are
    // pulled in by `vfs.c`'s path helpers.
    let sources = [
        "src/platform/windows/vfs-w32.c",
        "src/platform/windows/memory.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-file.c",
        "src/util/string.c",
        "src/util/gbk-table.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(&src)
        .define("ENABLE_VFS", None)
        .define("ENABLE_DIRECTORIES", None)
        .define("ENABLE_VFS_FILE", None)
        .define("HAVE_STRDUP", None)
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.file(manifest.join("tests/support/oracle.c"));
    build.compile("windows_platform_oracle");

    // `vfs.c`'s path helpers call into shlwapi on Windows.
    println!("cargo:rustc-link-lib=shlwapi");
}
