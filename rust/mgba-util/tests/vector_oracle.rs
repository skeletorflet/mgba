//! Differential tests for the vector port against `src/util/vector.c` (`IntList`).

use std::ffi::c_void;

use mgba_util::vector::Vector;

unsafe extern "C" {
    fn oracle_vint_new(capacity: usize) -> *mut c_void;
    fn oracle_vint_free(vector: *mut c_void);
    fn oracle_vint_size(vector: *mut c_void) -> usize;
    fn oracle_vint_append(vector: *mut c_void, value: i32);
    fn oracle_vint_resize(vector: *mut c_void, change: isize) -> i32;
    fn oracle_vint_shift(vector: *mut c_void, location: usize, difference: usize) -> i32;
    fn oracle_vint_unshift(vector: *mut c_void, location: usize, difference: usize) -> i32;
    fn oracle_vint_clear(vector: *mut c_void);
    fn oracle_vint_get(vector: *mut c_void, location: usize) -> i32;
    fn oracle_vint_copy(dest: *mut c_void, src: *mut c_void);
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            self.next() as usize % max
        }
    }
}

fn assert_same(rust: &Vector<i32>, c: *mut c_void) {
    let size = unsafe { oracle_vint_size(c) };
    assert_eq!(rust.len(), size);
    for i in 0..size {
        assert_eq!(
            rust.get(i).copied(),
            Some(unsafe { oracle_vint_get(c, i) }),
            "index {i}"
        );
    }
}

#[test]
fn vector_matches_int_list() {
    const CAPACITY: usize = 64;
    let mut rust = Vector::<i32>::with_capacity(CAPACITY);
    let c = unsafe { oracle_vint_new(CAPACITY) };
    let mut rng = Rng(0x1234_ABCD_9876_5432);

    for _ in 0..4000 {
        match rng.range(7) {
            0..=1 => {
                if rust.len() + 1 < CAPACITY {
                    let value = rng.next() as i32;
                    rust.append(value);
                    unsafe { oracle_vint_append(c, value) };
                }
            }
            3 => {
                let n = rng.range(rust.len() + 1);
                if n > 0 {
                    assert!(rust.resize(-(n as isize)));
                    assert_ne!(unsafe { oracle_vint_resize(c, -(n as isize)) }, 0);
                }
            }
            4 => {
                let len = rust.len();
                if len > 0 {
                    let location = rng.range(len);
                    let difference = rng.range(len - location + 1);
                    let a = rust.shift(location, difference);
                    let b = unsafe { oracle_vint_shift(c, location, difference) != 0 };
                    assert_eq!(a, b);
                }
            }
            5 => {
                let len = rust.len();
                if len > 0 {
                    let location = rng.range(len);
                    let max = (len - location).min(CAPACITY - len);
                    let difference = rng.range(max + 1);
                    let a = rust.unshift(location, difference);
                    let b = unsafe { oracle_vint_unshift(c, location, difference) != 0 };
                    assert_eq!(a, b);
                }
            }
            _ => {
                rust.clear();
                unsafe { oracle_vint_clear(c) };
            }
        }
        assert_same(&rust, c);
    }

    let mut copy = Vector::<i32>::with_capacity(CAPACITY);
    let c_copy = unsafe { oracle_vint_new(CAPACITY) };
    rust.copy_from(&copy);
    copy.copy_from(&rust);
    unsafe { oracle_vint_copy(c_copy, c) };
    assert_same(&copy, c_copy);
    unsafe {
        oracle_vint_free(c);
        oracle_vint_free(c_copy);
    }
}
