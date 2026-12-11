//! Builds the C oracle for the differential tests.
//!
//! `src/gba/core.c` is compiled unmodified against the real mGBA headers. The rest of the GBA
//! machine (`gba.c`, `arm.c`, the unit implementations) is supplied by
//! `tests/support/oracle.c`: the oracle is the seam the crate documents, and it records the
//! calls `core.c` makes into it. The hash, timing, patch and memory helpers are the real C
//! implementations (`src/util` and `src/core/timing.c`), so checksums and patch application are
//! compared against the original code.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let sources = [
        "src/gba/core.c",
        "src/core/timing.c",
        "src/util/crc32.c",
        "src/util/md5.c",
        "src/util/sha1.c",
        "src/util/memory.c",
        "src/util/patch.c",
        "src/util/patch-ips.c",
        "src/util/patch-ups.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .std("c11")
        .warnings(false)
        .define("BUILD_STATIC", None)
        .define("MINIMAL_CORE", "2")
        .define("ENABLE_VFS", None)
        .define("DISABLE_THREADING", None)
        // `gba-serialize` is a normal dependency and its build script links its own C oracle;
        // its test-only `mTiming*` stubs would otherwise collide with the real timing.c we link.
        // Prefix this crate's timing symbols so the real implementation wins.
        .define("mTimingScheduleAbsolute", "oracle_timing_schedule_absolute")
        .define("mTimingIsScheduled", "oracle_timing_is_scheduled")
        .define("mTimingCurrentTime", "oracle_timing_current_time")
        .define("mTimingGlobalTime", "oracle_timing_global_time")
        .define("mTimingNextEvent", "oracle_timing_next_event")
        // `core.c` must see the same symbol prefix as the oracle.
        .flag(format!(
            "/FI{}",
            manifest.join("tests/support/oracle_prefix.h").display()
        ))
        .file(manifest.join("tests/support/oracle.c"));
    for source in sources {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
        build.file(root.join(source));
    }
    build.compile("gba_core_oracle");
}
