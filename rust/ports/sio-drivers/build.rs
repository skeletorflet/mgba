//! Builds the five C drivers plus the real GBA/GB serial units into a test oracle.
//!
//! The drivers are compiled unmodified. `tests/support/oracle.c` supplies the machines,
//! scheduler glue, Joybus reply path and the small set of external symbols the units and
//! drivers call (`GBARaiseIRQ`, `GBAInterrupt`, `GBInterrupt`, `GBUpdateIRQs`, logging and the
//! I/O register name table). `src/gba/sio.c` and `src/gb/sio.c` are the real units, so driver
//! callbacks run through exactly the same register paths as in mGBA.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gba/sio.c",
        "src/gba/sio/lockstep.c",
        "src/gba/sio/dolphin.c",
        "src/gba/sio/gbp.c",
        "src/gb/sio.c",
        "src/gb/sio/lockstep.c",
        "src/gb/sio/printer.c",
        "src/core/timing.c",
        "src/util/hash.c",
        "src/util/table.c",
        "src/util/string.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .define("BUILD_STATIC", None)
        .define("DISABLE_THREADING", None)
        .define("HAVE_STRDUP", None)
        .warnings(false)
        .file(manifest.join("tests/support/oracle.c"));
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("sio_drivers_oracle");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=ws2_32");
    }
}
