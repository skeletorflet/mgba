//! Links the vendored SDL2 development kit and puts `SDL2.dll` next to the binaries.
//!
//! `sdl2-sys` emits `-l SDL2` but does not look at `SDL2_DIR`; the import library only resolves
//! when its directory is on the native link search path. The DLL is found at run time because
//! Windows looks next to the executable first, so it is copied into the profile directory and
//! into `deps/` (where test binaries live).

use std::path::{Path, PathBuf};

/// `<vendored SDL2>/lib/x64` — the MSVC x64 development kit shipped with the repository.
fn sdl_root(manifest: &Path) -> PathBuf {
    manifest.join("../vendor/sdl2/SDL2-2.32.10")
}

/// `target/<profile>` from the build script's `OUT_DIR` (`target/<profile>/build/<pkg>/out`).
fn profile_dir(out_dir: &Path) -> PathBuf {
    let mut directory = out_dir;
    while directory.file_name().is_some_and(|name| name != "build") {
        directory = directory
            .parent()
            .expect("OUT_DIR is inside target/<profile>/build/<pkg>/out");
    }
    directory
        .parent()
        .expect("OUT_DIR is inside target/<profile>/build/<pkg>/out")
        .to_path_buf()
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = sdl_root(&manifest);
    let lib = root.join("lib/x64");
    let dll = lib.join("SDL2.dll");
    assert!(
        dll.is_file(),
        "SDL2 development kit not found at {}; unpack SDL2-2.32.10 under rust/vendor/sdl2",
        root.display()
    );

    println!("cargo:rustc-link-search=native={}", lib.display());
    println!("cargo:rerun-if-changed={}", dll.display());
    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let profile = profile_dir(&out_dir);
    for directory in [profile.clone(), profile.join("deps")] {
        std::fs::create_dir_all(&directory).expect("create target directory");
        let target = directory.join("SDL2.dll");
        if std::fs::read(&target).ok() != std::fs::read(&dll).ok() {
            std::fs::copy(&dll, &target).unwrap_or_else(|error| {
                panic!("cannot copy SDL2.dll to {}: {error}", target.display())
            });
        }
    }
}
