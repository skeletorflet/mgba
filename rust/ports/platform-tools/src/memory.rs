//! Safe replacement for `src/platform/posix/memory.c`.
//!
//! On POSIX the C helpers are `mmap(0, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON)`
//! and `munmap(memory, size)`: a zero-filled, writable, page-aligned anonymous mapping that
//! fails for a zero-byte request. The sanitizer/Windows fallback is `calloc(1, size)` /
//! `free(memory)`.
//!
//! This port always uses the portable shape: an owned, zero-filled [`Vec<u8>`] with enough
//! slack to start the exposed region on a page boundary. There is no `unsafe` and no host
//! `mmap` seam. The observable contract is preserved — a zero-filled, writable region of
//! exactly the requested size, `None` for a zero-byte or unsatisfiable request, and a free
//! that no longer needs the length argument because the allocation is owned.

use std::fmt;

/// Page size of the backing mapping.
///
/// The POSIX original inherits the host's page size; 4 KiB is the page size of every target
/// mGBA's POSIX platform supports, and the only value the alignment contract can be checked
/// against without a host query.
pub const PAGE_SIZE: usize = 4096;

/// A zero-filled anonymous allocation, equivalent to `anonymousMemoryMap` +
/// `mappedMemoryFree`.
///
/// The exposed region starts on a [`PAGE_SIZE`] boundary and is exactly [`AnonymousMemory::len`]
/// bytes long. Freeing happens on drop, so no size is needed when the value goes away.
pub struct AnonymousMemory {
    /// The allocation, including the padding needed to reach a page boundary.
    data: Vec<u8>,
    /// Offset of the page-aligned start inside `data`.
    offset: usize,
    /// Requested length.
    len: usize,
}

impl AnonymousMemory {
    /// Allocates `size` zeroed bytes, like `anonymousMemoryMap`.
    ///
    /// Returns [`None`] for a zero-sized request, where `mmap` fails with `EINVAL`, and when
    /// the allocation cannot be satisfied. The exposed region is page-aligned and zero-filled.
    #[must_use]
    pub fn new(size: usize) -> Option<Self> {
        if size == 0 {
            return None;
        }
        let allocation = size.checked_add(PAGE_SIZE - 1)?;
        let mut data = Vec::new();
        data.try_reserve_exact(allocation).ok()?;
        data.resize(allocation, 0);

        let base = data.as_ptr() as usize;
        let offset = (PAGE_SIZE - base % PAGE_SIZE) % PAGE_SIZE;
        debug_assert_eq!((base + offset) % PAGE_SIZE, 0);
        data.truncate(offset + size);

        Some(Self {
            data,
            offset,
            len: size,
        })
    }

    /// Length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Always `false`; a mapping created by [`AnonymousMemory::new`] has a non-zero length.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Borrows the mapping.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.data[self.offset..self.offset + self.len]
    }

    /// Borrows the mapping mutably.
    #[must_use]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.data[self.offset..self.offset + self.len]
    }

    /// The page-aligned start address.
    ///
    /// Returning the pointer is safe; dereferencing it is the caller's `unsafe` boundary,
    /// exactly like the C function's return value.
    #[must_use]
    pub fn as_ptr(&self) -> *const u8 {
        self.data[self.offset..].as_ptr()
    }

    /// The page-aligned start address, mutably.
    #[must_use]
    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.data[self.offset..].as_mut_ptr()
    }
}

impl fmt::Debug for AnonymousMemory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AnonymousMemory")
            .field("len", &self.len)
            .field("address", &self.as_ptr())
            .finish()
    }
}

impl AsRef<[u8]> for AnonymousMemory {
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl AsMut<[u8]> for AnonymousMemory {
    fn as_mut(&mut self) -> &mut [u8] {
        self.as_mut_slice()
    }
}
