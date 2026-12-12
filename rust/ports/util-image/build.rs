//! Builds the C originals and their PNG stack into a test oracle.
//!
//! `image.c`, `image/png-io.c` and `image/export.c` are compiled unmodified. PNG support links the
//! vendored libpng (`src/third-party/libpng`) and zlib (`src/third-party/zlib`), so the tests
//! compare the Rust port against real libpng output instead of descoping PNG. The oracle is
//! linked only into the integration tests; the crate itself is safe Rust.
//!
//! `image/font.c` is not part of the oracle: it is gated on `USE_FREETYPE`, and FreeType is not
//! part of this repository or the toolchain. The Rust font module is therefore checked with its
//! own tests, not differentially.

use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    // libpng is configured through pnglibconf.h, which its CMake build normally generates.
    let pnglibconf = root.join("src/third-party/libpng/scripts/pnglibconf.h.prebuilt");
    println!("cargo:rerun-if-changed={}", pnglibconf.display());
    std::fs::copy(pnglibconf, out.join("pnglibconf.h")).expect("copy pnglibconf.h");

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .include(root.join("src/third-party/libpng"))
        .include(root.join("src/third-party/zlib"))
        .include(&out)
        .define("USE_PNG", None)
        .define("ENABLE_VFS", None)
        .define("ENABLE_VFS_FILE", None)
        // `common.h` maps strdup to the CRT's `_strdup` on MSVC; defining one in string.c
        // collides with the import library, so let the CRT supply it.
        .define("HAVE_STRDUP", None)
        .warnings(false);

    let sources: &[&str] = &[
        // Units under test.
        "src/util/image.c",
        "src/util/image/png-io.c",
        "src/util/image/export.c",
        // Geometry, memory and the in-memory/file VFS used by the image API.
        "src/util/geometry.c",
        "src/util/memory.c",
        "src/util/vfs.c",
        "src/util/string.c",
        "src/util/gbk-table.c",
        "src/util/vfs/vfs-mem.c",
        "src/util/vfs/vfs-file.c",
        // zlib.
        "src/third-party/zlib/adler32.c",
        "src/third-party/zlib/compress.c",
        "src/third-party/zlib/crc32.c",
        "src/third-party/zlib/deflate.c",
        "src/third-party/zlib/infback.c",
        "src/third-party/zlib/inffast.c",
        "src/third-party/zlib/inflate.c",
        "src/third-party/zlib/inftrees.c",
        "src/third-party/zlib/trees.c",
        "src/third-party/zlib/uncompr.c",
        "src/third-party/zlib/zutil.c",
        // libpng.
        "src/third-party/libpng/png.c",
        "src/third-party/libpng/pngerror.c",
        "src/third-party/libpng/pngget.c",
        "src/third-party/libpng/pngmem.c",
        "src/third-party/libpng/pngpread.c",
        "src/third-party/libpng/pngread.c",
        "src/third-party/libpng/pngrio.c",
        "src/third-party/libpng/pngrtran.c",
        "src/third-party/libpng/pngrutil.c",
        "src/third-party/libpng/pngset.c",
        "src/third-party/libpng/pngtrans.c",
        "src/third-party/libpng/pngwio.c",
        "src/third-party/libpng/pngwrite.c",
        "src/third-party/libpng/pngwtran.c",
        "src/third-party/libpng/pngwutil.c",
    ];
    for source in sources {
        rerun_if_changed(&root, source);
        build.file(root.join(source));
    }
    build.file(manifest.join("tests/support/oracle.c"));
    build.compile("mgba_util_image_oracle");

    // vfs.c calls PathIsRelativeW on Windows.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=shlwapi");
    }
}

fn rerun_if_changed(root: &Path, source: &str) {
    println!("cargo:rerun-if-changed={}", root.join(source).display());
}
