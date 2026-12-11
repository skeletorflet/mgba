use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");

    println!("cargo:rerun-if-changed=src/shim.c");
    println!("cargo:rerun-if-changed=build.rs");

    cc::Build::new()
        .include(root.join("include"))
        .define("M_CORE_GBA", None)
        .define("M_CORE_GB", None)
        .define("ENABLE_VFS", None)
        .define("ENABLE_VFS_FD", None)
        .define("ENABLE_DIRECTORIES", None)
        .define("ENABLE_DEBUGGERS", None)
        .define("BUILD_STATIC", None)
        .define("HAVE_STRDUP", None)
        .define("HAVE_SETLOCALE", None)
        .file(manifest.join("src/shim.c"))
        .warnings(false)
        .compile("mgba_app_shim");

    let lib_dir = std::env::var("MGBA_LIB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("build-win/Release"));
    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=mgba");

    let hash_dir = root.join("rust/hash-rs/target/release");
    println!("cargo:rustc-link-search=native={}", hash_dir.display());
    println!("cargo:rustc-link-lib=static=hash_rs");

    let crc_dir = root.join("rust/crc32-rs/target/release");
    println!("cargo:rustc-link-search=native={}", crc_dir.display());
    println!("cargo:rustc-link-lib=static=crc32_rs");

    for lib in ["ws2_32", "shlwapi", "user32", "advapi32", "shell32", "ole32"] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
