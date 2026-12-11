//! Builds the C renderer into a test oracle.
//!
//! `src/gb/renderers/software.c` is compiled unmodified. `tests/support/oracle.c` supplies the
//! pieces of the machine it touches but does not own: the byte buffers reached through
//! `struct GBVideoRenderer` (VRAM, OAM, the four SGB RAMs), the `mCacheSet` forwarding hook (the
//! oracle leaves `renderer->cache` `NULL`, so it is never called) and `mappedMemoryFree`.
//!
//! `src/gb/renderers/cache-set.c` is *not* compiled into the oracle: it configures the map cache
//! for accelerated renderers, which the software path never consults. The ported cache-set lives
//! in `src/cache.rs` and is checked structurally against `src/gb/renderers/cache-set.c`.
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let source = "src/gb/renderers/software.c";
    println!("cargo:rerun-if-changed={}", root.join(source).display());

    cc::Build::new()
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .file(manifest.join("tests/support/oracle.c"))
        .file(root.join(source))
        .define("BUILD_STATIC", None)
        // The `cache-set` port also links a C oracle that defines `mappedMemoryFree`; rename the
        // software renderer's stub so the two objects do not collide.
        .define("mappedMemoryFree", "gb_oracle_mappedMemoryFree")
        .warnings(false)
        .compile("gb_software_renderer_oracle");
}
