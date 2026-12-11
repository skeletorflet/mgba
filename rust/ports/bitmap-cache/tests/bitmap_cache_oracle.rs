//! Differential tests for the bitmap cache against `src/core/bitmap-cache.c`.

use std::ffi::c_void;

use mgba_bitmap_cache::{
    BitmapCache, BitmapCacheEntry, config_should_store, sys_buffers, sys_entry_bpp, sys_height,
    sys_set_buffers, sys_set_entry_bpp, sys_set_height, sys_set_uses_palette, sys_set_width,
    sys_uses_palette, sys_width,
};

unsafe extern "C" {
    fn oracle_bitmap_new() -> *mut c_void;
    fn oracle_bitmap_free(handle: *mut c_void);
    fn oracle_bitmap_configure(handle: *mut c_void, config: u32);
    fn oracle_bitmap_configure_system(handle: *mut c_void, config: u32);
    fn oracle_bitmap_set_buffer(handle: *mut c_void, buffer: u8);
    fn oracle_bitmap_set_bits_start(handle: *mut c_void, index: i32, address: u32);
    fn oracle_bitmap_set_vram(handle: *mut c_void, data: *const u8, length: usize);
    fn oracle_bitmap_write_vram(handle: *mut c_void, address: u32);
    fn oracle_bitmap_write_palette(handle: *mut c_void, entry: u32, color: u32);
    fn oracle_bitmap_clean_row(handle: *mut c_void, y: u32);
    fn oracle_bitmap_check_row(handle: *mut c_void, y: u32) -> i32;
    fn oracle_bitmap_get_row(handle: *mut c_void, y: u32, out: *mut u32);
    fn oracle_bitmap_width(handle: *mut c_void) -> u32;
    fn oracle_bitmap_height(handle: *mut c_void) -> u32;
    fn oracle_bitmap_buffers(handle: *mut c_void) -> u32;
    fn oracle_bitmap_entry_bpp(handle: *mut c_void) -> u32;
    fn oracle_bitmap_uses_palette(handle: *mut c_void) -> i32;
    fn oracle_bitmap_should_store(handle: *mut c_void) -> i32;
    fn oracle_bitmap_bits_size(handle: *mut c_void) -> u32;
    fn oracle_bitmap_stride(handle: *mut c_void) -> u32;
    fn oracle_bitmap_global_palette_version(handle: *mut c_void) -> u32;
    fn oracle_bitmap_cache_dump(handle: *mut c_void, out: *mut u32) -> usize;
    fn oracle_bitmap_status_dump(handle: *mut c_void, out: *mut u32) -> usize;
    fn oracle_bitmap_entries_dump(handle: *mut c_void, out: *mut u32) -> usize;
    fn oracle_bitmap_palette_dump(handle: *mut c_void, out: *mut u32) -> usize;
    fn oracle_bitmap_entries_count(handle: *mut c_void) -> usize;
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

    fn bool(&mut self) -> bool {
        self.next() & 1 != 0
    }
}

fn random_system(rng: &mut Rng) -> u32 {
    let bpp = if rng.bool() { 4 } else { 3 };
    let sys = sys_set_entry_bpp(0, bpp);
    let sys = sys_set_uses_palette(sys, bpp == 3 && rng.bool());
    let sys = sys_set_width(sys, 1 + rng.range(32) as u32);
    let sys = sys_set_height(sys, 1 + rng.range(16) as u32);
    sys_set_buffers(sys, 1 + rng.range(2) as u32)
}

fn entry_dump(entries: &[BitmapCacheEntry]) -> Vec<u32> {
    let mut out = Vec::with_capacity(entries.len() * 3);
    for entry in entries {
        out.push(entry.palette_version);
        out.push(entry.vram_version);
        out.push(entry.vram_clean as u32);
    }
    out
}

fn compare(cache: &BitmapCache, oracle: *mut c_void, entries: &[BitmapCacheEntry], palette: bool) {
    unsafe {
        assert_eq!(oracle_bitmap_width(oracle), sys_width(cache.sys));
        assert_eq!(oracle_bitmap_height(oracle), sys_height(cache.sys));
        assert_eq!(oracle_bitmap_buffers(oracle), sys_buffers(cache.sys));
        assert_eq!(oracle_bitmap_entry_bpp(oracle), sys_entry_bpp(cache.sys));
        assert_eq!(
            oracle_bitmap_uses_palette(oracle) != 0,
            sys_uses_palette(cache.sys)
        );
        assert_eq!(
            oracle_bitmap_should_store(oracle) != 0,
            config_should_store(cache.config)
        );
        assert_eq!(oracle_bitmap_bits_size(oracle), cache.bits_size());
        assert_eq!(oracle_bitmap_stride(oracle), cache.stride());
        assert_eq!(
            oracle_bitmap_global_palette_version(oracle),
            cache.global_palette_version()
        );

        let mut cache_buffer = vec![0u32; cache.cache().len().max(1)];
        let count = oracle_bitmap_cache_dump(oracle, cache_buffer.as_mut_ptr());
        assert_eq!(count, cache.cache().len());
        assert_eq!(&cache_buffer[..count], cache.cache());

        let mut status_buffer = vec![0u32; cache.status().len() * 3 + 1];
        let count = oracle_bitmap_status_dump(oracle, status_buffer.as_mut_ptr());
        assert_eq!(count, cache.status().len());
        assert_eq!(&status_buffer[..count * 3], entry_dump(cache.status()));

        let oracle_count = oracle_bitmap_entries_count(oracle);
        assert_eq!(oracle_count, entries.len());
        let mut entries_buffer = vec![0u32; entries.len() * 3 + 1];
        let count = oracle_bitmap_entries_dump(oracle, entries_buffer.as_mut_ptr());
        assert_eq!(count, entries.len());
        assert_eq!(&entries_buffer[..count * 3], entry_dump(entries));

        if palette {
            let mut palette_buffer = vec![0u32; cache.palette().len().max(1)];
            let count = oracle_bitmap_palette_dump(oracle, palette_buffer.as_mut_ptr());
            assert_eq!(count, cache.palette().len());
            assert_eq!(&palette_buffer[..count], cache.palette());
        }
    }
}

fn set_system(
    cache: &mut BitmapCache,
    oracle: *mut c_void,
    entries: &mut Vec<BitmapCacheEntry>,
    sys: u32,
) {
    let changed = sys != cache.sys;
    cache.configure_system(sys);
    unsafe { oracle_bitmap_configure_system(oracle, sys) };
    if changed {
        let count = sys_height(sys) as usize * sys_buffers(sys) as usize;
        *entries = vec![BitmapCacheEntry::default(); count];
        cache.buffer = 0;
        unsafe { oracle_bitmap_set_buffer(oracle, 0) };
    }
}

#[test]
fn bitmap_cache_matches_c() {
    for seed in 0..24u64 {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
        let oracle = unsafe { oracle_bitmap_new() };
        let mut cache = BitmapCache::new();

        let sys = random_system(&mut rng);
        let mut entries = Vec::new();
        set_system(&mut cache, oracle, &mut entries, sys);

        let config = u32::from(rng.bool());
        cache.configure(config);
        unsafe { oracle_bitmap_configure(oracle, config) };

        let bits_start = [rng.range(0x4000) as u32, rng.range(0x4000) as u32];
        for (index, address) in bits_start.iter().enumerate() {
            cache.bits_start[index] = *address;
            unsafe { oracle_bitmap_set_bits_start(oracle, index as i32, *address) };
        }

        let vram: Vec<u8> = (0..0x8000).map(|_| rng.next() as u8).collect();
        cache.set_vram(vram.clone());
        unsafe { oracle_bitmap_set_vram(oracle, vram.as_ptr(), vram.len()) };

        compare(&cache, oracle, &entries, true);

        for _ in 0..250 {
            let width = sys_width(cache.sys) as usize;
            let height = sys_height(cache.sys) as usize;
            let buffers = sys_buffers(cache.sys) as usize;
            let store = config_should_store(cache.config);
            let mut palette = false;

            match rng.range(20) {
                0..=3 => {
                    if store {
                        let address = rng.range(0x8000) as u32;
                        cache.write_vram(address);
                        unsafe { oracle_bitmap_write_vram(oracle, address) };
                    }
                }
                4..=6 => {
                    if store {
                        let max = 1usize << (1usize << sys_entry_bpp(cache.sys));
                        let entry = if rng.range(4) == 0 {
                            (max + rng.range(16)) as u32
                        } else {
                            rng.range(max) as u32
                        };
                        let color = rng.next();
                        cache.write_palette(entry, color);
                        unsafe { oracle_bitmap_write_palette(oracle, entry, color) };
                        palette = true;
                    }
                }
                7..=12 => {
                    let y = rng.range(height) as u32;
                    cache.clean_row(&mut entries, y);
                    unsafe { oracle_bitmap_clean_row(oracle, y) };
                    if store {
                        let mut row = vec![0u32; width];
                        unsafe { oracle_bitmap_get_row(oracle, y, row.as_mut_ptr()) };
                        assert_eq!(cache.get_row(y), row.as_slice());
                    }
                }
                13..=15 => {
                    let y = rng.range(height) as u32;
                    let rust = cache.check_row(&entries, y);
                    let c = unsafe { oracle_bitmap_check_row(oracle, y) } != 0;
                    assert_eq!(rust, c, "check_row({y}) differs (seed {seed})");
                }
                16..=17 => {
                    let buffer = rng.range(buffers) as u8;
                    cache.buffer = buffer;
                    unsafe { oracle_bitmap_set_buffer(oracle, buffer) };
                }
                18 => {
                    let config = u32::from(rng.bool());
                    cache.configure(config);
                    unsafe { oracle_bitmap_configure(oracle, config) };
                    palette = true;
                }
                _ => {
                    let newsys = random_system(&mut rng);
                    set_system(&mut cache, oracle, &mut entries, newsys);
                    let address = rng.range(0x4000) as u32;
                    cache.bits_start[0] = address;
                    unsafe { oracle_bitmap_set_bits_start(oracle, 0, address) };
                    let address = rng.range(0x4000) as u32;
                    cache.bits_start[1] = address;
                    unsafe { oracle_bitmap_set_bits_start(oracle, 1, address) };
                    palette = true;
                }
            }

            compare(&cache, oracle, &entries, palette);
        }

        unsafe { oracle_bitmap_free(oracle) };
    }
}
