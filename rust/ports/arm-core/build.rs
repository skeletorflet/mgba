//! Builds the C ARM core frame and its fake memory/CPU-component host into the test oracle.
//!
//! `src/arm/arm.c` is compiled unmodified against the real mGBA headers. `oracle.c` supplies the
//! memory callbacks, interrupt handler, component slots and the two instruction tables `arm.c`
//! refers to (a single logging stub per table is enough because the tests only drive the fetch,
//! condition and cycle paths). Those are emulator core responsibilities, not part of `arm.c`.
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/oracle.h");

    let source = root.join("src/arm/arm.c");
    println!("cargo:rerun-if-changed={}", source.display());

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        .file(source)
        // Build the MGBA_EXPORT declarations as static definitions; the oracle never links a
        // DLL.
        .define("BUILD_STATIC", None)
        .warnings(false);
    build.compile("arm_core_oracle");
}
