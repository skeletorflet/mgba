//! Port of `src/core/tile-cache.c`.

use crate::MColor;

/// `mTileCacheConfiguration` bitfield.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileCacheConfiguration(u32);

impl TileCacheConfiguration {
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

/// `mTileCacheSystemInfo` bitfield.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileCacheSystemInfo(u32);

impl TileCacheSystemInfo {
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
    pub const fn max_tiles(self) -> u32 {
        (self.0 >> 16) & 0x1FFF
    }

    #[must_use]
    pub const fn with_max_tiles(mut self, value: u32) -> Self {
        self.0 = (self.0 & !(0x1FFF << 16)) | ((value & 0x1FFF) << 16);
        self
    }
}

/// `mTileCacheEntry`, including the explicit padding member.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileCacheEntry {
    pub palette_version: u32,
    pub vram_version: u32,
    pub vram_clean: u8,
    pub palette_id: u8,
    pub padding: u16,
}

/// Port of `struct mTileCache`.
///
/// The C struct holds a pointer to VRAM; this port takes the VRAM slice in the methods that
/// need it instead, using `tile_base` as the offset the C pointer carries.
pub struct TileCache {
    cache: Vec<MColor>,
    status: Vec<TileCacheEntry>,
    global_palette_version: Vec<u32>,

    tile_base: u32,
    palette_base: u32,
    entries_per_tile: u32,
    bpp: u32,

    palette: Vec<MColor>,
    temporary_tile: [MColor; 64],

    config: TileCacheConfiguration,
    sys_config: TileCacheSystemInfo,
}

impl Default for TileCache {
    fn default() -> Self {
        Self::new()
    }
}

impl TileCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            cache: Vec::new(),
            status: Vec::new(),
            global_palette_version: Vec::new(),
            tile_base: 0,
            palette_base: 0,
            entries_per_tile: 0,
            bpp: 0,
            palette: Vec::new(),
            temporary_tile: [0; 64],
            config: TileCacheConfiguration::new(),
            sys_config: TileCacheSystemInfo::new(),
        }
    }

    #[must_use]
    pub const fn config(&self) -> TileCacheConfiguration {
        self.config
    }

    #[must_use]
    pub const fn sys_config(&self) -> TileCacheSystemInfo {
        self.sys_config
    }

    #[must_use]
    pub const fn tile_base(&self) -> u32 {
        self.tile_base
    }

    #[must_use]
    pub const fn palette_base(&self) -> u32 {
        self.palette_base
    }

    #[must_use]
    pub const fn bpp(&self) -> u32 {
        self.bpp
    }

    fn free_cache(&mut self) {
        self.cache = Vec::new();
        self.status = Vec::new();
        self.global_palette_version = Vec::new();
        self.palette = Vec::new();
    }

    fn redo_cache_size(&mut self) {
        if !self.config.should_store() {
            return;
        }

        let palette_bpp = self.sys_config.palette_bpp();
        let palette_count = self.sys_config.palette_count();
        self.bpp = palette_bpp;
        let entries_per_palette = 1u32 << (1u32 << palette_bpp);
        let palettes = 1u32 << palette_count;
        self.entries_per_tile = palettes;
        let tiles = self.sys_config.max_tiles();
        self.cache = vec![0; (64 * tiles * palettes) as usize];
        self.status = vec![TileCacheEntry::default(); (tiles * palettes) as usize];
        self.global_palette_version = vec![0; palettes as usize];
        self.palette = vec![0; (palettes * entries_per_palette) as usize];
    }

    pub fn configure(&mut self, config: TileCacheConfiguration) {
        if self.config == config {
            return;
        }
        self.free_cache();
        self.config = config;
        self.redo_cache_size();
    }

    pub fn configure_system(
        &mut self,
        config: TileCacheSystemInfo,
        tile_base: u32,
        palette_base: u32,
    ) {
        self.free_cache();
        self.sys_config = config;
        self.tile_base = tile_base;
        self.palette_base = palette_base;
        self.redo_cache_size();
    }

    pub fn deinit(&mut self) {
        self.free_cache();
    }

    pub fn write_vram(&mut self, address: u32) {
        if address < self.tile_base {
            return;
        }
        let address = address - self.tile_base;
        let shift = self.bpp + 3;
        let count = self.entries_per_tile;
        let index = address >> shift;
        if index >= self.sys_config.max_tiles() {
            return;
        }
        let base = (index * count) as usize;
        for status in &mut self.status[base..base + count as usize] {
            status.vram_clean = 0;
            status.vram_version = status.vram_version.wrapping_add(1);
        }
    }

    pub fn write_palette(&mut self, entry: u32, color: MColor) {
        if entry < self.palette_base {
            return;
        }
        let entry = entry - self.palette_base;
        let entries_per_palette = 1u32 << (1u32 << self.bpp);
        let max_entry = entries_per_palette * self.entries_per_tile;
        if entry >= max_entry {
            return;
        }
        self.palette[entry as usize] = color;
        let palette = (entry >> (1u32 << self.bpp)) as usize;
        self.global_palette_version[palette] = self.global_palette_version[palette].wrapping_add(1);
    }

    fn tile_slice(&self, tile_id: u32, palette_id: u32) -> &[MColor] {
        if self.config.should_store() {
            let tiles = self.sys_config.max_tiles();
            let index = ((tile_id + palette_id * tiles) << 6) as usize;
            &self.cache[index..index + 64]
        } else {
            &self.temporary_tile
        }
    }

    fn regenerate(&mut self, vram: &[u8], tile_id: u32, palette_id: u32, bpp: u32) {
        let Self {
            cache,
            palette,
            temporary_tile,
            config,
            sys_config,
            tile_base,
            ..
        } = self;
        let tile: &mut [MColor] = if config.should_store() {
            let tiles = sys_config.max_tiles();
            let index = ((tile_id + palette_id * tiles) << 6) as usize;
            &mut cache[index..index + 64]
        } else {
            temporary_tile
        };
        let base = *tile_base as usize;
        match bpp {
            1 => regenerate_tile4(vram, base, palette, tile, tile_id, palette_id),
            2 => regenerate_tile16(vram, base, palette, tile, tile_id, palette_id),
            3 => regenerate_tile256(vram, base, palette, tile, tile_id, palette_id),
            _ => tile.fill(0),
        }
    }

    fn desired_status(&self, index: usize, palette_id: u32) -> TileCacheEntry {
        TileCacheEntry {
            palette_version: self.global_palette_version[palette_id as usize],
            vram_version: self.status[index].vram_version,
            vram_clean: 1,
            palette_id: palette_id as u8,
            padding: 0,
        }
    }

    #[must_use]
    pub fn get_tile(&mut self, vram: &[u8], tile_id: u32, palette_id: u32) -> Option<&[MColor]> {
        let count = self.entries_per_tile;
        let index = (tile_id * count + palette_id) as usize;
        let desired = self.desired_status(index, palette_id);
        let bpp = self.bpp;
        if !self.config.should_store() || self.status[index] != desired {
            match bpp {
                0 => return None,
                1..=3 => self.regenerate(vram, tile_id, palette_id, bpp),
                _ => return None,
            }
            self.status[index] = desired;
        }
        Some(self.tile_slice(tile_id, palette_id))
    }

    #[must_use]
    pub fn get_tile_if_dirty(
        &mut self,
        vram: &[u8],
        entry: &mut [TileCacheEntry],
        tile_id: u32,
        palette_id: u32,
    ) -> Option<&[MColor]> {
        let count = self.entries_per_tile;
        let index = (tile_id * count + palette_id) as usize;
        let desired = self.desired_status(index, palette_id);
        let bpp = self.bpp;
        let mut dirty = false;
        if self.status[index] != desired {
            match bpp {
                0 => return None,
                1..=3 => self.regenerate(vram, tile_id, palette_id, bpp),
                _ => return None,
            }
            self.status[index] = desired;
            dirty = true;
        }
        if self.status[index] != entry[palette_id as usize] {
            entry[palette_id as usize] = self.status[index];
            dirty = true;
        }
        if dirty {
            Some(self.tile_slice(tile_id, palette_id))
        } else {
            None
        }
    }

    #[must_use]
    pub fn get_palette(&self, palette_id: u32) -> &[MColor] {
        let start = (palette_id << (1u32 << self.bpp)) as usize;
        &self.palette[start..]
    }

    #[must_use]
    pub fn get_vram<'a>(&self, vram: &'a [u8], tile_id: u32) -> Option<&'a [u8]> {
        if tile_id >= self.sys_config.max_tiles() {
            return None;
        }
        let address = self.tile_base + (tile_id << (self.bpp + 3));
        Some(&vram[address as usize..])
    }
}

fn read_u32(vram: &[u8], index: usize) -> u32 {
    u32::from_le_bytes([
        vram[index],
        vram[index + 1],
        vram[index + 2],
        vram[index + 3],
    ])
}

fn store_pixel(
    tile: &mut [MColor],
    palette: &[MColor],
    palette_offset: usize,
    index: usize,
    pixel: usize,
) {
    let color = palette[palette_offset + pixel];
    tile[index] = if pixel != 0 {
        color | 0xFF00_0000
    } else {
        color
    };
}

fn regenerate_tile4(
    vram: &[u8],
    base: usize,
    palette: &[MColor],
    tile: &mut [MColor],
    tile_id: u32,
    palette_id: u32,
) {
    let mut start = base + ((tile_id as usize) << 4);
    let palette_offset = (palette_id as usize) << 2;
    for row in 0..8 {
        let lower = vram[start];
        let upper = vram[start + 1];
        start += 2;
        for x in 0..8 {
            let shift = 7 - x;
            let pixel = (((upper >> shift) & 1) << 1) | ((lower >> shift) & 1);
            store_pixel(tile, palette, palette_offset, row * 8 + x, pixel as usize);
        }
    }
}

fn regenerate_tile16(
    vram: &[u8],
    base: usize,
    palette: &[MColor],
    tile: &mut [MColor],
    tile_id: u32,
    palette_id: u32,
) {
    let mut start = base + ((tile_id as usize) << 5);
    let palette_offset = (palette_id as usize) << 4;
    for row in 0..8 {
        let line = read_u32(vram, start);
        start += 4;
        for x in 0..8 {
            let pixel = ((line >> (4 * x)) & 0xF) as usize;
            store_pixel(tile, palette, palette_offset, row * 8 + x, pixel);
        }
    }
}

fn regenerate_tile256(
    vram: &[u8],
    base: usize,
    palette: &[MColor],
    tile: &mut [MColor],
    tile_id: u32,
    palette_id: u32,
) {
    let mut start = base + ((tile_id as usize) << 6);
    let palette_offset = (palette_id as usize) << 8;
    for row in 0..8 {
        for half in 0..2 {
            let line = read_u32(vram, start);
            start += 4;
            for x in 0..4 {
                let pixel = ((line >> (8 * x)) & 0xFF) as usize;
                store_pixel(tile, palette, palette_offset, row * 8 + half * 4 + x, pixel);
            }
        }
    }
}
