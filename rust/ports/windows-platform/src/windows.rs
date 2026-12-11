//! Minimal wrappers over the Win32 calls that `vfs-w32.c` uses.
//!
//! Everything unsafe is confined here; the rest of the crate works with [`String`],
//! [`Option`] and [`std::fs`]. Enumeration goes through `FindFirstFileW`/`FindNextFileW`
//! rather than `std::fs::read_dir` because the C backend consumes the first match at
//! `VDirOpen` and yields the remaining ones in the OS order, including `..`.

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, DeleteFileW, FILE_ATTRIBUTE_DIRECTORY, FindClose, FindFirstFileW,
    FindNextFileW, GetFileAttributesW, RemoveDirectoryW, WIN32_FIND_DATAW,
};

fn wide(path: &str) -> Vec<u16> {
    path.encode_utf16().chain(core::iter::once(0)).collect()
}

/// One entry as reported by `WIN32_FIND_DATAW`.
pub(crate) struct FindData(WIN32_FIND_DATAW);

impl FindData {
    /// Decodes `cFileName` the way `WideCharToMultiByte(CP_UTF8, ...)` does, replacing
    /// unpaired surrogates.
    pub(crate) fn name(&self) -> String {
        let raw = &self.0.cFileName;
        let length = raw.iter().position(|&unit| unit == 0).unwrap_or(raw.len());
        String::from_utf16_lossy(&raw[..length])
    }

    pub(crate) fn is_directory(&self) -> bool {
        self.0.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    pub(crate) fn size(&self) -> u64 {
        (u64::from(self.0.nFileSizeHigh) << 32) | u64::from(self.0.nFileSizeLow)
    }
}

/// Owning `FindFirstFileW` handle, equivalent to the handle and cached data in `VDirW32`.
pub(crate) struct Finder {
    handle: HANDLE,
    data: FindData,
}

impl Finder {
    /// Opens `pattern` (`<directory>\*`) and stores the first match without yielding it,
    /// matching `VDirOpen`.
    pub(crate) fn open(pattern: &str) -> Option<Self> {
        let pattern = wide(pattern);
        let mut data = WIN32_FIND_DATAW::default();
        // SAFETY: `pattern` is NUL-terminated and `data` is a valid out-parameter.
        let handle = unsafe { FindFirstFileW(pattern.as_ptr(), &mut data) };
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        Some(Self {
            handle,
            data: FindData(data),
        })
    }

    /// Returns the next match, mirroring `FindNextFileW`, or `None` at the end or on error.
    pub(crate) fn next(&mut self) -> Option<&FindData> {
        let mut data = WIN32_FIND_DATAW::default();
        // SAFETY: the handle came from a successful `FindFirstFileW` and `data` is valid.
        let found = unsafe { FindNextFileW(self.handle, &mut data) };
        if found == 0 {
            return None;
        }
        self.data = FindData(data);
        Some(&self.data)
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // SAFETY: the handle is the one returned by `FindFirstFileW` and is closed once.
        unsafe {
            FindClose(self.handle);
        }
    }
}

/// `VDirCreate`: `CreateDirectoryW`, treating `ERROR_ALREADY_EXISTS` as success.
pub(crate) fn create_dir(path: &str) -> bool {
    let path = wide(path);
    // SAFETY: `path` is NUL-terminated; the security attributes pointer is optional.
    if unsafe { CreateDirectoryW(path.as_ptr(), core::ptr::null()) } != 0 {
        return true;
    }
    // SAFETY: no intervening Win32 call can change the thread's last error here.
    unsafe { GetLastError() == ERROR_ALREADY_EXISTS }
}

/// `_vdwDeleteFile`: remove a directory with `RemoveDirectoryW`, anything else with
/// `DeleteFileW`.
pub(crate) fn delete(path: &str) -> bool {
    let path = wide(path);
    // SAFETY: `path` is NUL-terminated.
    let attributes = unsafe { GetFileAttributesW(path.as_ptr()) };
    if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        // SAFETY: `path` is NUL-terminated.
        unsafe { RemoveDirectoryW(path.as_ptr()) != 0 }
    } else {
        // SAFETY: `path` is NUL-terminated.
        unsafe { DeleteFileW(path.as_ptr()) != 0 }
    }
}
