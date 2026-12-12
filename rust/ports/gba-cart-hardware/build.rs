//! Builds the C originals into a test oracle.
//!
//! `src/gba/cart/{gpio,matrix,unlicensed,vfame}.c` are compiled unmodified against the real
//! mGBA headers. `tests/support/oracle.c` supplies the machine they reach into: a fake `struct
//! GBA`, an in-memory `struct VFile`, the timing scheduler and the log functions. The oracle is
//! linked only into this crate's tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gba/cart/gpio.c",
        "src/gba/cart/matrix.c",
        "src/gba/cart/unlicensed.c",
        "src/gba/cart/vfame.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .define("BUILD_STATIC", None)
        .warnings(false)
        .file(manifest.join("tests/support/oracle.c"));
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("gba_cart_hardware_oracle");
}
