//! Builds the C original into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//! `ENABLE_VFS` is deliberately left undefined, as in the other core ports: the parts of
//! `config.c` it guards pull in Windows shell APIs the paths under test never reach.
//!
//! `rewind.c` diffs states through `src/util/patch-fast.c`, so that unit (and the vector
//! machinery it uses) is compiled in alongside the savestate and VFile dependencies.

use std::fs;
use std::path::{Path, PathBuf};

/// Reads the project name and version configured by `version.cmake`.
///
/// `version.c` is a CMake-configured file, so the oracle gets a configured copy with the same
/// values the C build uses. Only the simple `set(NAME value)` lines are needed.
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

    // Configure the real version.c template the way CMake would; serialize.c needs the
    // project name and version even though the oracle never requests metadata.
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

    // rewind.c calls into the savestate container, the fake core's logging/cheat entry points
    // and the fast XOR patch implementation.
    let sources = [
        "src/core/rewind.c",
        "src/core/serialize.c",
        "src/core/core.c",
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
        "src/util/patch-fast.c",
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
        // core.c's non-minimal parts pull in the video logger and debugger machinery, neither
        // of which the paths under test use.
        .define("MINIMAL_CORE", None)
        .file(manifest.join("tests/support/oracle.c"))
        .file(&version_path)
        .warnings(false);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("rewind_oracle");

    // vfs.c's path helpers call into shlwapi on Windows.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
