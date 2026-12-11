//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is
//! safe Rust. The four debugger files are compiled against the real mGBA
//! headers, with core/debugger hooks supplied by `tests/support/oracle.c`.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/debugger/parser.c",
        "src/debugger/symbols.c",
        "src/debugger/stack-trace.c",
        "src/debugger/access-logger.c",
        "src/util/string.c",
        "src/util/vector.c",
        "src/util/gbk-table.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/memory.c",
        "src/util/vfs/vfs-mem.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .flag_if_supported("/std:c11")
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("mgba_debugger_tools_oracle");
}
