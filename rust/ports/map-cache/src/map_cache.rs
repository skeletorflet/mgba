//! Port of `src/core/map-cache.c`.

use crate::MColor;
use crate::tile_cache::{TileCache, TileCacheEntry};

/// `mMapCacheConfiguration` bitfield.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MapCacheConfiguration(u32);

impl MapCacheConfiguration {
    #[must_use]
    pub const fn new() -> Self {
        Self(0)
    }

    #[must_use]
    pub const fn should_store(self) -> bool {
        self.0 & 1 != 0
    }

    #[must_use]
    pub const fn with_should_store(mut self, value: bool) -> Self {
        if value {
            self.0 |= 1
        } else {
            self.0 &= !1
        }
        self
    }

    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }
}

/// `mMapCacheSystemInfo` bitfield.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MapCacheSystemInfo(u32);

impl MapCacheSystemInfo {
    #[must_use]
    pub const fn new() -> Self {
        Self(0)
    }

    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    #[must_use]
    pub const fn palette_bpp(self) -> u32 {
        self.0 & 0x3
    }

    #[must_use]
    pub const fn with_palette_bpp(mut self, value: u32) -> Self {
        self.0 = (self.0 & !0x3) | (value & 0x3);
        self
    }

    #[must_use]
    pub const fn palette_count(self) -> u32 {
        (self.0 >> 2) & 0xF
    }

    #[must_use]
    pub const fn with_palette_count(mut self, value: u32) -> Self {
        self.0 = (self.0 & !(0xF << 2)) | ((value & 0xF) << 2);
        self
    }

    #[must_use]
    pub const fn tiles_wide(self) -> u32 {
        (self.0 >> 8) & 0xF
    }

    #[must_use]
    pub const fn with_tiles_wide(mut self, value: u32) -> Self {
        self.0 = (self.0 & !(0xF << 8)) | ((value & 0xF) << 8);
        self
    }

    #[must_use]
    pub const fn tiles_high(self) -> u32 {
        (self.0 >> 12) & 0xF
    }

    #[must_use]
    pub const fn with_tiles_high(mut self, value: u32) -> Self {
        self.0 = (self.0 & !(0xF << 12)) | ((value & 0xF) << 12);
        self
    }

    #[must_use]
    pub const fn macro_tile_size(self) -> u32 {
        (self.0 >> 16) & 0x7F
    }

    #[must_use]
    pub const fn with_macro_tile_size(mut self, value: u32) -> Self {
        self.0 = (self.0 & !(0x7F << 16)) | ((value & 0x7F) << 16);
        self
    }

    #[must_use]
    pub const fn map_align(self) -> u32 {
        (self.0 >> 23) & 0x3
    }

    #[must_use]
    pub const fn with_map_align(mut self, value: u32) -> Self {
        self.0 = (self.0 & !(0x3 << 23)) | ((value & 0x3) << 23);
        self
    }

    #[must_use]
    pub const fn write_align(self) -> u32 {
        (self.0 >> 25) & 0x3
    }

    #[must_use]
    pub const fn with_write_align(mut self, value: u32) -> Self {
        self.0 = (self.0 & !(0x3 << 25)) | ((value & 0x3) << 25);
        self
    }
}

const FLAG_PALETTE_ID_MASK: u16 = 0xF;
const FLAG_VRAM_CLEAN: u16 = 1 << 4;
const FLAG_HMIRROR: u16 = 1 << 5;
const FLAG_VMIRROR: u16 = 1 << 6;
const FLAG_MIRROR_MASK: u16 = FLAG_HMIRROR | FLAG_VMIRROR;

#[must_use]
pub const fn flags_palette_id(flags: u16) -> u32 {
    (flags & FLAG_PALETTE_ID_MASK) as u32
}

#[must_use]
pub const fn flags_with_palette_id(flags: u16, value: u32) -> u16 {
    (flags & !FLAG_PALETTE_ID_MASK) | ((value as u16) & FLAG_PALETTE_ID_MASK)
}

#[must_use]
pub const fn flags_vram_clean(flags: u16) -> bool {
    flags & FLAG_VRAM_CLEAN != 0
}

#[must_use]
pub const fn flags_fill_vram_clean(flags: u16) -> u16 {
    flags | FLAG_VRAM_CLEAN
}

#[must_use]
pub const fn flags_clear_vram_clean(flags: u16) -> u16 {
    flags & !FLAG_VRAM_CLEAN
}

#[must_use]
pub const fn flags_h_mirror(flags: u16) -> bool {
    flags & FLAG_HMIRROR != 0
}

#[must_use]
pub const fn flags_v_mirror(flags: u16) -> bool {
    flags & FLAG_VMIRROR != 0
}

#[must_use]
pub const fn flags_with_h_mirror(flags: u16, value: bool) -> u16 {
    if value {
        flags | FLAG_HMIRROR
    } else {
        flags & !FLAG_HMIRROR
    }
}

#[must_use]
pub const fn flags_with_v_mirror(flags: u16, value: bool) -> u16 {
    if value {
        flags | FLAG_VMIRROR
    } else {
        flags & !FLAG_VMIRROR
    }
}

#[must_use]
pub const fn flags_mirror(flags: u16) -> u32 {
    ((flags & FLAG_MIRROR_MASK) >> 5) as u32
}

/// `mMapCacheEntry`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MapCacheEntry {
    pub vram_version: u32,
    pub tile_id: u16,
    pub flags: u16,
    pub tile_status: [TileCacheEntry; 16],
}

/// Callback matching `mMapCache::mapParser`; receives the system configuration the C callback
/// would read from the owning cache.
pub type MapParser = Box<dyn FnMut(&mut MapCacheEntry, &[u8], MapCacheSystemInfo)>;

/// Port of `struct mMapCache`.
pub struct MapCache {
    cache: Vec<MColor>,
    tile_cache: TileCache,
    status: Vec<MapCacheEntry>,

    vram: Vec<u8>,

    map_start: u32,
    map_size: u32,
    tile_start: u32,

    config: MapCacheConfiguration,
    sys_config: MapCacheSystemInfo,

    map_parser: Option<MapParser>,
}

impl Default for MapCache {
    fn default() -> Self {
        Self::new()
    }
}

impl MapCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            cache: Vec::new(),
            tile_cache: TileCache::new(),
            status: Vec::new(),
            vram: Vec::new(),
            map_start: 0,
            map_size: 0,
            tile_start: 0,
            config: MapCacheConfiguration::new(),
            sys_config: MapCacheSystemInfo::new(),
            map_parser: None,
        }
    }

    #[must_use]
    pub const fn config(&self) -> MapCacheConfiguration {
        self.config
    }

    #[must_use]
    pub const fn sys_config(&self) -> MapCacheSystemInfo {
        self.sys_config
    }

    #[must_use]
    pub const fn map_start(&self) -> u32 {
        self.map_start
    }

    #[must_use]
    pub const fn map_size(&self) -> u32 {
        self.map_size
    }

    #[must_use]
    pub const fn tile_start(&self) -> u32 {
        self.tile_start
    }

    pub const fn set_tile_start(&mut self, value: u32) {
        self.tile_start = value;
    }

    #[must_use]
    pub fn tile_cache(&self) -> &TileCache {
        &self.tile_cache
    }

    pub fn tile_cache_mut(&mut self) -> &mut TileCache {
        &mut self.tile_cache
    }

    #[must_use]
    pub fn vram(&self) -> &[u8] {
        &self.vram
    }

    pub fn vram_mut(&mut self) -> &mut [u8] {
        &mut self.vram
    }

    pub fn set_vram(&mut self, vram: Vec<u8>) {
        self.vram = vram;
    }

    pub fn set_map_parser<F>(&mut self, parser: F)
    where
        F: FnMut(&mut MapCacheEntry, &[u8], MapCacheSystemInfo) + 'static,
    {
        self.map_parser = Some(Box::new(parser));
    }

    #[must_use]
    pub fn cache(&self) -> &[MColor] {
        &self.cache
    }

    #[must_use]
    pub fn status(&self) -> &[MapCacheEntry] {
        &self.status
    }

    #[must_use]
    fn tile_count(&self) -> u32 {
        (1u32 << self.sys_config.tiles_wide()) * (1u32 << self.sys_config.tiles_high())
    }

    fn free_cache(&mut self) {
        self.cache = Vec::new();
        self.status = Vec::new();
    }

    fn redo_cache_size(&mut self) {
        if !self.config.should_store() {
            return;
        }

        let tiles = self.tile_count();
        self.cache = vec![0; (8 * 8 * tiles) as usize];
        self.status = vec![MapCacheEntry::default(); tiles as usize];
    }

    pub fn configure(&mut self, config: MapCacheConfiguration) {
        if config == self.config {
            return;
        }
        self.free_cache();
        self.config = config;
        self.redo_cache_size();
    }

    pub fn configure_system(&mut self, config: MapCacheSystemInfo) {
        if config == self.sys_config {
            return;
        }
        self.free_cache();
        self.sys_config = config;
        self.redo_cache_size();

        let map_size = self.tile_count();
        self.map_size = map_size << self.sys_config.map_align();
    }

    pub fn configure_map(&mut self, map_start: u32) {
        self.status.fill(MapCacheEntry::default());
        self.map_start = map_start;
    }

    pub fn deinit(&mut self) {
        self.free_cache();
    }

    pub fn write_vram(&mut self, address: u32) {
        if address >= self.map_start && address < self.map_start + self.map_size {
            let align = 1u32 << (self.sys_config.write_align() - self.sys_config.map_align());
            let address = (address - self.map_start) >> self.sys_config.map_align();
            let tile_count = self.map_size >> self.sys_config.map_align();

            for i in 0..align {
                if address + i >= tile_count {
                    break;
                }
                let status = &mut self.status[(address + i) as usize];
                status.vram_version = status.vram_version.wrapping_add(1);
                status.flags = flags_clear_vram_clean(status.flags);
                let palette_id = flags_palette_id(status.flags);
                status.tile_status[palette_id as usize].vram_clean = 0;
            }
        }
    }

    #[must_use]
    pub fn tile_id(&self, x: u32, y: u32) -> u32 {
        compute_tile_id(self.sys_config, x, y)
    }

    #[must_use]
    pub fn check_tile(&mut self, entry: &[MapCacheEntry], x: u32, y: u32) -> bool {
        let location = self.tile_id(x, y) as usize;
        let MapCache {
            status,
            vram,
            tile_cache,
            tile_start,
            ..
        } = self;
        let status = &mut status[location];
        if flags_vram_clean(status.flags) && *status == entry[location] {
            let mut tile_id = u32::from(status.tile_id) + *tile_start;
            if tile_id >= tile_cache.sys_config().max_tiles() {
                tile_id = 0;
            }
            let palette_id = flags_palette_id(status.flags);
            let tile = tile_cache.get_tile_if_dirty(
                vram,
                &mut status.tile_status[palette_id as usize..],
                tile_id,
                palette_id,
            );
            return tile.is_none();
        }
        false
    }

    pub fn clean_tile(&mut self, entry: &mut [MapCacheEntry], x: u32, y: u32) {
        let location = self.tile_id(x, y) as usize;
        let MapCache {
            cache,
            status,
            vram,
            tile_cache,
            map_start,
            tile_start,
            sys_config,
            map_parser,
            ..
        } = self;
        let status = &mut status[location];
        if !flags_vram_clean(status.flags) {
            status.flags = flags_fill_vram_clean(status.flags);
            parse_map(map_parser, status, vram, *map_start, location, *sys_config);
        }
        let mut tile_id = u32::from(status.tile_id) + *tile_start;
        if tile_id >= tile_cache.sys_config().max_tiles() {
            tile_id = 0;
        }
        let palette_id = flags_palette_id(status.flags);
        let mut tile =
            tile_cache.get_tile_if_dirty(vram, &mut status.tile_status, tile_id, palette_id);
        if tile.is_none() {
            if flags_vram_clean(status.flags) && *status == entry[location] {
                return;
            }
            tile = tile_cache.get_tile(vram, tile_id, palette_id);
        }

        let stride = (8usize) << sys_config.tiles_wide();
        let map_out = &mut cache[((y as usize) * stride + x as usize) * 8..];
        let tile = tile.expect("tile cache must return a tile for a supported BPP");
        clean_tile_pixels(tile, map_out, status.flags, stride);
        entry[location] = *status;
    }

    pub fn clean_row(&mut self, y: u32) {
        let MapCache {
            cache,
            status,
            vram,
            tile_cache,
            map_start,
            tile_start,
            sys_config,
            map_parser,
            ..
        } = self;
        let tiles_wide = 1u32 << sys_config.tiles_wide();
        let macro_tile = (1u32 << sys_config.macro_tile_size()) - 1;
        let stride = (8usize) << sys_config.tiles_wide();
        let mut location = 0u32;

        for x in 0..tiles_wide {
            if x & macro_tile == 0 {
                location = compute_tile_id(*sys_config, x, y);
            } else {
                location += 1;
            }
            let status = &mut status[location as usize];
            if !flags_vram_clean(status.flags) {
                status.flags = flags_fill_vram_clean(status.flags);
                parse_map(
                    map_parser,
                    status,
                    vram,
                    *map_start,
                    location as usize,
                    *sys_config,
                );
            }
            let mut tile_id = u32::from(status.tile_id) + *tile_start;
            if tile_id >= tile_cache.sys_config().max_tiles() {
                tile_id = 0;
            }
            let palette_id = flags_palette_id(status.flags);
            let tile = tile_cache
                .get_tile(vram, tile_id, palette_id)
                .expect("tile cache must return a tile for a supported BPP");
            let map_out = &mut cache[((y as usize) * stride + x as usize) * 8..];
            clean_tile_pixels(tile, map_out, status.flags, stride);
        }
    }

    #[must_use]
    pub fn get_row(&self, y: u32) -> &[MColor] {
        let stride = (8usize) << self.sys_config.tiles_wide();
        let start = (y as usize) * stride;
        &self.cache[start..start + stride]
    }
}

fn parse_map(
    map_parser: &mut Option<MapParser>,
    status: &mut MapCacheEntry,
    vram: &[u8],
    map_start: u32,
    location: usize,
    sys_config: MapCacheSystemInfo,
) {
    if let Some(parser) = map_parser.as_mut() {
        let offset = map_start as usize + (location << sys_config.map_align());
        parser(status, &vram[offset..], sys_config);
    }
}

fn compute_tile_id(sys_config: MapCacheSystemInfo, x: u32, y: u32) -> u32 {
    let tiles_wide = sys_config.tiles_wide();
    let tiles_high = sys_config.tiles_high();
    let stride = 1u32 << sys_config.macro_tile_size();
    let x = x & ((1u32 << tiles_wide) - 1);
    let y = y & ((1u32 << tiles_high) - 1);
    let x_major = x & !(stride - 1);
    let y_major = y >> sys_config.macro_tile_size();
    let x = x & (stride - 1);
    let y = y & (stride - 1);
    let y_major = y_major << tiles_wide;
    stride * (y + x_major + y_major) + x
}

fn clean_tile_pixels(tile: &[MColor], map_out: &mut [MColor], flags: u16, stride: usize) {
    match flags_mirror(flags) {
        0 => {
            for row in 0..8 {
                map_out[row * stride..row * stride + 8]
                    .copy_from_slice(&tile[row * 8..row * 8 + 8]);
            }
        }
        1 => {
            for y in 0..8 {
                for x in 0..8 {
                    map_out[y * stride + (7 - x)] = tile[y * 8 + x];
                }
            }
        }
        2 => {
            for row in 0..8 {
                let dest = 7 - row;
                map_out[dest * stride..dest * stride + 8]
                    .copy_from_slice(&tile[row * 8..row * 8 + 8]);
            }
        }
        3 => {
            for y in 0..8 {
                for x in 0..8 {
                    map_out[(7 - y) * stride + (7 - x)] = tile[y * 8 + x];
                }
            }
        }
        _ => {}
    }
}
