//! Device-list backend from `src/util/vfs/vfs-devlist.c`.
//!
//! The C file enumerates the newlib devoptab table (`sdmc:`, `nand:`, ...), which only
//! exists on 3DS, PSP and Wii. This port turns the same idea into a text blob: each
//! non-empty, non-comment line becomes one directory entry. `openFile` always fails, while
//! `openDir` delegates to the normal directory dispatcher, matching `_vdlOpenFile` and
//! `_vdlOpenDir`.

use std::fs;
use std::io;
use std::path::Path;

use crate::{DirEntry, OpenFlags, VDir, VFile, VfsType};

/// A [`VDir`] whose entries are read from a device-list blob.
///
/// Each entry is reported as [`VfsType::Directory`], like `_vdleType`. Lines starting with
/// `#` and blank lines are ignored; leading/trailing whitespace is trimmed. The name is used
/// verbatim (the C backend appends `:` to a devoptab name).
pub struct DeviceList {
    names: Vec<String>,
    index: usize,
}

impl DeviceList {
    /// Parses a device list from text.
    ///
    /// ```
    /// use vfs_extra::DeviceList;
    ///
    /// let devices = DeviceList::from_text("sdmc:\n\n# comment\nnand:\n");
    /// assert_eq!(devices.names(), ["sdmc:", "nand:"]);
    /// ```
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        let names = text
            .lines()
            .map(|line| line.trim().trim_start_matches('\u{feff}'))
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect();
        Self { names, index: 0 }
    }

    /// Reads a device list from a text file.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Ok(Self::from_text(&fs::read_to_string(path)?))
    }

    /// Returns the device names in blob order.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }
}

impl VDir for DeviceList {
    fn close(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn rewind(&mut self) {
        self.index = 0;
    }

    fn list_next(&mut self) -> Option<DirEntry> {
        let name = self.names.get(self.index)?;
        self.index += 1;
        Some(DirEntry {
            name: name.clone(),
            kind: VfsType::Directory,
        })
    }

    fn open_file(&mut self, _name: &str, _flags: OpenFlags) -> Option<Box<dyn VFile>> {
        // `_vdlOpenFile` always returns NULL.
        None
    }

    fn open_dir(&mut self, name: &str) -> Option<Box<dyn VDir>> {
        // `_vdlOpenDir` calls `VDirOpen(path)`.
        crate::vfs::open_dir(name).ok()
    }

    fn delete_file(&mut self, _name: &str) -> bool {
        false
    }
}
