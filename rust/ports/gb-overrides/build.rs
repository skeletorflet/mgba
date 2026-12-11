//! Builds the C override database and the util pieces it sits on into the test oracle.
//!
//! `src/gb/overrides.c` and the configuration stack (`configuration.c`, `table.c`, `hash.c`,
//! `string.c`, the VFS core and its memory backend, plus inih and CRC32) are compiled unmodified
//! against the real mGBA headers. `oracle.c` supplies the GB core side effects `overrides.c`
//! calls into (model name conversion, MBC (re)initialization, palette writes and the renderer
//! reinit) over the real `struct GB`, and the small FFI surface the differential tests drive.
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gb/overrides.c",
        "src/util/configuration.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-mem.c",
        "src/util/memory.c",
        "src/util/formatting.c",
        "src/util/crc32.c",
        "src/util/gbk-table.c",
        "src/third-party/inih/ini.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .file(manifest.join("tests/support/oracle.c"))
        .define("BUILD_STATIC", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false);
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    #[cfg(windows)]
    println!("cargo:rustc-link-lib=shlwapi");

    build.compile("gb_overrides_oracle");
}
