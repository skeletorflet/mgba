//! Builds the C original into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//! `library.c` is compiled under `USE_SQLITE3`, so the vendored SQLite amalgamation and the
//! No-Intro lookup used by the query path are built alongside it. Core detection, ROM metadata
//! extraction and checksums are supplied by `tests/support/oracle.c` through a fake `struct mCore`,
//! which is the same seam this port exposes as the [`library::RomProbe`] trait.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");
    let src = root.join("src");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let mut sources = vec![
        "src/core/library.c",
        "src/feature/sqlite3/no-intro.c",
        "src/third-party/sqlite3/sqlite3.c",
        "src/util/crc32.c",
        "src/util/md5.c",
        "src/util/sha1.c",
        "src/util/memory.c",
        "src/util/string.c",
        "src/util/vector.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-file.c",
        "src/util/vfs/vfs-mem.c",
    ];
    // The directory backend is platform specific in the C build too.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        sources.push("src/platform/windows/vfs-w32.c");
    } else {
        sources.push("src/util/vfs/vfs-dirent.c");
    }

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(&src)
        .include(src.join("third-party/sqlite3"))
        .define("BUILD_STATIC", None)
        .define("HAVE_STRDUP", None)
        .define("ENABLE_VFS", None)
        .define("ENABLE_DIRECTORIES", None)
        .define("ENABLE_VFS_FILE", None)
        .define("USE_SQLITE3", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("library_oracle");

    // vfs.c's Windows path helpers and the directory backend call into shlwapi.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
