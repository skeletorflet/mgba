//! Builds the C original into a test oracle.
//!
//! `src/gba/cart/ereader.c` is compiled unmodified against the real mGBA headers.
//! `tests/support/oracle.c` supplies the machine it reaches into: a fake `struct GBA`, the
//! allocator wrappers the dot buffer uses, the IRQ sink and the log function.
//! `tests/support/scan_oracle.c` includes the same translation unit to reach the private
//! `EReaderScan` structs; together they expose the scanner pipeline for differential tests.
//! `src/util/convolve.c` is compiled from the original so the anchor detector runs against the
//! real convolution, and fake FFmpeg headers satisfy the `USE_FFMPEG` include without the SDK.
//! The oracle is linked only into this crate's tests; the crate itself is safe Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    println!("cargo:rerun-if-changed=tests/support/scan_oracle.c");

    let mut build = cc::Build::new();
    build
        .include(manifest.join("tests/support/fake-ffmpeg"))
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .define("BUILD_STATIC", None)
        // Compile the host-side scanner half of `ereader.c` too. The fake FFmpeg headers only
        // satisfy `ffmpeg-common.h`; `scan_oracle.c` supplies `FFmpegScale` and the real
        // `src/util/convolve.c` supplies the convolution.
        .define("USE_FFMPEG", None)
        .warnings(false)
        .file(manifest.join("tests/support/oracle.c"))
        .file(manifest.join("tests/support/scan_oracle.c"))
        .file(root.join("src/util/convolve.c"));
    let source = root.join("src/gba/cart/ereader.c");
    println!("cargo:rerun-if-changed={}", source.display());
    build.compile("gba_ereader_oracle");
}
