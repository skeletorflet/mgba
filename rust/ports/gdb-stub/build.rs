//! Builds the C debugger core and GDB stub into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is
//! safe Rust. The unmodified C sources are compiled against reduced ARM
//! headers under `tests/support/shadow` so the stub's ARM-core access is
//! redirected to the fake core in `tests/support/oracle.c`.

use std::path::PathBuf;

/// A snapshot of the C sources under test.
const SOURCES: &[&str] = &["src/debugger/debugger.c", "src/debugger/gdb-stub.c"];

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");
    let shadow = manifest.join("tests/support/shadow");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let mut build = cc::Build::new();
    build
        // The reduced headers must win over the real ARM/GBA ones.
        .include(&shadow)
        .include(&include)
        .include(root.join("src"))
        // Enables the debugger hooks on mCore and the GDB case in
        // mDebuggerCreateModule; the stub itself is always compiled.
        .define("ENABLE_DEBUGGERS", None)
        .define("ENABLE_GDB_STUB", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .file(manifest.join("tests/support/oracle.c"));

    for source in SOURCES {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }

    // The shadow headers are part of what the oracle compiles against.
    for header in [
        "mgba/internal/arm/arm.h",
        "mgba/internal/arm/isa-inlines.h",
        "mgba/internal/arm/debugger/debugger.h",
        "mgba/internal/gba/memory.h",
    ] {
        println!("cargo:rerun-if-changed={}", shadow.join(header).display());
    }

    build.compile("gdb_stub_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // Winsock, used by mgba-util/socket.h.
        println!("cargo:rustc-link-lib=ws2_32");
    }
}
