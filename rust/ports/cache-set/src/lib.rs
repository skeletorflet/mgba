#![forbid(unsafe_code)]
//! Rust port of mGBA's cache set (`src/core/cache-set.c`).
//!
//! A cache set owns the map, bitmap and tile caches a renderer uses and forwards invalidation
//! notifications to all of them, in the same order as the C original: maps, then bitmaps, then
//! tiles for VRAM writes, and bitmaps then tiles for palette writes.
//!
//! The C struct only stores raw pointers to a shared VRAM buffer. The Rust map and bitmap caches
//! own their VRAM instead, so [`CacheSet::assign_vram`] copies the buffer into each of them; the
//! tile cache stores no VRAM at all and reads the buffer passed to its decode methods, using its
//! `tile_base` as the offset the C pointer carries.

use map_cache::map_cache::MapCache;
use map_cache::tile_cache::TileCache;
use mgba_bitmap_cache::BitmapCache;

/// Port of `struct mCacheSet`.
///
/// The vectors are public: renderers wire configurations and tile-cache pointers directly, just
/// as they do with the C vectors.
pub struct CacheSet {
    pub maps: Vec<MapCache>,
    pub bitmaps: Vec<BitmapCache>,
    pub tiles: Vec<TileCache>,
}

impl CacheSet {
    /// C `mCacheSetInit`.
    #[must_use]
    pub fn new(n_maps: usize, n_bitmaps: usize, n_tiles: usize) -> Self {
        Self {
            maps: (0..n_maps).map(|_| MapCache::new()).collect(),
            bitmaps: (0..n_bitmaps).map(|_| BitmapCache::new()).collect(),
            tiles: (0..n_tiles).map(|_| TileCache::new()).collect(),
        }
    }

    /// C `mCacheSetDeinit`.
    pub fn deinit(&mut self) {
        for map in &mut self.maps {
            map.deinit();
        }
        for bitmap in &mut self.bitmaps {
            bitmap.clear();
        }
        for tile in &mut self.tiles {
            tile.deinit();
        }
        self.maps.clear();
        self.bitmaps.clear();
        self.tiles.clear();
    }

    /// C `mCacheSetAssignVRAM`.
    ///
    /// The C version stores the pointer in every map and bitmap cache and stores `vram + tileBase`
    /// in every tile cache. Those ports own their VRAM, so the buffer is copied into each map and
    /// bitmap cache here; tile caches take the buffer at decode time and need no assignment.
    pub fn assign_vram(&mut self, vram: &[u8]) {
        for map in &mut self.maps {
            map.set_vram(vram.to_vec());
        }
        for bitmap in &mut self.bitmaps {
            bitmap.set_vram(vram.to_vec());
        }
    }

    /// C `mCacheSetWriteVRAM`.
    pub fn write_vram(&mut self, address: u32) {
        for map in &mut self.maps {
            map.write_vram(address);
        }
        for bitmap in &mut self.bitmaps {
            bitmap.write_vram(address);
        }
        for tile in &mut self.tiles {
            tile.write_vram(address);
        }
    }

    /// C `mCacheSetWritePalette`.
    pub fn write_palette(&mut self, entry: u32, color: u32) {
        for bitmap in &mut self.bitmaps {
            bitmap.write_palette(entry, color);
        }
        for tile in &mut self.tiles {
            tile.write_palette(entry, color);
        }
    }
}
