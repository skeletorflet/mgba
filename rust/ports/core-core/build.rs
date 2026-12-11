//! Builds the C original into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//!
//! `core.c` is compiled with both `M_CORE_GBA` and `M_CORE_GB`, so the dispatch table is the
//! real two-entry one. The GBA/GB cores themselves are not linked: `oracle.c` supplies
//! `GBAIsROM`, `GBACoreCreate`, `GBIsROM` and `GBCoreCreate`, which are the only symbols the
//! filter table needs. `MINIMAL_CORE` drops the video-logger fallback (the logger is not part of
//! this port), and `ENABLE_VFS`/`ENABLE_VFS_FILE` enable the file-backed helpers without the
//! directory set (`ENABLE_DIRECTORIES` is undefined, as is `USE_PNG`).

use std::fs;
use std::path::{Path, PathBuf};

/// Reads the project name and version configured by `version.cmake`.
///
/// `version.c` is a CMake-configured file, so the oracle gets a configured copy with the same
/// values the Rust constants use. Only the simple `set(NAME value)` lines are needed; the
/// version string is the no-git fallback CMake uses when no branch is available.
fn project_metadata(root: &Path) -> (String, String) {
    let file = root.join("version.cmake");
    println!("cargo:rerun-if-changed={}", file.display());
    let contents = fs::read_to_string(&file).unwrap_or_default();
    let value = |name: &str| {
        contents.lines().find_map(|line| {
            let rest = line.trim().strip_prefix("set(")?;
            let rest = rest.strip_prefix(name)?.strip_prefix(' ')?;
            Some(
                rest.trim_end_matches(')')
                    .trim()
                    .trim_matches('"')
                    .to_owned(),
            )
        })
    };

    let project = value("PROJECT_NAME").unwrap_or_else(|| "mGBA".to_owned());
    let major = value("LIB_VERSION_MAJOR").unwrap_or_else(|| "0".to_owned());
    let minor = value("LIB_VERSION_MINOR").unwrap_or_else(|| "0".to_owned());
    let patch = value("LIB_VERSION_PATCH").unwrap_or_else(|| "0".to_owned());
    (project, format!("{major}.{minor}.{patch}"))
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let include = root.join("include");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");

    let (project, version) = project_metadata(&root);
    println!("cargo:rustc-env=MGBA_PROJECT_NAME={project}");
    println!("cargo:rustc-env=MGBA_PROJECT_VERSION={version}");

    // Configure the real version.c template the way CMake would.
    let version_c = format!(
        "/* Generated from src/core/version.c.in for the Rust port's oracle. */\n\
         #include <mgba/core/version.h>\n\
         MGBA_EXPORT const char* const gitCommit = \"(unknown)\";\n\
         MGBA_EXPORT const char* const gitCommitShort = \"(unknown)\";\n\
         MGBA_EXPORT const char* const gitBranch = \"(unknown)\";\n\
         MGBA_EXPORT const int gitRevision = -1;\n\
         MGBA_EXPORT const char* const binaryName = \"mgba\";\n\
         MGBA_EXPORT const char* const projectName = \"{project}\";\n\
         MGBA_EXPORT const char* const projectVersion = \"{version}\";\n"
    );
    let version_path = out.join("version.c");
    fs::write(&version_path, version_c).expect("write version.c");

    // core.c needs the savestate serializer it declares, the cheat device serialize.c calls,
    // logging, and the configuration/VFS machinery all three pull in.
    let sources = [
        "src/core/core.c",
        "src/core/serialize.c",
        "src/core/cheats.c",
        "src/core/log.c",
        "src/core/config.c",
        "src/util/configuration.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/gbk-table.c",
        "src/util/formatting.c",
        "src/util/memory.c",
        "src/util/vector.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-mem.c",
        "src/util/vfs/vfs-file.c",
        "src/third-party/inih/ini.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        // version.c defines the MGBA_EXPORT data symbols; build them for static linking
        // instead of the default dllimport declarations.
        .define("BUILD_STATIC", None)
        // The C build detects strdup on MSVC; without it string.c duplicates the CRT symbol.
        .define("HAVE_STRDUP", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        // Real GBA + GB filter entries; the cores themselves come from oracle.c.
        .define("M_CORE_GBA", None)
        .define("M_CORE_GB", None)
        // No video logger fallback, no input map and no video-log contexts.
        .define("MINIMAL_CORE", None)
        // File-backed helpers (mCoreFind/mCoreLoadFile/mCorePreload*); no directory set.
        .define("ENABLE_VFS", None)
        .define("ENABLE_VFS_FILE", None)
        .file(manifest.join("tests/support/oracle.c"))
        .file(&version_path)
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("core_core_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // config.c uses shlwapi (PathRemoveFileSpecW), shell32 (known folders) and ole32
        // (CoTaskMemFree); vfs.c's path helpers also use shlwapi.
        println!("cargo:rustc-link-lib=shlwapi");
        println!("cargo:rustc-link-lib=shell32");
        println!("cargo:rustc-link-lib=ole32");
    }
}
