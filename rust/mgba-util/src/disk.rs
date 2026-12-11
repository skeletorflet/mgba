//! Disk-backed `VFile`, the Rust equivalent of `VFileOpenFD`/`VFileOpen`.

use std::io::{Result, SeekFrom};

use crate::vfs::VFile;

pub struct DiskFile {
    file: std::fs::File,
}

impl DiskFile {
    pub fn create(path: impl AsRef<std::path::Path>) -> Result<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        Ok(Self { file })
    }

    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self> {
        Ok(Self {
            file: std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)?,
        })
    }
}

impl VFile for DiskFile {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        std::io::Read::read(&mut self.file, buffer)
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        std::io::Write::write(&mut self.file, buffer)
    }

    fn seek(&mut self, position: SeekFrom) -> Result<u64> {
        std::io::Seek::seek(&mut self.file, position)
    }

    fn size(&self) -> Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    fn truncate(&mut self, size: u64) -> Result<()> {
        self.file.set_len(size)
    }

    fn sync(&mut self) -> Result<()> {
        self.file.sync_all()
    }
}
