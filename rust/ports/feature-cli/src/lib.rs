#![forbid(unsafe_code)]
//! Rust port of mGBA's feature-level command line parser and updater.
//!
//! [`commandline`] parses the same argument spellings as `src/feature/commandline.c` through its
//! own port of the mingw `getopt_long`, and applies the result to a [`core_config::CoreConfig`].
//! [`updater`] reads the update manifest exactly like `src/feature/updater.c` and expresses the
//! checks Qt used to perform over [`updater::UpdatePlatform`] and [`updater::UpdateFetcher`]
//! traits.
//!
//! The integration tests link the C originals as an oracle (see `build.rs` and
//! `tests/support/oracle.c`) and compare parsed arguments, configuration overrides, diagnostics,
//! usage text and manifest results on curated and generated inputs.

pub mod commandline;
mod getopt;
pub mod updater;

/// `projectName` from `version.h`, configured from `version.cmake`.
pub const PROJECT_NAME: &str = env!("MGBA_PROJECT_NAME");
/// `projectVersion` from `version.h`, configured from `version.cmake`.
pub const PROJECT_VERSION: &str = env!("MGBA_PROJECT_VERSION");
/// `gitCommit`; the oracle build uses CMake's no-git fallback.
pub const GIT_COMMIT: &str = "(unknown)";
/// `gitCommitShort`; the oracle build uses CMake's no-git fallback.
pub const GIT_COMMIT_SHORT: &str = "(unknown)";
/// `gitBranch`; the oracle build uses CMake's no-git fallback.
pub const GIT_BRANCH: &str = "(unknown)";
/// `binaryName` from `version.h`.
pub const BINARY_NAME: &str = "mgba";
