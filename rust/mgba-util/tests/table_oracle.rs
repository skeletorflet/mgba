//! Differential tests for the `Table`/`HashTable` ports against `src/util/table.c`.

use std::ffi::c_void;

use mgba_util::table::{HashTable, Table};

unsafe extern "C" {
    fn oracle_table_new(initial: usize) -> *mut c_void;
    fn oracle_table_free(table: *mut c_void);
    fn oracle_table_size(table: *mut c_void) -> usize;
    fn oracle_table_insert(table: *mut c_void, key: u32, value: isize);
    fn oracle_table_lookup(table: *mut c_void, key: u32) -> isize;
    fn oracle_table_remove(table: *mut c_void, key: u32);
    fn oracle_table_dump(
        table: *mut c_void,
        keys: *mut u32,
        values: *mut isize,
        capacity: usize,
    ) -> usize;

    fn oracle_hash_new(initial: usize) -> *mut c_void;
    fn oracle_hash_free(table: *mut c_void);
    fn oracle_hash_size(table: *mut c_void) -> usize;
    fn oracle_hash_insert(table: *mut c_void, key: *const u8, keylen: usize, value: isize);
    fn oracle_hash_lookup(table: *mut c_void, key: *const u8, keylen: usize) -> isize;
    fn oracle_hash_remove(table: *mut c_void, key: *const u8, keylen: usize);
    fn oracle_hash_dump(
        table: *mut c_void,
        keys: *mut u8,
        key_stride: usize,
        key_lens: *mut usize,
        values: *mut isize,
        capacity: usize,
    ) -> usize;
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

    fn key(&mut self) -> Vec<u8> {
        let len = 1 + self.range(5);
        (0..len).map(|_| (self.next() % 255 + 1) as u8).collect()
    }
}

#[test]
fn table_matches_c() {
    for initial in [0usize, 1, 2, 7, 8, 16] {
        let mut rust = Table::<isize>::new(initial);
        let c = unsafe { oracle_table_new(initial) };
        let mut rng = Rng(0x1234_5678_9ABC_DEF1 ^ initial as u64);

        for step in 0..3000 {
            let key = rng.range(96) as u32;
            match rng.range(4) {
                0 | 1 => {
                    let value = (rng.next() as isize & 0xFFFF) + 1;
                    rust.insert(key, value);
                    unsafe { oracle_table_insert(c, key, value) };
                }
                2 => {
                    rust.remove(key);
                    unsafe { oracle_table_remove(c, key) };
                }
                _ => {
                    assert_eq!(
                        rust.get(key).copied(),
                        match unsafe { oracle_table_lookup(c, key) } {
                            0 => None,
                            value => Some(value),
                        }
                    );
                }
            }
            assert_eq!(rust.len(), unsafe { oracle_table_size(c) });
            if step % 64 == 0 {
                assert_table_dump(&rust, c);
            }
        }
        unsafe { oracle_table_free(c) };
    }
}

fn assert_table_dump(rust: &Table<isize>, c: *mut c_void) {
    let mut keys = vec![0u32; rust.len() + 8];
    let mut vals = vec![0isize; rust.len() + 8];
    let count = unsafe { oracle_table_dump(c, keys.as_mut_ptr(), vals.as_mut_ptr(), keys.len()) };
    let collected: Vec<(u32, isize)> = rust.iter().map(|(k, v)| (k, *v)).collect();
    assert_eq!(collected.len(), count);
    for (i, (key, value)) in collected.into_iter().enumerate() {
        assert_eq!((key, value), (keys[i], vals[i]), "table order at {i}");
    }
}

#[test]
fn hash_table_matches_c() {
    for initial in [0usize, 1, 2, 7, 8, 16] {
        let mut rust = HashTable::<isize>::new(initial);
        let c = unsafe { oracle_hash_new(initial) };
        let mut rng = Rng(0xDEAD_BEEF_0BAD_F00D ^ initial as u64);
        let mut pool: Vec<Vec<u8>> = Vec::new();

        for step in 0..3000 {
            match rng.range(4) {
                0 | 1 => {
                    let key = rng.key();
                    let value = (rng.next() as isize & 0xFFFF) + 1;
                    rust.insert(&key, value);
                    unsafe { oracle_hash_insert(c, key.as_ptr(), key.len(), value) };
                    pool.push(key);
                }
                2 => {
                    if !pool.is_empty() {
                        let index = rng.range(pool.len());
                        let key = pool.swap_remove(index);
                        rust.remove(&key);
                        unsafe { oracle_hash_remove(c, key.as_ptr(), key.len()) };
                    }
                }
                _ => {
                    let key = if pool.is_empty() || rng.range(2) == 0 {
                        rng.key()
                    } else {
                        pool[rng.range(pool.len())].clone()
                    };
                    assert_eq!(
                        rust.get(&key).copied(),
                        match unsafe { oracle_hash_lookup(c, key.as_ptr(), key.len()) } {
                            0 => None,
                            value => Some(value),
                        }
                    );
                }
            }
            assert_eq!(rust.len(), unsafe { oracle_hash_size(c) });
            if step % 64 == 0 {
                assert_hash_dump(&rust, c);
            }
        }
        unsafe { oracle_hash_free(c) };
    }
}

fn assert_hash_dump(rust: &HashTable<isize>, c: *mut c_void) {
    let stride = 8;
    let mut keys = vec![0u8; (rust.len() + 8) * stride];
    let mut lens = vec![0usize; rust.len() + 8];
    let mut vals = vec![0isize; rust.len() + 8];
    let count = unsafe {
        oracle_hash_dump(
            c,
            keys.as_mut_ptr(),
            stride,
            lens.as_mut_ptr(),
            vals.as_mut_ptr(),
            vals.len(),
        )
    };
    let collected: Vec<(&[u8], isize)> = rust.iter().map(|(k, v)| (k, *v)).collect();
    assert_eq!(collected.len(), count);
    for (i, (key, value)) in collected.into_iter().enumerate() {
        let c_key = &keys[i * stride..i * stride + lens[i]];
        assert_eq!(key, c_key, "hash key order at {i}");
        assert_eq!(value, vals[i], "hash value order at {i}");
    }
}
