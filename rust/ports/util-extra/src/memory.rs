//! Zeroed mapped memory, ported from `src/util/memory.c`.
//!
//! The C unit is a pair of `anonymousMemoryMap`/`mappedMemoryFree`; the Rust type owns
//! the allocation and frees it on drop, with an explicit [`MappedMemory::free`] for
//! symmetry with the C API.

use std::ops::{Deref, DerefMut};

/// A heap allocation returned zeroed, like `anonymousMemoryMap` (`calloc`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MappedMemory {
    data: Vec<u8>,
}

impl MappedMemory {
    /// Allocates `size` zeroed bytes.
    pub fn anonymous(size: usize) -> Self {
        Self {
            data: vec![0; size],
        }
    }

    /// Allocates `size` zeroed bytes, spelled like the C entry point.
    pub fn map(size: usize) -> Self {
        Self::anonymous(size)
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Fills the whole mapping with `value`, like `memset`.
    pub fn fill(&mut self, value: u8) {
        self.data.fill(value);
    }

    /// Copies `src` to the start of the mapping, like `memcpy` with a bounded length.
    ///
    /// Returns the number of bytes copied (`min(self.len(), src.len())`).
    pub fn copy_from(&mut self, src: &[u8]) -> usize {
        let length = self.data.len().min(src.len());
        self.data[..length].copy_from_slice(&src[..length]);
        length
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// Consumes and frees the mapping, like `mappedMemoryFree` (dropping has the same
    /// effect; this exists so C-shaped call sites read the same).
    pub fn free(self) {}
}

impl Deref for MappedMemory {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl DerefMut for MappedMemory {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}
