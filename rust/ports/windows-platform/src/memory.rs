//! Safe replacement for `src/platform/windows/memory.c`.
//!
//! The C helpers are `VirtualAlloc(MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)` and
//! `VirtualFree(MEM_RELEASE)`: a zero-filled anonymous mapping whose length is rounded up
//! to the allocation granularity, and a free that ignores its size argument. Rust owns the
//! allocation instead, so [`AnonymousMemory`] rounds nothing and freeing happens on drop;
//! the observable contract — a zero-filled, writable buffer of the requested size that
//! fails for zero — is preserved.

/// A zero-filled anonymous allocation, equivalent to `anonymousMemoryMap` +
/// `mappedMemoryFree`.
#[derive(Clone, PartialEq, Eq)]
pub struct AnonymousMemory {
    data: Vec<u8>,
}

impl AnonymousMemory {
    /// Allocates `size` zeroed bytes, like `anonymousMemoryMap`.
    ///
    /// Returns [`None`] for a zero-sized request, where `VirtualAlloc` fails. The C
    /// allocator may hand out more than `size` bytes of page-granular storage; this one
    /// exposes exactly `size` bytes, which is all callers may touch.
    #[must_use]
    pub fn new(size: usize) -> Option<Self> {
        if size == 0 {
            return None;
        }
        let mut data = Vec::new();
        data.try_reserve_exact(size).ok()?;
        data.resize(size, 0);
        Some(Self { data })
    }

    /// Length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Always `false`; a mapping created by [`AnonymousMemory::new`] has a non-zero length.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Borrows the mapping.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    /// Borrows the mapping mutably.
    #[must_use]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// Consumes the mapping, returning the backing buffer.
    #[must_use]
    pub fn into_vec(self) -> Vec<u8> {
        self.data
    }
}

impl AsRef<[u8]> for AnonymousMemory {
    fn as_ref(&self) -> &[u8] {
        &self.data
    }
}

impl AsMut<[u8]> for AnonymousMemory {
    fn as_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }
}
