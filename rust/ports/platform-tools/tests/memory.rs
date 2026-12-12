//! Differential tests for the POSIX anonymous memory port.

use std::ffi::c_void;

use platform_tools::{AnonymousMemory, PAGE_SIZE};

unsafe extern "C" {
    fn oracle_anon_alloc(size: usize) -> *mut c_void;
    fn oracle_anon_free(memory: *mut c_void, size: usize);
    fn oracle_anon_is_zero(memory: *const c_void, size: usize) -> i32;
}

#[test]
fn zero_sized_allocation_fails_like_mmap() {
    assert!(AnonymousMemory::new(0).is_none());
}

#[test]
fn allocation_is_zeroed_exact_and_page_aligned() {
    for size in [
        1usize,
        16,
        PAGE_SIZE - 1,
        PAGE_SIZE,
        PAGE_SIZE + 1,
        3 * PAGE_SIZE + 7,
    ] {
        let memory = AnonymousMemory::new(size).expect("allocation");
        assert_eq!(memory.len(), size);
        assert_eq!(memory.as_slice().len(), size);
        assert!(!memory.is_empty());
        assert_eq!(memory.as_ptr() as usize % PAGE_SIZE, 0, "size {size}");
        assert!(
            memory.as_slice().iter().all(|&byte| byte == 0),
            "size {size}"
        );
    }
}

#[test]
fn allocation_is_writable_and_free_ignores_length() {
    let mut memory = AnonymousMemory::new(PAGE_SIZE * 2).expect("allocation");
    memory.as_mut_slice()[0] = 0xAA;
    memory.as_mut_slice()[PAGE_SIZE] = 0xBB;
    assert_eq!(memory.as_slice()[0], 0xAA);
    assert_eq!(memory.as_slice()[PAGE_SIZE], 0xBB);

    // `mappedMemoryFree` takes the original length; dropping needs no size.
    drop(memory);
}

#[test]
fn every_allocation_is_aligned_independently() {
    let allocations: Vec<AnonymousMemory> = (0..32)
        .map(|index| AnonymousMemory::new(index * 37 + 1).expect("allocation"))
        .collect();
    for allocation in &allocations {
        assert_eq!(allocation.as_ptr() as usize % PAGE_SIZE, 0);
        assert!(allocation.as_slice().iter().all(|&byte| byte == 0));
    }
}

#[test]
fn unsatisfiable_size_reports_failure_instead_of_aborting() {
    // `size.checked_add(PAGE_SIZE - 1)` overflows before any allocation is attempted.
    assert!(AnonymousMemory::new(usize::MAX).is_none());
}

#[test]
fn c_original_also_zero_fills() {
    for size in [1usize, 64, 4096, 10_000] {
        // SAFETY: the oracle allocates `size` bytes and the checks stay within it.
        unsafe {
            let pointer = oracle_anon_alloc(size);
            assert!(!pointer.is_null(), "size {size}");
            assert_eq!(oracle_anon_is_zero(pointer, size), 1, "size {size}");

            let bytes = pointer.cast::<u8>();
            *bytes = 0x5A;
            assert_eq!(*bytes, 0x5A);
            if size > 1 {
                *bytes.add(size - 1) = 0x5B;
                assert_eq!(*bytes.add(size - 1), 0x5B);
            }
            oracle_anon_free(pointer, size);
        }
    }
}
