//! Builds the C originals into a test oracle.
//!
//! The oracle is linked only into the integration tests; the crate itself is safe Rust.
//!
//! Seams:
//! - `ENABLE_VFS` is left undefined, as in the other feature ports. That mirrors a build
//!   without the VFS feature, where `mArgumentsApplyFileLoads` is a no-op; file and cheat
//!   loading is a consumer concern in the Rust port.
//! - `updater.c` is compiled in its own archive with `mCoreConfigSave` and
//!   `mCoreConfigDirectory` renamed. Saving would write the user's real `config.ini`, and the
//!   configuration directory comes from the Windows shell rather than the environment, so the
//!   oracle substitutes a recording no-op and a caller-controlled directory. Every other
//!   statement of `updater.c` is the original.
//! - `version.c` is configured from `version.cmake` the way CMake would (no git metadata),
//!   matching the constants the crate exports.

use std::fs;
use std::path::{Path, PathBuf};

/// Reads the project name and version configured by `version.cmake`.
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

    // Configure the real version.c template the way CMake would without git metadata.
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

    // commandline.c needs the config setters and the generic parser; the configuration and
    // VFS plumbing backs both the config overrides and the updater manifest reader.
    let sources = [
        "src/core/config.c",
        "src/util/configuration.c",
        "src/util/table.c",
        "src/util/hash.c",
        "src/util/string.c",
        "src/util/formatting.c",
        "src/util/memory.c",
        "src/util/vfs.c",
        "src/util/vfs/vfs-file.c",
        "src/util/vfs/vfs-mem.c",
        "src/third-party/inih/ini.c",
    ];

    let mut build = cc::Build::new();
    build
        .include(&include)
        .include(root.join("src"))
        .define("BUILD_STATIC", None)
        .define("HAVE_STRDUP", None)
        .define("ENABLE_VFS", None)
        .define("ENABLE_VFS_FILE", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .file(manifest.join("tests/support/oracle.c"))
        .file(&version_path);
    for source in sources {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(path);
    }
    build.compile("feature_cli_oracle");

    // commandline.c without ENABLE_VFS: mArgumentsApplyFileLoads is the compiled-out no-op, so
    // the oracle matches a build that leaves patch/cheat loading to the consumer.
    let mut commandline = cc::Build::new();
    commandline
        .include(&include)
        .include(root.join("src"))
        .define("BUILD_STATIC", None)
        .define("HAVE_STRDUP", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .file(root.join("src/feature/commandline.c"));
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/feature/commandline.c").display()
    );
    commandline.compile("feature_cli_commandline_oracle");

    // updater.c without the filesystem side effects of mCoreConfigSave/mCoreConfigDirectory.
    let mut updater = cc::Build::new();
    updater
        .include(&include)
        .include(root.join("src"))
        .define("BUILD_STATIC", None)
        .define("HAVE_STRDUP", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .define("mCoreConfigSave", "oracle_update_save_noop")
        .define("mCoreConfigDirectory", "oracle_config_directory")
        .warnings(false)
        .file(root.join("src/feature/updater.c"));
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/feature/updater.c").display()
    );
    updater.compile("feature_cli_updater_oracle");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // config.c uses shlwapi (PathRemoveFileSpecW) and shell32/ole32 for the configuration
        // directory; vfs.c's path helpers also use shlwapi.
        println!("cargo:rustc-link-lib=shlwapi");
        println!("cargo:rustc-link-lib=shell32");
        println!("cargo:rustc-link-lib=ole32");
    }
}
