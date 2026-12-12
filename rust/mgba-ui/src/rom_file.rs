//! Cartridge image loading from plain files and the supported archive containers.
//!
//! A `.zip` may hold several cartridges (a homebrew pack, for example). The loader picks the
//! largest `.gba`/`.gb`/`.gbc` entry and otherwise the largest file entry, matching the ROM
//! browsers' rule. A `.lzma` file is a single compressed stream, so it decompresses to one image.
//! Sidecar patches always stay on the outer path (`game.zip.ips`), never the archive entry.

use std::path::Path;

use vfs_extra::zip::ZipDir;
use vfs_extra::{LzmaFile, OpenFlags, VDir, VfsType};

/// A cartridge image and, for archives, the entry it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedRom {
    /// The raw cartridge bytes.
    pub bytes: Vec<u8>,
    /// The archive entry name, when one was selected.
    pub entry: Option<String>,
}

/// Reads a cartridge from `path`, transparently opening `.zip` and `.lzma` files.
pub fn read(path: &Path) -> Result<LoadedRom, String> {
    match extension(path).as_deref() {
        Some("zip") => read_zip(path),
        Some("lzma") => read_lzma(path),
        _ => {
            let bytes = std::fs::read(path)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            Ok(LoadedRom { bytes, entry: None })
        }
    }
}

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
}

fn read_lzma(path: &Path) -> Result<LoadedRom, String> {
    let file = LzmaFile::open(path)
        .map_err(|error| format!("cannot decompress {}: {error}", path.display()))?;
    Ok(LoadedRom {
        bytes: file.as_slice().to_vec(),
        entry: None,
    })
}

fn is_rom_entry(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".gba", ".gb", ".gbc"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

fn read_zip(path: &Path) -> Result<LoadedRom, String> {
    let mut archive = ZipDir::open_read(path)
        .map_err(|error| format!("cannot open archive {}: {error}", path.display()))?;
    archive.rewind();
    let mut files = Vec::new();
    while let Some(entry) = archive.list_next() {
        if entry.kind == VfsType::File {
            files.push(entry.name);
        }
    }
    if files.is_empty() {
        return Err(format!("{} holds no files", path.display()));
    }
    let roms: Vec<&String> = files.iter().filter(|name| is_rom_entry(name)).collect();
    let has_roms = !roms.is_empty();
    let candidates: Vec<&String> = if !has_roms {
        files.iter().collect()
    } else {
        roms
    };
    let mut best: Option<(Vec<u8>, String)> = None;
    for name in candidates {
        let Some(mut file) = archive.open_file(name, OpenFlags::READ_ONLY) else {
            continue;
        };
        let bytes = file
            .read_to_end()
            .map_err(|error| format!("cannot read {name} from {}: {error}", path.display()))?;
        if bytes.is_empty() {
            continue;
        }
        let larger = best
            .as_ref()
            .is_none_or(|(current, _)| bytes.len() > current.len());
        if larger {
            best = Some((bytes, name.clone()));
        }
    }
    let (bytes, entry) = best.ok_or_else(|| {
        format!(
            "{} holds no readable cartridge entry{}",
            path.display(),
            if !has_roms { "" } else { " (.gba/.gb/.gbc)" }
        )
    })?;
    Ok(LoadedRom {
        bytes,
        entry: Some(entry),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_rom_entries() {
        assert!(is_rom_entry("Games/Pokemon.gba"));
        assert!(is_rom_entry("tetris.GB"));
        assert!(is_rom_entry("zelda.gbc"));
        assert!(!is_rom_entry("readme.txt"));
        assert!(!is_rom_entry("game.gba.bak"));
    }
}
