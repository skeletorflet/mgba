//! Port of `src/gb/renderers/cache-set.c`.
//!
//! The GB cache-set configures one shared tile cache and two map caches (background and window)
//! for accelerated renderers, and chooses the DMG/CGB map parser from LCDC. The C implementation
//! hands the map caches a pointer to `cache->tiles[0]`; the Rust map cache owns its tile cache, so
//! this port configures and invalidates each map's own tile cache instead, keeping the observable
//! cache behaviour (tile ids, mirror flags, palette ids and decoded pixels) identical.
//!
//! The software renderer never reads these caches; it only forwards writes to them in C, and here
//! the machine drives [`GbVideoCache`] directly.

use cache_set::CacheSet;
use map_cache::map_cache::{
    MapCache, MapCacheEntry, MapCacheSystemInfo, flags_with_h_mirror, flags_with_palette_id,
    flags_with_v_mirror,
};
use map_cache::tile_cache::{TileCacheConfiguration, TileCacheSystemInfo};

use crate::color::from_555;
use crate::registers::{
    GB_REG_LCDC, GbModel, lcdc_tile_data, lcdc_tile_map, lcdc_window_tile_map, obj_bank,
    obj_cgb_palette, obj_x_flip, obj_y_flip,
};
use crate::renderer::{GB_BASE_MAP, GB_SIZE_MAP};

/// Port of `struct mCacheSet` configured by `GBVideoCacheInit`.
pub struct GbVideoCache {
    /// `struct mCacheSet`: two map caches, no bitmaps, one tile cache.
    pub cache: CacheSet,
}

#[derive(Clone, Copy)]
enum Parser {
    Dmg0,
    Dmg1,
    Cgb0,
    Cgb1,
}

impl Default for GbVideoCache {
    fn default() -> Self {
        Self::new()
    }
}

impl GbVideoCache {
    /// `GBVideoCacheInit`.
    #[must_use]
    pub fn new() -> Self {
        let mut cache = CacheSet::new(2, 0, 1);
        let config = TileCacheConfiguration::new().with_should_store(false);
        let mut sysconfig = TileCacheSystemInfo::new();
        // `mTileCacheSystemInfoSetPaletteBPP(1)`: 2^(2^1) = 4 entries.
        sysconfig = sysconfig.with_palette_bpp(1);
        // `mTileCacheSystemInfoSetPaletteCount(4)`: 16 palettes.
        sysconfig = sysconfig.with_palette_count(4);
        // `mTileCacheSystemInfoSetMaxTiles(1024)`.
        sysconfig = sysconfig.with_max_tiles(1024);

        for map in &mut cache.maps {
            let tile_cache = map.tile_cache_mut();
            tile_cache.configure_system(sysconfig, 0, 0);
            tile_cache.configure(config);
        }
        let tile_cache = &mut cache.tiles[0];
        tile_cache.configure_system(sysconfig, 0, 0);
        tile_cache.configure(config);

        Self { cache }
    }

    /// `GBVideoCacheAssociate`.
    ///
    /// The C version stores the VRAM pointer, installs itself on the renderer and seeds the 64
    /// palette entries; the renderer-installation seam belongs to the machine. The Rust map cache
    /// owns its VRAM, so the buffer is copied in; callers mirror later writes through
    /// [`Self::write_vram`].
    pub fn associate(&mut self, vram: &[u8], palette: &[u16], model: GbModel, lcdc: u8) {
        self.cache.assign_vram(vram);
        for (i, &value) in palette.iter().take(64).enumerate() {
            self.write_palette(i as u32, from_555(value));
        }

        let mut sysconfig = MapCacheSystemInfo::new().with_palette_count(0);
        if model >= GbModel::CGB {
            sysconfig = MapCacheSystemInfo::new().with_palette_count(2);
        }
        for map in &mut self.cache.maps {
            map.configure_system(sysconfig);
        }

        self.write_video_register(GB_REG_LCDC, lcdc);
    }

    /// `GBVideoCacheWriteVideoRegister`.
    pub fn write_video_register(&mut self, address: u16, value: u8) {
        if address != GB_REG_LCDC {
            return;
        }

        // `mMapCacheSystemInfoIsPaletteCount` is the masked field, not a boolean.
        let palette_count = self.cache.maps[0].sys_config().palette_count();
        let parser = match (lcdc_tile_data(value), palette_count != 0) {
            (true, false) => Parser::Dmg0,
            (true, true) => Parser::Cgb0,
            (false, false) => Parser::Dmg1,
            (false, true) => Parser::Cgb1,
        };
        let mut tile_start = 0u32;
        let mut map_start = GB_BASE_MAP as u32;
        let mut window_start = GB_BASE_MAP as u32;
        if lcdc_tile_map(value) {
            map_start += GB_SIZE_MAP as u32;
        }
        if lcdc_window_tile_map(value) {
            window_start += GB_SIZE_MAP as u32;
        }
        if !lcdc_tile_data(value) {
            tile_start = 0x80;
        }

        let sysconfig = MapCacheSystemInfo::new()
            .with_palette_count(palette_count)
            .with_macro_tile_size(5)
            .with_palette_bpp(1)
            .with_map_align(0)
            .with_write_align(0)
            .with_tiles_high(5)
            .with_tiles_wide(5);

        for (index, start) in [(0usize, map_start), (1, window_start)] {
            let map = &mut self.cache.maps[index];
            install_parser(map, parser);
            map.set_tile_start(tile_start);
            map.configure_system(sysconfig);
            map.configure_map(start);
        }
    }

    /// `mCacheSetWriteVRAM`, including the map-owned tile caches.
    pub fn write_vram(&mut self, address: u16) {
        self.cache.write_vram(u32::from(address));
        for map in &mut self.cache.maps {
            map.tile_cache_mut().write_vram(u32::from(address));
        }
    }

    /// `mCacheSetWritePalette`, including the map-owned tile caches.
    pub fn write_palette(&mut self, entry: u32, color: u32) {
        self.cache.write_palette(entry, color);
        for map in &mut self.cache.maps {
            map.tile_cache_mut().write_palette(entry, color);
        }
    }
}

fn install_parser(map: &mut MapCache, parser: Parser) {
    match parser {
        Parser::Dmg0 => map.set_map_parser(map_parser_dmg0),
        Parser::Dmg1 => map.set_map_parser(map_parser_dmg1),
        Parser::Cgb0 => map.set_map_parser(map_parser_cgb0),
        Parser::Cgb1 => map.set_map_parser(map_parser_cgb1),
    }
}

fn set_parser_flags(entry: &mut MapCacheEntry, attr: u8) {
    entry.flags = flags_with_h_mirror(entry.flags, obj_x_flip(attr));
    entry.flags = flags_with_v_mirror(entry.flags, obj_y_flip(attr));
    entry.flags = flags_with_palette_id(entry.flags, u32::from(obj_cgb_palette(attr)));
}

fn map_parser_dmg0(entry: &mut MapCacheEntry, vram: &[u8], _: MapCacheSystemInfo) {
    entry.tile_id = u16::from(vram[0]);
    entry.flags = flags_with_palette_id(
        flags_with_v_mirror(flags_with_h_mirror(entry.flags, false), false),
        0,
    );
}

fn map_parser_dmg1(entry: &mut MapCacheEntry, vram: &[u8], _: MapCacheSystemInfo) {
    entry.tile_id = u16::from(vram[0] as i8 as u8).wrapping_add(128);
    entry.flags = flags_with_palette_id(
        flags_with_v_mirror(flags_with_h_mirror(entry.flags, false), false),
        0,
    );
}

fn map_parser_cgb0(entry: &mut MapCacheEntry, vram: &[u8], _: MapCacheSystemInfo) {
    let attr = vram[0x2000];
    entry.tile_id = u16::from(vram[0]) + u16::from(obj_bank(attr)) * 512;
    set_parser_flags(entry, attr);
}

fn map_parser_cgb1(entry: &mut MapCacheEntry, vram: &[u8], _: MapCacheSystemInfo) {
    let attr = vram[0x2000];
    entry.tile_id = u16::from(vram[0] as i8 as u8)
        .wrapping_add(128)
        .wrapping_add(u16::from(obj_bank(attr)) * 512);
    set_parser_flags(entry, attr);
}
