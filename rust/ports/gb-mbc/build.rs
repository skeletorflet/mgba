//! Builds the C originals into a differential-test oracle.
//!
//! `src/gb/mbc.c` and the mapper translation units under `src/gb/mbc/` are compiled
//! unmodified against the real mGBA headers. `tests/support/oracle.c` supplies the machine
//! around them: a fake `struct GB`, in-memory ROM/SRAM, an RTC/rumble/rotation/camera source,
//! save-file shims and the handful of helpers the mapper code calls into. The resulting archive
//! is linked into the integration tests only; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gb/mbc.c",
        "src/gb/mbc/mbc.c",
        "src/gb/mbc/licensed.c",
        "src/gb/mbc/huc-3.c",
        "src/gb/mbc/tama5.c",
        "src/gb/mbc/pocket-cam.c",
        "src/gb/mbc/unlicensed.c",
        "src/util/crc32.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .define("BUILD_STATIC", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("gb_mbc_oracle");
}
