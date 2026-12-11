//! Differential tests for the cache set against `src/core/cache-set.c`.
//!
//! The oracle drives the real C cache set with the same random counts, configurations, VRAM and
//! palette writes, and buffer switches. Every observable piece of state is compared: map status
//! and decoded rows, bitmap status, palette, decoded rows and cache, and tile palette and decoded
//! tiles.

use std::ffi::c_void;

use cache_set::CacheSet;
use map_cache::color_from_555;
use map_cache::map_cache::{
    MapCacheConfiguration, MapCacheEntry, MapCacheSystemInfo, flags_with_h_mirror,
    flags_with_palette_id, flags_with_v_mirror,
};
use map_cache::tile_cache::{TileCacheConfiguration, TileCacheSystemInfo};
use mgba_bitmap_cache::{
    BitmapCacheEntry, sys_buffers, sys_height, sys_set_buffers, sys_set_entry_bpp, sys_set_height,
    sys_set_uses_palette, sys_set_width, sys_width,
};

unsafe extern "C" {
    fn oracle_cache_new(n_maps: usize, n_bitmaps: usize, n_tiles: usize) -> *mut c_void;
    fn oracle_cache_free(handle: *mut c_void);
    fn oracle_assign_vram(handle: *mut c_void, data: *const u8, length: usize);
    fn oracle_configure_map(
        handle: *mut c_void,
        index: i32,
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
    fn oracle_configure_bitmap(
        handle: *mut c_void,
        index: i32,
        config: u32,
        sys: u32,
        buffer: u32,
        bits_start0: u32,
        bits_start1: u32,
    );
    fn oracle_configure_tile(
        handle: *mut c_void,
        index: i32,
        config: u32,
        sys: u32,
        tile_base: u32,
        palette_base: u32,
    );
    fn oracle_set_bitmap_buffer(handle: *mut c_void, index: i32, buffer: u32);
    fn oracle_write_vram(handle: *mut c_void, address: u32, value: u8);
    fn oracle_write_palette(handle: *mut c_void, entry: u32, value: u16);

    fn oracle_map_status_size(handle: *const c_void, index: i32) -> u32;
    fn oracle_map_status_dump(handle: *const c_void, index: i32, out: *mut c_void);
    fn oracle_map_cache_count(handle: *const c_void, index: i32) -> u32;
    fn oracle_map_cache_dump(handle: *const c_void, index: i32, out: *mut u32);
    fn oracle_map_clean_row(handle: *mut c_void, index: i32, y: u32);
    fn oracle_map_row_dump(handle: *const c_void, index: i32, y: u32, out: *mut u32);
    fn oracle_map_start(handle: *const c_void, index: i32) -> u32;
    fn oracle_map_size(handle: *const c_void, index: i32) -> u32;

    fn oracle_bitmap_status_count(handle: *const c_void, index: i32) -> u32;
    fn oracle_bitmap_status_dump(handle: *const c_void, index: i32, out: *mut u32);
    fn oracle_bitmap_cache_count(handle: *const c_void, index: i32) -> u32;
    fn oracle_bitmap_cache_dump(handle: *const c_void, index: i32, out: *mut u32);
    fn oracle_bitmap_palette_count(handle: *const c_void, index: i32) -> u32;
    fn oracle_bitmap_palette_dump(handle: *const c_void, index: i32, out: *mut u32);
    fn oracle_bitmap_global_palette_version(handle: *const c_void, index: i32) -> u32;
    fn oracle_bitmap_clean_row(handle: *mut c_void, index: i32, y: u32);
    fn oracle_bitmap_row_dump(handle: *const c_void, index: i32, y: u32, out: *mut u32);

    fn oracle_tile_get(
        handle: *mut c_void,
        index: i32,
        tile_id: u32,
        palette_id: u32,
        out: *mut u32,
    ) -> i32;
    fn oracle_tile_palette_count(handle: *const c_void, index: i32) -> u32;
    fn oracle_tile_palette_dump(handle: *const c_void, index: i32, out: *mut u32);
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

    fn bool(&mut self) -> bool {
        self.next() & 1 != 0
    }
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
        entry.flags &= !0x0F;
        entry.flags &= !0x60;
    }
}

fn map_status_bytes(entries: &[MapCacheEntry]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(entries.len() * 200);
    for entry in entries {
        bytes.extend_from_slice(&entry.vram_version.to_le_bytes());
        bytes.extend_from_slice(&entry.tile_id.to_le_bytes());
        bytes.extend_from_slice(&entry.flags.to_le_bytes());
        for status in &entry.tile_status {
            bytes.extend_from_slice(&status.palette_version.to_le_bytes());
            bytes.extend_from_slice(&status.vram_version.to_le_bytes());
            bytes.push(status.vram_clean);
            bytes.push(status.palette_id);
            bytes.extend_from_slice(&status.padding.to_le_bytes());
        }
    }
    bytes
}

fn bitmap_status_fields(entries: &[BitmapCacheEntry]) -> Vec<u32> {
    let mut out = Vec::with_capacity(entries.len() * 3);
    for entry in entries {
        out.push(entry.palette_version);
        out.push(entry.vram_version);
        out.push(u32::from(entry.vram_clean));
    }
    out
}

fn random_vram(rng: &mut Rng) -> Vec<u8> {
    (0..VRAM_SIZE).map(|_| rng.next() as u8).collect()
}

fn random_system(rng: &mut Rng) -> u32 {
    let bpp = if rng.bool() { 4 } else { 3 };
    let sys = sys_set_entry_bpp(0, bpp);
    let sys = sys_set_uses_palette(sys, bpp == 3 && rng.bool());
    let sys = sys_set_width(sys, 1 + rng.range(32) as u32);
    let sys = sys_set_height(sys, 1 + rng.range(16) as u32);
    sys_set_buffers(sys, 1 + rng.range(2) as u32)
}

fn run_scenario(rng: &mut Rng, scenario: usize) {
    let n_maps = 1 + rng.range(3);
    let n_bitmaps = rng.range(3);
    let n_tiles = rng.range(3);

    let handle = unsafe { oracle_cache_new(n_maps, n_bitmaps, n_tiles) };
    let mut set = CacheSet::new(n_maps, n_bitmaps, n_tiles);

    let map_config = MapCacheConfiguration::new().with_should_store(true);
    let tile_config = TileCacheConfiguration::new().with_should_store(true);

    let mut bitmap_systems = Vec::with_capacity(n_bitmaps);

    for (i, map) in set.maps.iter_mut().enumerate() {
        let palette_bpp = 1 + rng.range(3) as u32;
        let palette_count = 1 + rng.range(3) as u32;
        let tiles_wide = 1 + rng.range(2) as u32;
        let tiles_high = 1 + rng.range(2) as u32;
        let macro_tile_size = rng.range(tiles_wide.min(tiles_high) as usize + 1) as u32;
        let map_align = rng.range(2) as u32;
        let write_align = map_align + rng.range(3) as u32;
        let map_sys = MapCacheSystemInfo::new()
            .with_palette_bpp(palette_bpp)
            .with_palette_count(palette_count)
            .with_tiles_wide(tiles_wide)
            .with_tiles_high(tiles_high)
            .with_macro_tile_size(macro_tile_size)
            .with_map_align(map_align)
            .with_write_align(write_align);

        let max_tiles = 512 + rng.range(512) as u32;
        let tile_sys = TileCacheSystemInfo::new()
            .with_palette_bpp(palette_bpp)
            .with_palette_count(palette_count)
            .with_max_tiles(max_tiles);

        let map_start = rng.range(0x1000) as u32;
        let tile_start = rng.range(128) as u32;
        let tile_base = rng.range(0x1000) as u32;
        let palette_base = rng.range(16) as u32;
        let parser_mode = rng.range(2) as u32;

        unsafe {
            oracle_configure_map(
                handle,
                i as i32,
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

        map.configure(map_config);
        map.configure_system(map_sys);
        map.set_map_parser(move |entry, vram, sys| parse_map(parser_mode, entry, vram, sys));
        map.set_tile_start(tile_start);
        map.configure_map(map_start);
        map.tile_cache_mut().configure(tile_config);
        map.tile_cache_mut()
            .configure_system(tile_sys, tile_base, palette_base);
    }

    for (i, bitmap) in set.bitmaps.iter_mut().enumerate() {
        let sys = random_system(rng);
        let buffers = sys_buffers(sys);
        let buffer = rng.range(buffers as usize) as u32;
        let bits_start0 = rng.range(0x1C000) as u32;
        let bits_start1 = rng.range(0x1C000) as u32;
        let config = 1;

        unsafe {
            oracle_configure_bitmap(
                handle,
                i as i32,
                config,
                sys,
                buffer,
                bits_start0,
                bits_start1,
            );
        }

        bitmap.configure(config);
        bitmap.configure_system(sys);
        bitmap.bits_start = [bits_start0, bits_start1];
        bitmap.buffer = buffer as u8;

        assert_eq!(bitmap.global_palette_version(), 0);
        bitmap_systems.push(sys);
    }

    for (i, tile) in set.tiles.iter_mut().enumerate() {
        let palette_bpp = 1 + rng.range(3) as u32;
        let palette_count = 1 + rng.range(3) as u32;
        let max_tiles = 256 + rng.range(256) as u32;
        let tile_sys = TileCacheSystemInfo::new()
            .with_palette_bpp(palette_bpp)
            .with_palette_count(palette_count)
            .with_max_tiles(max_tiles);
        let tile_base = rng.range(0x1000) as u32;
        let palette_base = rng.range(16) as u32;

        unsafe {
            oracle_configure_tile(
                handle,
                i as i32,
                tile_config.bits(),
                tile_sys.bits(),
                tile_base,
                palette_base,
            );
        }

        tile.configure(tile_config);
        tile.configure_system(tile_sys, tile_base, palette_base);
    }

    let mut vram = random_vram(rng);
    unsafe { oracle_assign_vram(handle, vram.as_ptr(), vram.len()) };
    set.assign_vram(&vram);

    for _ in 0..150 {
        match rng.range(5) {
            0 => {
                let address = rng.range(VRAM_SIZE) as u32;
                let value = rng.next() as u8;
                vram[address as usize] = value;
                unsafe { oracle_write_vram(handle, address, value) };
                set.write_vram(address);
            }
            1 => {
                let entry = rng.range(4096) as u32;
                let value = rng.next() as u16;
                unsafe { oracle_write_palette(handle, entry, value) };
                set.write_palette(entry, color_from_555(value));
            }
            2 if n_bitmaps > 0 => {
                let i = rng.range(n_bitmaps);
                let buffers = sys_buffers(bitmap_systems[i]);
                let buffer = rng.range(buffers as usize) as u32;
                set.bitmaps[i].buffer = buffer as u8;
                unsafe { oracle_set_bitmap_buffer(handle, i as i32, buffer) };
            }
            3 => {
                vram = random_vram(rng);
                unsafe { oracle_assign_vram(handle, vram.as_ptr(), vram.len()) };
                set.assign_vram(&vram);
            }
            _ => {
                let address = rng.range(VRAM_SIZE) as u32;
                let value = rng.next() as u8;
                vram[address as usize] = value;
                unsafe { oracle_write_vram(handle, address, value) };
                set.write_vram(address);
                let entry = rng.range(512) as u32;
                let value = rng.next() as u16;
                unsafe { oracle_write_palette(handle, entry, value) };
                set.write_palette(entry, color_from_555(value));
            }
        }
    }

    // Reassign the current buffer so the ports' owned copies see the final contents before the
    // decoded rows are compared.
    unsafe { oracle_assign_vram(handle, vram.as_ptr(), vram.len()) };
    set.assign_vram(&vram);

    for (i, map) in set.maps.iter_mut().enumerate() {
        let sys = map.sys_config();
        let width = 8usize << sys.tiles_wide();
        let clean_rows = 1u32 << sys.tiles_high();
        let pixel_rows = 8u32 << sys.tiles_high();

        assert_eq!(
            map.map_start(),
            unsafe { oracle_map_start(handle, i as i32) },
            "map start mismatch in scenario {scenario}, map {i}"
        );
        assert_eq!(
            map.map_size(),
            unsafe { oracle_map_size(handle, i as i32) },
            "map size mismatch in scenario {scenario}, map {i}"
        );

        for y in 0..clean_rows {
            map.clean_row(y);
            unsafe { oracle_map_clean_row(handle, i as i32, y) };
        }
        for y in 0..pixel_rows {
            let mut c_row = vec![0u32; width];
            unsafe { oracle_map_row_dump(handle, i as i32, y, c_row.as_mut_ptr()) };
            assert_eq!(
                map.get_row(y),
                c_row.as_slice(),
                "map row mismatch in scenario {scenario}, map {i}, row {y}"
            );
        }

        let status_size = unsafe { oracle_map_status_size(handle, i as i32) } as usize;
        assert_eq!(status_size, map.status().len() * 200);
        let mut c_status = vec![0u8; status_size];
        unsafe { oracle_map_status_dump(handle, i as i32, c_status.as_mut_ptr().cast()) };
        assert_eq!(
            map_status_bytes(map.status()),
            c_status,
            "map status mismatch in scenario {scenario}, map {i}"
        );

        let cache_count = unsafe { oracle_map_cache_count(handle, i as i32) } as usize;
        assert_eq!(map.cache().len(), cache_count);
        let mut c_cache = vec![0u32; cache_count];
        unsafe { oracle_map_cache_dump(handle, i as i32, c_cache.as_mut_ptr()) };
        assert_eq!(
            map.cache(),
            c_cache.as_slice(),
            "map cache mismatch in scenario {scenario}, map {i}"
        );
    }

    for (i, bitmap) in set.bitmaps.iter_mut().enumerate() {
        let width = sys_width(bitmap.sys);
        let height = sys_height(bitmap.sys);
        let buffers = sys_buffers(bitmap.sys);

        let mut entries = vec![BitmapCacheEntry::default(); (height * buffers) as usize];
        for y in 0..height {
            bitmap.clean_row(&mut entries, y);
            unsafe { oracle_bitmap_clean_row(handle, i as i32, y) };
            let mut c_row = vec![0u32; width as usize];
            unsafe { oracle_bitmap_row_dump(handle, i as i32, y, c_row.as_mut_ptr()) };
            assert_eq!(
                bitmap.get_row(y),
                c_row.as_slice(),
                "bitmap row mismatch in scenario {scenario}, bitmap {i}, row {y}"
            );
        }

        let status_count = unsafe { oracle_bitmap_status_count(handle, i as i32) } as usize;
        assert_eq!(bitmap.status().len(), status_count);
        let mut c_status = vec![0u32; status_count * 3];
        unsafe { oracle_bitmap_status_dump(handle, i as i32, c_status.as_mut_ptr()) };
        assert_eq!(
            bitmap_status_fields(bitmap.status()),
            c_status,
            "bitmap status mismatch in scenario {scenario}, bitmap {i}"
        );

        let palette_count = unsafe { oracle_bitmap_palette_count(handle, i as i32) } as usize;
        assert_eq!(bitmap.palette().len(), palette_count);
        let mut c_palette = vec![0u32; palette_count];
        unsafe { oracle_bitmap_palette_dump(handle, i as i32, c_palette.as_mut_ptr()) };
        assert_eq!(
            bitmap.palette(),
            c_palette.as_slice(),
            "bitmap palette mismatch in scenario {scenario}, bitmap {i}"
        );
        assert_eq!(
            bitmap.global_palette_version(),
            unsafe { oracle_bitmap_global_palette_version(handle, i as i32) },
            "bitmap palette version mismatch in scenario {scenario}, bitmap {i}"
        );

        let cache_count = unsafe { oracle_bitmap_cache_count(handle, i as i32) } as usize;
        assert_eq!(bitmap.cache().len(), cache_count);
        let mut c_cache = vec![0u32; cache_count];
        unsafe { oracle_bitmap_cache_dump(handle, i as i32, c_cache.as_mut_ptr()) };
        assert_eq!(
            bitmap.cache(),
            c_cache.as_slice(),
            "bitmap cache mismatch in scenario {scenario}, bitmap {i}"
        );
    }

    for (i, tile) in set.tiles.iter_mut().enumerate() {
        let sys = tile.sys_config();
        let palettes = 1u32 << sys.palette_count();
        let max_tiles = sys.max_tiles();

        let palette_count = unsafe { oracle_tile_palette_count(handle, i as i32) } as usize;
        assert_eq!(tile.get_palette(0).len(), palette_count);
        let mut c_palette = vec![0u32; palette_count];
        unsafe { oracle_tile_palette_dump(handle, i as i32, c_palette.as_mut_ptr()) };
        assert_eq!(
            tile.get_palette(0),
            c_palette.as_slice(),
            "tile palette mismatch in scenario {scenario}, tile {i}"
        );

        for _ in 0..40 {
            let tile_id = rng.range(max_tiles as usize) as u32;
            let palette_id = rng.range(palettes as usize) as u32;
            let mut c_tile = [0u32; 64];
            let present = unsafe {
                oracle_tile_get(handle, i as i32, tile_id, palette_id, c_tile.as_mut_ptr())
            } != 0;
            match tile.get_tile(&vram, tile_id, palette_id) {
                Some(colors) => {
                    assert!(present, "tile unexpectedly absent in scenario {scenario}");
                    assert_eq!(
                        colors,
                        &c_tile[..],
                        "tile mismatch in scenario {scenario}, tile {i}, id {tile_id}, palette {palette_id}"
                    );
                }
                None => assert!(!present, "tile unexpectedly present in scenario {scenario}"),
            }
        }
    }

    set.deinit();
    assert!(set.maps.is_empty());
    assert!(set.bitmaps.is_empty());
    assert!(set.tiles.is_empty());
    unsafe { oracle_cache_free(handle) };
}

#[test]
fn differential() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for scenario in 0..8 {
        run_scenario(&mut rng, scenario);
    }
}
