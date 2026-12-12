//! Locates the vendored, dynamically linked FFmpeg SDK.
//!
//! `FFMPEG_DIR` is supplied by `.cargo/config.toml` (resolved relative to this crate).
//! `ffmpeg-sys-next` uses the same variable for its headers and import libraries; this
//! script makes the dynamic link search explicit and fails early with a readable error
//! when the SDK is missing.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");

    let dir = std::env::var_os("FFMPEG_DIR")
        .map(PathBuf::from)
        .expect("FFMPEG_DIR must point at the vendored shared FFmpeg SDK");
    let include = dir.join("include");
    let lib = dir.join("lib");
    if !include.is_dir() || !lib.is_dir() {
        panic!(
            "FFMPEG_DIR ({}) must contain include/ and lib/; run cargo from the crate \
             directory so .cargo/config.toml can resolve ../../vendor/ffmpeg",
            dir.display()
        );
    }
    println!("cargo:rustc-link-search=native={}", lib.display());
}
