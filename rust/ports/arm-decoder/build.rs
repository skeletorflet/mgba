//! Builds the C decoder and its test oracle.
//!
//! `src/arm/decoder.c`, `decoder-arm.c` and `decoder-thumb.c` are compiled unmodified against
//! the real mGBA headers. `decoder.c` only compiles its disassembler under `ENABLE_DEBUGGERS`;
//! without that define it contributes `ARMResolveMemoryAccess` alone, which is what the port
//! covers. The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/oracle.h");

    let sources = [
        "src/arm/decoder.c",
        "src/arm/decoder-arm.c",
        "src/arm/decoder-thumb.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        .define("BUILD_STATIC", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("arm_decoder_oracle");
}
