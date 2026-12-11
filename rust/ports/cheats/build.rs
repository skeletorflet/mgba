//! Builds the C original into a test oracle and generates the GBK table.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    generate_gbk_table(
        &root.join("src/util/gbk-table.c"),
        &out.join("gbk_table.rs"),
    );

    // The core cheat device plus the GBA and GB format parsers. `mCoreGetMemoryBlockInfo`,
    // logging and GBA breakpoints are stubbed by the oracle so no emulator core is needed.
    let sources = [
        "src/core/cheats.c",
        "src/gb/cheats.c",
        "src/gba/cheats.c",
        "src/gba/cheats/gameshark.c",
        "src/gba/cheats/codebreaker.c",
        "src/gba/cheats/parv3.c",
        "src/util/table.c",
        "src/util/vector.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/gbk-table.c",
        "src/util/configuration.c",
        "src/util/formatting.c",
        "src/util/memory.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-mem.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("mgba_cheats_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // `vfs.c` resolves relative paths through shlwapi.
        println!("cargo:rustc-link-lib=shlwapi");
    }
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
