//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/util/md5.c",
        "src/util/sha1.c",
        "src/util/memory.c",
        "src/util/ring-fifo.c",
        "src/util/circle-buffer.c",
        "src/util/audio-buffer.c",
        "src/util/string.c",
        "src/util/vector.c",
        "src/util/hash.c",
        "src/util/table.c",
        "src/util/vfs/vfs-mem.c",
        "src/util/vfs/vfs-fifo.c",
        "src/util/vfs/vfs-fd.c",
        "src/util/formatting.c",
        "src/util/configuration.c",
        "src/third-party/inih/ini.c",
        "src/core/timing.c",
        "src/util/gbk-table.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("ENABLE_VFS_FD", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("mgba_util_oracle");
}
