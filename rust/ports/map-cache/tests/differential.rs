use std::ffi::c_void;

use map_cache::color_from_555;
use map_cache::map_cache::{
    MapCache, MapCacheConfiguration, MapCacheEntry, MapCacheSystemInfo, flags_with_h_mirror,
    flags_with_palette_id, flags_with_v_mirror,
};
use map_cache::tile_cache::{TileCacheConfiguration, TileCacheEntry, TileCacheSystemInfo};

unsafe extern "C" {
    fn oracle_map_new() -> *mut c_void;
    fn oracle_map_free(handle: *mut c_void);

    fn oracle_configure(
        handle: *const c_void,
        map_config: u32,
        map_sys: u32,
        map_start: u32,
        tile_start: u32,
        tile_config: u32,
        tile_sys: u32,
        tile_base: u32,
        palette_base: u32,
        parser_mode: i32,
    );
    fn oracle_write_vram(handle: *mut c_void, address: u32, value: u8);
    fn oracle_write_palette(handle: *mut c_void, entry: u32, value: u16);
    fn oracle_clean_tile(handle: *mut c_void, x: u32, y: u32);
    fn oracle_check_tile(handle: *mut c_void, x: u32, y: u32) -> i32;
    fn oracle_clean_row(handle: *mut c_void, y: u32);
    fn oracle_tile_id(handle: *const c_void, x: u32, y: u32) -> u32;
    fn oracle_map_start(handle: *const c_void) -> u32;
    fn oracle_map_size(handle: *const c_void) -> u32;
    fn oracle_map_cache_count(handle: *const c_void) -> u32;
    fn oracle_map_status_size(handle: *const c_void) -> u32;
    fn oracle_dump_cache(handle: *const c_void, out: *mut u32, count: u32);
    fn oracle_dump_status(handle: *const c_void, out: *mut c_void);
    fn oracle_dump_entries(handle: *const c_void, out: *mut c_void);
    fn oracle_get_row(handle: *const c_void, y: u32, out: *mut u32, count: u32);
}

const VRAM_SIZE: usize = 0x20000;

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

fn entry_bytes(entries: &[MapCacheEntry]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(entries.len() * 200);
    for entry in entries {
        bytes.extend_from_slice(&entry.vram_version.to_le_bytes());
        bytes.extend_from_slice(&entry.tile_id.to_le_bytes());
        bytes.extend_from_slice(&entry.flags.to_le_bytes());
        for status in &entry.tile_status {
            push_tile_status(&mut bytes, status);
        }
    }
    bytes
}

fn push_tile_status(bytes: &mut Vec<u8>, status: &TileCacheEntry) {
    bytes.extend_from_slice(&status.palette_version.to_le_bytes());
    bytes.extend_from_slice(&status.vram_version.to_le_bytes());
    bytes.push(status.vram_clean);
    bytes.push(status.palette_id);
    bytes.extend_from_slice(&status.padding.to_le_bytes());
}

fn dump_rust_entries(entries: &[MapCacheEntry]) -> Vec<u8> {
    entry_bytes(entries)
}

fn dump_c_entries(handle: *const c_void, size: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; size];
    unsafe { oracle_dump_entries(handle, bytes.as_mut_ptr().cast()) };
    bytes
}

fn dump_c_status(handle: *const c_void, size: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; size];
    unsafe { oracle_dump_status(handle, bytes.as_mut_ptr().cast()) };
    bytes
}

fn dump_c_cache(handle: *const c_void, count: usize) -> Vec<u32> {
    let mut colors = vec![0u32; count];
    unsafe { oracle_dump_cache(handle, colors.as_mut_ptr(), count as u32) };
    colors
}

fn parse_map(mode: u32, entry: &mut MapCacheEntry, vram: &[u8], sys_config: MapCacheSystemInfo) {
    let mask = (1u32 << sys_config.palette_count()) - 1;
    if mode == 0 {
        let map = u16::from_le_bytes([vram[0], vram[1]]);
        entry.tile_id = map & 0x3FF;
        entry.flags = flags_with_palette_id(entry.flags, (u32::from(map >> 12) & 0xF) & mask);
        entry.flags = flags_with_h_mirror(entry.flags, map & 0x0400 != 0);
        entry.flags = flags_with_v_mirror(entry.flags, map & 0x0800 != 0);
    } else {
        entry.tile_id = u16::from(vram[0]);
        entry.flags &= !0xF;
        entry.flags &= !0x60;
    }
}

#[test]
fn differential_map_cache() {
    let handle = unsafe { oracle_map_new() };
    assert!(!handle.is_null());

    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut map = MapCache::new();
    map.set_vram(vec![0; VRAM_SIZE]);

    for iteration in 0..200 {
        let tiles_wide = 3 + rng.range(3) as u32;
        let tiles_high = 3 + rng.range(3) as u32;
        let macro_limit = tiles_wide.min(tiles_high);
        let macro_tile_size = 2 + rng.range((macro_limit - 1) as usize) as u32;
        let map_align = rng.range(3) as u32;
        let write_align = map_align + rng.range((4 - map_align) as usize) as u32;
        let palette_bpp = 1 + rng.range(3) as u32;
        let palette_count = rng.range(4) as u32;

        let map_sys = MapCacheSystemInfo::new()
            .with_palette_bpp(palette_bpp)
            .with_palette_count(palette_count)
            .with_tiles_wide(tiles_wide)
            .with_tiles_high(tiles_high)
            .with_macro_tile_size(macro_tile_size)
            .with_map_align(map_align)
            .with_write_align(write_align);

        let max_tiles = 128 + rng.range(897) as u32;
        let tile_sys = TileCacheSystemInfo::new()
            .with_palette_bpp(palette_bpp)
            .with_palette_count(palette_count)
            .with_max_tiles(max_tiles);

        let map_start = rng.range(0x3000) as u32;
        let tile_start = rng.range(1025) as u32;
        let tile_base = rng.range(0x2001) as u32;
        let palette_base = rng.range(17) as u32;
        let parser_mode = rng.range(2) as u32;

        let map_config = MapCacheConfiguration::new().with_should_store(true);
        let tile_config = TileCacheConfiguration::new().with_should_store(true);

        unsafe {
            oracle_configure(
                handle,
                map_config.bits(),
                map_sys.bits(),
                map_start,
                tile_start,
                tile_config.bits(),
                tile_sys.bits(),
                tile_base,
                palette_base,
                parser_mode as i32,
            );
        }

        map.set_map_parser(move |entry, vram, sys_config| {
            parse_map(parser_mode, entry, vram, sys_config);
        });
        map.configure(map_config);
        map.configure_system(map_sys);
        map.set_tile_start(tile_start);
        map.configure_map(map_start);
        map.tile_cache_mut().configure(tile_config);
        map.tile_cache_mut()
            .configure_system(tile_sys, tile_base, palette_base);

        let tiles_wide_count = 1u32 << tiles_wide;
        let tiles_high_count = 1u32 << tiles_high;
        let tiles = (tiles_wide_count * tiles_high_count) as usize;
        let mut entries = vec![MapCacheEntry::default(); tiles];

        assert_eq!(map.map_start(), unsafe { oracle_map_start(handle) });
        assert_eq!(map.map_size(), unsafe { oracle_map_size(handle) });
        assert_eq!(map.map_size(), tiles as u32 * (1 << map_align));

        let entries_per_palette = 1u32 << (1u32 << palette_bpp);
        let palettes = 1u32 << palette_count;
        let palette_limit = entries_per_palette * palettes;
        let map_start_now = map.map_start();
        let map_size_now = map.map_size();

        for _ in 0..120 {
            match rng.range(6) {
                0 => {
                    let address = match rng.range(4) {
                        0 => map_start_now + rng.range(map_size_now as usize + 32) as u32,
                        1 => tile_base + rng.range(0x4000) as u32,
                        _ => rng.range(VRAM_SIZE) as u32,
                    };
                    let value = rng.next() as u8;
                    map.vram_mut()[address as usize] = value;
                    unsafe { oracle_write_vram(handle, address, value) };
                    map.write_vram(address);
                    map.tile_cache_mut().write_vram(address);
                }
                1 => {
                    let entry = rng.range((palette_limit + 16) as usize) as u32;
                    let value = rng.next() as u16;
                    map.tile_cache_mut()
                        .write_palette(entry, color_from_555(value));
                    unsafe { oracle_write_palette(handle, entry, value) };
                }
                2 => {
                    let x = rng.range(tiles_wide_count as usize) as u32;
                    let y = rng.range(tiles_high_count as usize) as u32;
                    map.clean_tile(&mut entries, x, y);
                    unsafe { oracle_clean_tile(handle, x, y) };
                }
                3 => {
                    let x = rng.range(tiles_wide_count as usize) as u32;
                    let y = rng.range(tiles_high_count as usize) as u32;
                    let rust = map.check_tile(&entries, x, y);
                    let c = unsafe { oracle_check_tile(handle, x, y) } != 0;
                    assert_eq!(rust, c, "check_tile mismatch at iteration {iteration}");
                }
                4 => {
                    let y = rng.range(tiles_high_count as usize) as u32;
                    map.clean_row(y);
                    unsafe { oracle_clean_row(handle, y) };
                }
                _ => {
                    let x = rng.next();
                    let y = rng.next();
                    assert_eq!(
                        map.tile_id(x, y),
                        unsafe { oracle_tile_id(handle, x, y) },
                        "tile id mismatch at iteration {iteration}"
                    );
                }
            }
        }

        let status_size = tiles * 200;
        assert_eq!(
            unsafe { oracle_map_status_size(handle) } as usize,
            status_size
        );

        let rust_status = entry_bytes(map.status());
        let c_status = dump_c_status(handle, status_size);
        assert_eq!(
            rust_status, c_status,
            "status mismatch at iteration {iteration}"
        );

        let rust_entries = dump_rust_entries(&entries);
        let c_entries = dump_c_entries(handle, rust_entries.len());
        assert_eq!(
            rust_entries, c_entries,
            "entry mismatch at iteration {iteration}"
        );

        let cache_count = unsafe { oracle_map_cache_count(handle) } as usize;
        assert_eq!(cache_count, tiles * 64);
        assert_eq!(map.cache().len(), cache_count);
        let rust_cache: Vec<u8> = map
            .cache()
            .iter()
            .flat_map(|color| color.to_le_bytes())
            .collect();
        let c_cache = dump_c_cache(handle, cache_count);
        let c_cache_bytes: Vec<u8> = c_cache
            .iter()
            .flat_map(|color| color.to_le_bytes())
            .collect();
        if rust_cache != c_cache_bytes {
            let index = rust_cache
                .iter()
                .zip(&c_cache_bytes)
                .position(|(a, b)| a != b)
                .unwrap();
            panic!(
                "cache mismatch at iteration {iteration}: color {} rust={:#010x} c={:#010x}",
                index / 4,
                c_cache[index / 4],
                map.cache()[index / 4]
            );
        }

        for row in 0..(8u32 << tiles_high) {
            let stride = 8usize << tiles_wide;
            let mut c_row = vec![0u32; stride];
            unsafe { oracle_get_row(handle, row, c_row.as_mut_ptr(), stride as u32) };
            assert_eq!(
                map.get_row(row),
                c_row.as_slice(),
                "row mismatch at iteration {iteration}, row {row}"
            );
        }
    }

    unsafe { oracle_map_free(handle) };
}
