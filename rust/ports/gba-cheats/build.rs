//! Builds the C original into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//! The core cheat device is compiled too because the GBA unit is built on top of it, but the
//! tests only exercise the GBA surface. Breakpoints, logging and the core memory-block lookup
//! are stubbed by `tests/support/oracle.c`, so no emulator core is linked.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/cheats_device.c");
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/core/cheats.c").display()
    );

    let sources = [
        "src/gba/cheats.c",
        "src/gba/cheats/gameshark.c",
        "src/gba/cheats/codebreaker.c",
        "src/gba/cheats/parv3.c",
        "src/util/table.c",
        "src/util/vector.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/gbk-table.c",
        "src/util/configuration.c",
        "src/util/formatting.c",
        "src/util/memory.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-mem.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .file(manifest.join("tests/support/oracle.c"))
        .file(manifest.join("tests/support/cheats_device.c"))
        .std("c11")
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("gba_cheats_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // `vfs.c` resolves relative paths through shlwapi.
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
