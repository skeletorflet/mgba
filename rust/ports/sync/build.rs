//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//!
//! `sync.c` is compiled with the real platform threading primitives, so the oracle's mutexes
//! and condition variables behave exactly like the ones mGBA uses. It needs the audio buffer
//! whose availability drives `mCoreSyncProduceAudio`, so `audio-buffer.c` and its circle
//! buffer are compiled alongside it.
//!
//! `lockstep.c` is compiled separately with `DISABLE_THREADING`. The only part of the file
//! that guard removes is `mLockstepThreadUser`, whose sleep/wake callbacks call into
//! `mCoreThreadWaitFromThread`/`mCoreThreadStopWaiting` from `thread.c`. The core thread is a
//! separate unit (and a separate Rust port); pulling it in here would drag the whole core
//! scheduler into the oracle. The plain `mLockstep` state and the `mLockstepUser` callback
//! contract, which is what this crate ports, are identical either way. `defines` apply to a
//! whole `cc::Build`, which is why the two units get their own archives; the oracle lives in
//! the sync archive so its references to lockstep symbols resolve against the second one.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    for header in [
        "include/mgba/core/sync.h",
        "include/mgba/core/lockstep.h",
        "include/mgba/core/config.h",
        "include/mgba-util/audio-buffer.h",
        "include/mgba-util/circle-buffer.h",
        "include/mgba-util/threading.h",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(header).display());
    }

    // sync.c plus its audio-buffer dependencies and the oracle entry points.
    let mut sync = cc::Build::new();
    sync.include(&include)
        .include(root.join("src"))
        .file(root.join("src/core/sync.c"))
        .file(root.join("src/util/audio-buffer.c"))
        .file(root.join("src/util/circle-buffer.c"))
        .file(manifest.join("tests/support/oracle.c"))
        .warnings(false);
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/core/sync.c").display()
    );
    for source in ["src/util/audio-buffer.c", "src/util/circle-buffer.c"] {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
    }
    sync.compile("mgba_sync_oracle");

    // mLockstep state and its callback contract, without the core-thread adapter.
    let mut lockstep = cc::Build::new();
    lockstep
        .include(&include)
        .include(root.join("src"))
        .define("DISABLE_THREADING", None)
        .file(root.join("src/core/lockstep.c"))
        .warnings(false);
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/core/lockstep.c").display()
    );
    lockstep.compile("mgba_lockstep_oracle");
}
