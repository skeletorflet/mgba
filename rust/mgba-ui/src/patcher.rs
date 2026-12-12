//! IPS/UPS patch loading for `File > Open ROM with Patch…` and sidecar detection.
//!
//! The actual format work lives in the ported `patch` crate (`src/util/patch.c` and friends);
//! this module only reads the patch file, checks the 16 MiB ceiling the cores accept and
//! reports which format was applied.

use std::path::{Path, PathBuf};

use patch::{Patch, PatchFormat};

/// The most a patched Game Boy Advance ROM may grow to, matching `IPS_MAX_OUTPUT`.
pub const MAX_ROM_SIZE: usize = 16 * 1024 * 1024;

/// A patch that was applied to a ROM image.
pub struct AppliedPatch {
    /// The patched ROM bytes.
    pub rom: Vec<u8>,
    /// The detected container.
    pub format: PatchFormat,
}

impl AppliedPatch {
    /// `IPS`/`UPS`/`BPS` for the status line.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self.format {
            PatchFormat::Ips => "IPS",
            PatchFormat::Ups => "UPS",
            PatchFormat::Bps => "BPS",
        }
    }
}

/// The sidecar patch in mGBA's lookup order: `<rom>.ips`, then `<rom>.ups`.
#[must_use]
pub fn sidecar(rom: &Path) -> Option<PathBuf> {
    for extension in ["ips", "ups"] {
        let candidate = rom.with_extension(extension);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The sidecar patch, searching the configured patch directory first.
///
/// The patch folder holds `<rom file name>.ips`/`.ups` and `<rom stem>.ips`/`.ups`, which is how
/// mGBA's `GBAPatchFind` names patch-directory entries.
#[must_use]
pub fn sidecar_with_dir(rom: &Path, directory: Option<&Path>) -> Option<PathBuf> {
    if let Some(directory) = directory {
        let mut candidates = Vec::with_capacity(4);
        if let Some(name) = rom.file_name() {
            let name = name.to_string_lossy();
            candidates.push(directory.join(format!("{name}.ips")));
            candidates.push(directory.join(format!("{name}.ups")));
        }
        if let Some(stem) = rom.file_stem() {
            let stem = stem.to_string_lossy();
            candidates.push(directory.join(format!("{stem}.ips")));
            candidates.push(directory.join(format!("{stem}.ups")));
        }
        if let Some(found) = candidates.into_iter().find(|path| path.is_file()) {
            return Some(found);
        }
    }
    sidecar(rom)
}

/// Reads and applies a patch file to `rom`.
pub fn apply_file(rom: &[u8], path: &Path) -> Result<AppliedPatch, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("cannot read patch {}: {error}", path.display()))?;
    apply(rom, &bytes).map_err(|error| format!("{}: {error}", path.display()))
}

/// Applies patch bytes to `rom`.
pub fn apply(rom: &[u8], bytes: &[u8]) -> Result<AppliedPatch, String> {
    let patch = Patch::load(bytes).map_err(|error| format!("invalid patch ({error:?})"))?;
    let size = patch.output_size(rom.len());
    if size == 0 {
        return Err(format!(
            "the patch does not match the {} byte ROM",
            rom.len()
        ));
    }
    if size > MAX_ROM_SIZE {
        return Err(format!(
            "the patched ROM would be {size} bytes (limit {MAX_ROM_SIZE})"
        ));
    }
    let rom = patch
        .apply(rom, size)
        .map_err(|error| format!("the patch could not be applied ({error:?})"))?;
    Ok(AppliedPatch {
        rom,
        format: patch.format(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_an_ips_record() {
        let mut patch = b"PATCH".to_vec();
        patch.extend_from_slice(&[0, 0, 0x10]);
        patch.extend_from_slice(&[0, 1, 0xA5]);
        patch.extend_from_slice(b"EOF");
        let applied = apply(&[0u8; 0x20], &patch).unwrap();
        assert_eq!(applied.format, PatchFormat::Ips);
        assert_eq!(applied.rom[0x10], 0xA5);
    }
}
