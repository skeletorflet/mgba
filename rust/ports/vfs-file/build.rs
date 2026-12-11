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

    // vfs-file.c needs the memory mapping helpers; vfs.c supplies VFileReadline and the
    // path utilities, which in turn need the string helpers and the GBK table.
    let sources = [
        "src/util/vfs/vfs-file.c",
        "src/util/vfs.c",
        "src/util/memory.c",
        "src/util/string.c",
        "src/util/gbk-table.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("ENABLE_VFS_FILE", None)
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.file(manifest.join("tests/support/oracle.c"));
    build.compile("vfs_file_oracle");

    // vfs.c's path helpers call into shlwapi on Windows.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
