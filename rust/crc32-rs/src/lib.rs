//! C ABI for `src/util/crc32.c`: drop-in replacements with the original names and signatures, generated
//! by rust-anything from `rust-anything.json`. All of the crate's `unsafe` code lives in this file.

pub mod port;

mod __rust_anything_c_abi {

    /// A `const` byte pointer and its length as a slice; empty for `NULL` or a zero length.
    pub(super) fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
        if ptr.is_null() || len == 0 || len > isize::MAX as usize {
            return &[];
        }

        // SAFETY: the C API passes `len` readable bytes at `ptr` that stay valid for the call;
        // NULL and lengths above `isize::MAX` are handled above.
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }

    /// A C length as `usize`; a negative length is zero.
    pub(super) fn len<T: TryInto<usize>>(n: T) -> usize {
        n.try_into().unwrap_or(0)
    }
}

/// `uint32_t doCrc32(const void* buf, size_t size)` (`src/util/crc32.c:99`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn doCrc32(buf: *const std::ffi::c_void, size: usize) -> u32 {
    port::doCrc32(crate::__rust_anything_c_abi::bytes(
        buf.cast::<u8>(),
        crate::__rust_anything_c_abi::len(size),
    ))
}

/// `doCrc32` as `rust_anything_doCrc32`, for shadow builds beside the original.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub extern "C" fn rust_anything_doCrc32(buf: *const std::ffi::c_void, size: usize) -> u32 {
    port::doCrc32(crate::__rust_anything_c_abi::bytes(
        buf.cast::<u8>(),
        crate::__rust_anything_c_abi::len(size),
    ))
}

/// `uint32_t crc32(uint32_t crc, const void* buf, size_t size)` (`src/util/crc32.c:104`).
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub extern "C" fn crc32(crc: u32, buf: *const std::ffi::c_void, size: usize) -> u32 {
    port::crc32(
        crc,
        crate::__rust_anything_c_abi::bytes(
            buf.cast::<u8>(),
            crate::__rust_anything_c_abi::len(size),
        ),
    )
}
