//! Builds the C originals into a test oracle and extracts the GBK table.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//! `elf-read.c` needs libelf, so it is compiled (and its differential tests enabled) only
//! when a libelf header and library can be found.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rustc-check-cfg=cfg(libelf)");

    generate_gbk_table(
        &root.join("src/util/gbk-table.c"),
        &out.join("gbk_table.rs"),
    );

    // `text-codec.c` parses TBL files with the hash table and reads them from a `VFile`;
    // the resampler sits on the audio and circle buffers. `string.c` supplies both the
    // hex parser used by the TBL loader and the UTF helpers, and owns the GBK table.
    let sources = [
        "src/util/audio-resampler.c",
        "src/util/audio-buffer.c",
        "src/util/circle-buffer.c",
        "src/util/convolve.c",
        "src/util/geometry.c",
        "src/util/interpolator.c",
        "src/util/memory.c",
        "src/util/text-codec.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/gbk-table.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-mem.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.file(manifest.join("tests/support/oracle.c"));

    if let Some(libelf) = find_libelf() {
        println!("cargo:rustc-cfg=libelf");
        println!("cargo:rerun-if-env-changed=LIBELF_INCLUDE_DIR");
        println!("cargo:rerun-if-env-changed=LIBELF_LIB_DIR");
        build.include(&libelf).define("USE_ELF", None);
        let path = root.join("src/util/elf-read.c");
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
        if let Some(lib) = std::env::var_os("LIBELF_LIB_DIR") {
            println!(
                "cargo:rustc-link-search=native={}",
                PathBuf::from(lib).display()
            );
        }
        println!("cargo:rustc-link-lib=elf");
    }

    build.compile("mgba_util_extra_oracle");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // `vfs.c` resolves relative paths through shlwapi.
        println!("cargo:rustc-link-lib=shlwapi");
    }
}

/// Looks for a libelf installation. Windows toolchains generally have none, which just
/// disables the ELF oracle.
fn find_libelf() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("LIBELF_INCLUDE_DIR") {
        let dir = PathBuf::from(dir);
        if dir.join("libelf.h").exists() {
            return Some(dir);
        }
    }
    let candidates = [
        "/usr/include",
        "/usr/local/include",
        "/opt/homebrew/include",
        "/opt/local/include",
    ];
    for candidate in candidates {
        let dir = Path::new(candidate);
        if dir.join("libelf.h").exists() {
            return Some(dir.to_path_buf());
        }
    }
    None
}

/// Extracts the numeric entries of `gbkUnicodeTable` into a Rust constant.
fn generate_gbk_table(source: &Path, destination: &Path) {
    println!("cargo:rerun-if-changed={}", source.display());
    let text = std::fs::read_to_string(source).expect("read gbk-table.c");
    let mut values = Vec::new();
    for token in text.split(|c: char| !c.is_ascii_hexdigit() && c != 'x' && c != 'X') {
        let value = token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
            .and_then(|hex| u16::from_str_radix(hex, 16).ok());
        if let Some(value) = value {
            values.push(value);
        }
    }
    let mut generated = String::new();
    writeln!(
        generated,
        "pub(crate) static GBK_UNICODE_TABLE: [u16; {}] = [",
        values.len()
    )
    .unwrap();
    for chunk in values.chunks(12) {
        generated.push_str("    ");
        for value in chunk {
            write!(generated, "0x{value:04X}, ").unwrap();
        }
        generated.push('\n');
    }
    generated.push_str("];\n");
    std::fs::write(destination, generated).expect("write gbk table");
}
