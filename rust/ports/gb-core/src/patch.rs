//! `loadPatch` for the GB core: IPS/UPS/BPS loading from the ported `patch` crate.
//!
//! `_GBCoreLoadPatch` reads the file, calls `loadPatch` and hands the result to
//! `GBApplyPatch`. [`LoadedPatch`] is the `struct Patch` implementation of the
//! [`gb_machine::Patch`] seam.

use gb_machine::{File, MemoryFile, Patch as MachinePatch};
use patch::Patch;

/// A loaded IPS/UPS/BPS patch.
#[derive(Clone, Debug)]
pub struct LoadedPatch {
    inner: Patch,
}

impl LoadedPatch {
    /// `loadPatch`: detects the format inside `file`.
    #[must_use]
    pub fn load(file: &mut dyn File) -> Option<Self> {
        file.seek(0, gb_machine::SeekWhence::Start);
        let size = file.size().max(0) as usize;
        let mut data = vec![0u8; size];
        let read = file.read(&mut data);
        data.truncate(read);
        Patch::load(&data).ok().map(|inner| Self { inner })
    }

    /// The detected format.
    #[must_use]
    pub fn format(&self) -> patch::PatchFormat {
        self.inner.format()
    }

    /// Applies the patch and returns a fresh ROM image, like `GBApplyPatch` allocates.
    #[must_use]
    pub fn apply(&self, input: &[u8], input_size: usize) -> Option<Vec<u8>> {
        let output_size = self.inner.output_size(input_size);
        if output_size == 0 {
            return None;
        }
        self.inner.apply(input, output_size).ok()
    }
}

impl MachinePatch for LoadedPatch {
    fn output_size(&mut self, input_size: usize) -> usize {
        self.inner.output_size(input_size)
    }

    fn apply(&mut self, input: &[u8], output: &mut [u8]) -> bool {
        self.inner.apply_to_buffer(input, output).is_ok()
    }
}

/// Reads a patch out of `file` and applies it to a machine (`_GBCoreLoadPatch`).
pub fn apply_to_system(file: &mut dyn File, system: &mut gb_machine::GbSystem) -> bool {
    let Some(mut patch) = LoadedPatch::load(file) else {
        return false;
    };
    system.apply_patch(&mut patch)
}

/// Convenience for tests: a patch file over `data`.
#[must_use]
pub fn patch_file(data: &[u8]) -> MemoryFile {
    MemoryFile::new(data)
}
