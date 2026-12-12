//! Builds `src/platform/sdl/sdl-events.c` into a test oracle.
//!
//! SDL is replaced by `tests/support/fake-sdl/SDL.h`; the oracle only links the input map, the
//! configuration layer and the event handlers, so none of the device code runs. This crate is a
//! dev-dependency, so mgba-pure never compiles the C file.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let support = manifest.join("../support");
    let root = manifest.join("../../../../..");
    let include = root.join("include");
    let fake_sdl = support.join("fake-sdl");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", support.join("oracle.c").display());
    println!("cargo:rerun-if-changed={}", fake_sdl.join("SDL.h").display());
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/platform/sdl/sdl-events.c").display()
    );

    let sources = [
        "src/platform/sdl/sdl-events.c",
        "src/core/input.c",
        "src/gba/input.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/configuration.c",
        "src/util/formatting.c",
        "src/util/memory.c",
        "src/util/circle-buffer.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-mem.c",
        "src/third-party/inih/ini.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&fake_sdl)
        .include(&include)
        .include(root.join("src"))
        .include(root.join("src/platform/sdl"))
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .define("ENABLE_DEBUGGERS", None)
        .define("USE_PNG", None)
        .define("BUILD_STATIC", None)
        .file(support.join("oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("frontend_input_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // `vfs.c` resolves relative paths through shlwapi.
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
