//! Builds the C renderer into a test oracle.
//!
//! `src/gba/renderers/{common,software-bg,software-mode0,software-obj,video-software}.c`
//! are compiled unmodified. `tests/support/oracle.c` supplies the pieces of the machine the
//! renderer touches but does not own: the `struct GBAVideoRenderer` memory pointers (VRAM,
//! palette, OAM), the object size table defined in `src/gba/video.c`, the cache-set hooks
//! (`renderer->cache` stays `NULL`, so they are never called) and the log/memory helpers.
//! Those are host responsibilities, not renderer logic. The oracle is linked only into the
//! integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gba/renderers/common.c",
        "src/gba/renderers/software-bg.c",
        "src/gba/renderers/software-mode0.c",
        "src/gba/renderers/software-obj.c",
        "src/gba/renderers/video-software.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        .define("BUILD_STATIC", None)
        .warnings(false);
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("gba_software_renderer_oracle");
}
