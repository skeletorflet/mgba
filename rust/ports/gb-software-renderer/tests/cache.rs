//! Structural checks for the GB cache-set port (`src/gb/renderers/cache-set.c`).
//!
//! The software renderer never consults these caches, so there is no pixel oracle for them. The
//! tests pin the cache-set's observable configuration (the values the C code programs through the
//! `mTileCacheSystemInfo` / `mMapCacheSystemInfo` bitfields), the DMG/CGB parser selection, and the
//! decoded pixels produced by each map parser.

use gb_software_renderer::cache::GbVideoCache;
use gb_software_renderer::from_555;
use gb_software_renderer::{GB_REG_LCDC, GbModel};
use map_cache::map_cache::{
    MapCacheConfiguration, flags_h_mirror, flags_palette_id, flags_v_mirror,
};
use map_cache::tile_cache::TileCacheConfiguration;

#[test]
fn init_configures_one_tile_cache_and_two_maps() {
    let cache = GbVideoCache::new();
    assert_eq!(cache.cache.maps.len(), 2);
    assert_eq!(cache.cache.bitmaps.len(), 0);
    assert_eq!(cache.cache.tiles.len(), 1);

    for map in &cache.cache.maps {
        let tile = map.tile_cache();
        assert_eq!(tile.sys_config().palette_bpp(), 1);
        assert_eq!(tile.sys_config().palette_count(), 4);
        assert_eq!(tile.sys_config().max_tiles(), 1024);
        assert!(!tile.config().should_store());
        assert_eq!(tile.tile_base(), 0);
        assert_eq!(tile.palette_base(), 0);
    }
}

#[test]
fn associate_and_register_configuration() {
    let vram = vec![0u8; 0x4000];
    let mut palette = vec![0u16; 64];
    palette[0] = 0x7FFF;
    palette[1] = 0x56B5;

    let mut cache = GbVideoCache::new();
    cache.associate(&vram, &palette, GbModel::DMG, 0x91);

    {
        let map = &cache.cache.maps[0];
        assert_eq!(map.map_start(), 0x1800);
        assert_eq!(map.tile_start(), 0);
        let sys = map.sys_config();
        assert_eq!(sys.palette_count(), 0);
        assert_eq!(sys.palette_bpp(), 1);
        assert_eq!(sys.tiles_wide(), 5);
        assert_eq!(sys.tiles_high(), 5);
        assert_eq!(sys.macro_tile_size(), 5);
        assert_eq!(sys.map_align(), 0);
        assert_eq!(sys.write_align(), 0);
    }

    // Both tile-map select bits move the background and window map bases.
    cache.write_video_register(GB_REG_LCDC, 0x80 | 0x10 | 0x08 | 0x40);
    assert_eq!(cache.cache.maps[0].map_start(), 0x1C00);
    assert_eq!(cache.cache.maps[1].map_start(), 0x1C00);

    // Signed tile data selects the 0x80 tile start.
    cache.write_video_register(GB_REG_LCDC, 0x80);
    assert_eq!(cache.cache.maps[0].tile_start(), 0x80);
    assert_eq!(cache.cache.maps[1].tile_start(), 0x80);

    // CGB association keeps the palette count the parser selection keys off.
    let mut cache = GbVideoCache::new();
    cache.associate(&vram, &palette, GbModel::CGB, 0x91);
    let map = &cache.cache.maps[0];
    assert_eq!(map.sys_config().palette_count(), 2);
    assert_eq!(map.sys_config().palette_bpp(), 1);
    assert_eq!(map.map_start(), 0x1800);
    assert_eq!(map.tile_start(), 0);
}

fn configure_store(cache: &mut GbVideoCache) {
    for map in &mut cache.cache.maps {
        map.tile_cache_mut()
            .configure(TileCacheConfiguration::new().with_should_store(true));
        map.configure(MapCacheConfiguration::new().with_should_store(true));
    }
}

fn tile_pixels(cache: &mut GbVideoCache) -> Vec<u32> {
    cache.cache.maps[0].clean_row(0);
    cache.cache.maps[0].cache().to_vec()
}

const RED: u32 = from_555(0x001F);

#[test]
fn dmg_unsigned_parser_decodes_tile_data() {
    let mut vram = vec![0u8; 0x4000];
    vram[0x1800] = 0; // map entry -> tile 0
    vram[0x0000] = 0xFF; // lower plane sets every low bit -> colour 1
    vram[0x0001] = 0x00;
    let palette = vec![0u16; 64];

    let mut cache = GbVideoCache::new();
    cache.associate(&vram, &palette, GbModel::DMG, 0x91);
    configure_store(&mut cache);
    cache.write_palette(1, RED);

    let pixels = tile_pixels(&mut cache);
    assert_eq!(pixels[0], RED | 0xFF00_0000);
}

#[test]
fn dmg_signed_parser_adds_128_to_tile_id() {
    let mut vram = vec![0u8; 0x4000];
    vram[0x1800] = 0; // signed 0 -> tile 128
    // Signed tile 0 plus the 0x80 tile start selects tile id 256 (offset 0x1000).
    vram[256 * 16] = 0xFF;
    vram[256 * 16 + 1] = 0x00;
    let palette = vec![0u16; 64];

    let mut cache = GbVideoCache::new();
    // LCDC without the tile-data bit selects the signed parser.
    cache.associate(&vram, &palette, GbModel::DMG, 0x81);
    configure_store(&mut cache);
    cache.write_palette(1, RED);

    let pixels = tile_pixels(&mut cache);
    assert_eq!(pixels[0], RED | 0xFF00_0000);
}

#[test]
fn cgb_parser_uses_attribute_bank_flip_and_palette() {
    let mut vram = vec![0u8; 0x4000];
    vram[0x1800] = 0; // tile 0
    // Attribute map for the 0x1800 tile map lives at 0x1800 + 0x2000.
    vram[0x3800] = 0x08 | 0x20 | 0x40 | 3; // bank 1, x/y flip, palette 3
    vram[0x2000] = 0xFF; // bank-1 tile 0 (tile id 512)
    vram[0x2001] = 0x00;
    let palette = vec![0u16; 64];

    let mut cache = GbVideoCache::new();
    cache.associate(&vram, &palette, GbModel::CGB, 0x91);
    configure_store(&mut cache);
    cache.write_palette(3 * 4 + 1, RED);

    let pixels = tile_pixels(&mut cache);
    // With both mirrors set, the tile's top-left pixel is written to the bottom-right of the
    // 8x8 block at map cell (0, 0): row 7 of the 256-pixel map stride.
    assert_eq!(pixels[7 * 256 + 7], RED | 0xFF00_0000);
    let status = cache.cache.maps[0].status();
    assert_eq!(status[0].tile_id, 512);
    assert!(flags_h_mirror(status[0].flags));
    assert!(flags_v_mirror(status[0].flags));
    assert_eq!(flags_palette_id(status[0].flags), 3);
}

#[test]
fn write_vram_invalidates_the_window_map_too() {
    let vram = vec![0u8; 0x4000];
    let palette = vec![0u16; 64];
    let mut cache = GbVideoCache::new();
    cache.associate(&vram, &palette, GbModel::DMG, 0x91);
    configure_store(&mut cache);

    let index = (0x1900 - 0x1800) as usize;
    let before: Vec<_> = cache
        .cache
        .maps
        .iter()
        .map(|map| map.status()[index].vram_version)
        .collect();
    cache.write_vram(0x1900);
    for (map, &version) in cache.cache.maps.iter().zip(&before) {
        assert_eq!(map.status()[index].vram_version, version.wrapping_add(1));
        assert!(!map_cache::map_cache::flags_vram_clean(
            map.status()[index].flags
        ));
    }
}
