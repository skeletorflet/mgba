//! Builds the C original into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//!
//! `sharkport.c` formats its export timestamp with `time()`/`localtime()` and `strftime()`.
//! Both libc calls are redirected to deterministic stubs (declared by the oracle) so the
//! re-serialized bytes can be compared exactly. The redirection lives in
//! `tests/support/sharkport_time.c`, which includes the unmodified original after the system
//! headers are already processed; build.rs tracks both files.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/sharkport_time.c");

    let source = "src/gba/sharkport.c";
    println!("cargo:rerun-if-changed={}", root.join(source).display());

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .file(manifest.join("tests/support/oracle.c"))
        .file(manifest.join("tests/support/sharkport_time.c"))
        .std("c11")
        .warnings(false);
    build.compile("gba_sharkport_oracle");
}
