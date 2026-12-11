//! Builds the C instruction-set tables and the differential-test oracle.
//!
//! `src/arm/isa-arm.c` and `src/arm/isa-thumb.c` are compiled unmodified against the real mGBA
//! headers and emit the two dispatch tables (`_armTable`, `_thumbTable`). `tests/support/oracle.c`
//! supplies the memory callback table, coprocessor slots, interrupt handlers, `ARMSetPrivilegeMode`
//! and the one-instruction step loop `arm.c` would otherwise provide. The oracle is linked into the
//! integration tests only; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/oracle.h");

    let sources = [
        "src/arm/isa-arm.c",
        "src/arm/isa-thumb.c",
        "include/mgba/internal/arm/emitter-arm.h",
        "include/mgba/internal/arm/emitter-thumb.h",
        "include/mgba/internal/arm/isa-inlines.h",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        // Build the MGBA_EXPORT declarations as static definitions; the oracle never links a
        // DLL.
        .define("BUILD_STATIC", None)
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        if source.ends_with(".c") {
            build.file(path);
        }
    }
    build.compile("arm_isa_oracle");
}
