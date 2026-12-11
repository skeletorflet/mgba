//! Builds the C oracle for the differential tests.
//!
//! `src/gb/gb.c` is compiled unmodified together with every GB unit and the real SM83 core,
//! scheduler, circle/audio buffers and CRC helper. `tests/support/oracle.c` supplies the
//! machine around them: a memory `VFile`, a no-op renderer, the core callback vector, the
//! sync/audio seams, the cheat set stubs and the allocator. The archive is linked into the
//! integration tests only; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gb/gb.c",
        "src/gb/memory.c",
        "src/gb/mbc.c",
        "src/gb/mbc/mbc.c",
        "src/gb/mbc/licensed.c",
        "src/gb/mbc/huc-3.c",
        "src/gb/mbc/pocket-cam.c",
        "src/gb/mbc/tama5.c",
        "src/gb/mbc/unlicensed.c",
        "src/gb/io.c",
        "src/gb/audio.c",
        "src/gb/timer.c",
        "src/gb/video.c",
        "src/gb/sio.c",
        "src/gb/input.c",
        "src/sm83/sm83.c",
        "src/sm83/isa-sm83.c",
        "src/sm83/decoder.c",
        "src/core/timing.c",
        "src/util/crc32.c",
        "src/util/audio-buffer.c",
        "src/util/circle-buffer.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .define("BUILD_STATIC", None)
        .define("HAVE_STRDUP", None)
        .define("M_CORE_GB", None)
        .define("strcasecmp", "_stricmp")
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("gb_machine_oracle");

    // `gb-mbc` is a normal dependency; its build script links its own C oracle, whose helper
    // definitions overlap this machine's oracle. The machine oracle comes first on the link
    // line, so let MSVC keep it for the shared symbols.
    println!("cargo:rustc-link-arg-tests=/FORCE:MULTIPLE");
}
