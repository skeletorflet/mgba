#![forbid(unsafe_code)]
//! Idiomatic Rust port of mGBA's bitmap cache (`src/core/bitmap-cache.c`).
//!
//! The cache keeps decoded rows of a bitmap background, one per scanline and video buffer, and
//! invalidates them when VRAM or the palette changes. The C original only stores rows when the
//! `ShouldStore` configuration bit is set, so allocations match that rule.
//!
//! Configuration values use the same bit layout as the C bitfields:
//!
//! * `BitmapCacheConfiguration`: bit 0 is `ShouldStore`.
//! * `SystemInfo`: bits 0..3 `EntryBPP`, bit 3 `UsesPalette`, bits 4..14 `Width`,
//!   bits 14..24 `Height`, bits 24..26 `Buffers`.

/// C `mBitmapCacheConfiguration`.
pub type Configuration = u32;
/// C `mBitmapCacheSystemInfo`.
pub type SystemInfo = u32;

const CONFIG_SHOULD_STORE: u32 = 1 << 0;

const SYS_ENTRY_BPP_START: u32 = 0;
const SYS_ENTRY_BPP_BITS: u32 = 3;
const SYS_USES_PALETTE: u32 = 3;
const SYS_WIDTH_START: u32 = 4;
const SYS_WIDTH_BITS: u32 = 10;
const SYS_HEIGHT_START: u32 = 14;
const SYS_HEIGHT_BITS: u32 = 10;
const SYS_BUFFERS_START: u32 = 24;
const SYS_BUFFERS_BITS: u32 = 2;

const fn get_bits(value: u32, start: u32, bits: u32) -> u32 {
    (value >> start) & ((1 << bits) - 1)
}

const fn set_bits(value: u32, start: u32, bits: u32, field: u32) -> u32 {
    let mask = ((1 << bits) - 1) << start;
    (value & !mask) | ((field << start) & mask)
}

/// Returns whether the configuration has `ShouldStore` set.
pub const fn config_should_store(config: Configuration) -> bool {
    config & CONFIG_SHOULD_STORE != 0
}

/// Returns the entry bit depth (3 for 8bpp, 4 for 15bpp).
pub const fn sys_entry_bpp(sys: SystemInfo) -> u32 {
    get_bits(sys, SYS_ENTRY_BPP_START, SYS_ENTRY_BPP_BITS)
}

/// Returns whether the bitmap uses a palette.
pub const fn sys_uses_palette(sys: SystemInfo) -> bool {
    sys & (1 << SYS_USES_PALETTE) != 0
}

/// Returns the row width in pixels.
pub const fn sys_width(sys: SystemInfo) -> u32 {
    get_bits(sys, SYS_WIDTH_START, SYS_WIDTH_BITS)
}

/// Returns the height in rows.
pub const fn sys_height(sys: SystemInfo) -> u32 {
    get_bits(sys, SYS_HEIGHT_START, SYS_HEIGHT_BITS)
}

/// Returns the number of video buffers.
pub const fn sys_buffers(sys: SystemInfo) -> u32 {
    get_bits(sys, SYS_BUFFERS_START, SYS_BUFFERS_BITS)
}

/// Returns a copy of `sys` with the entry bit depth replaced.
pub const fn sys_set_entry_bpp(sys: SystemInfo, bpp: u32) -> SystemInfo {
    set_bits(sys, SYS_ENTRY_BPP_START, SYS_ENTRY_BPP_BITS, bpp)
}

/// Returns a copy of `sys` with the palette flag replaced.
pub const fn sys_set_uses_palette(sys: SystemInfo, uses_palette: bool) -> SystemInfo {
    if uses_palette {
        sys | (1 << SYS_USES_PALETTE)
    } else {
        sys & !(1 << SYS_USES_PALETTE)
    }
}

/// Returns a copy of `sys` with the width replaced.
pub const fn sys_set_width(sys: SystemInfo, width: u32) -> SystemInfo {
    set_bits(sys, SYS_WIDTH_START, SYS_WIDTH_BITS, width)
}

/// Returns a copy of `sys` with the height replaced.
pub const fn sys_set_height(sys: SystemInfo, height: u32) -> SystemInfo {
    set_bits(sys, SYS_HEIGHT_START, SYS_HEIGHT_BITS, height)
}

/// Returns a copy of `sys` with the buffer count replaced.
pub const fn sys_set_buffers(sys: SystemInfo, buffers: u32) -> SystemInfo {
    set_bits(sys, SYS_BUFFERS_START, SYS_BUFFERS_BITS, buffers)
}

/// Converts a 15-bit BGR555 value to the 32-bit `0x00BBGGRR` format.
///
/// Mirrors `mColorFrom555` from `mgba-util/image.h` for the default 32-bit `mColor`.
pub const fn color_from_555(value: u16) -> u32 {
    let value = value as u32;
    let mut color =
        ((value & 0x1F) << 3) | (((value >> 5) & 0x1F) << 11) | (((value >> 10) & 0x1F) << 19);
    color |= (color >> 5) & 0x0007_0707;
    color
}

/// C `struct mBitmapCacheEntry`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BitmapCacheEntry {
    pub palette_version: u32,
    pub vram_version: u32,
    pub vram_clean: u8,
}

/// C `struct mBitmapCache`.
pub struct BitmapCache {
    cache: Vec<u32>,
    status: Vec<BitmapCacheEntry>,

    global_palette_version: u32,

    vram: Vec<u8>,
    palette: Vec<u32>,

    bits_size: u32,
    /// VRAM base addresses for the two video buffers, as in C.
    pub bits_start: [u32; 2],
    stride: u32,
    /// Active video buffer. Kept in sync by the core when a frame is displayed.
    pub buffer: u8,

    pub config: Configuration,
    pub sys: SystemInfo,
}

impl Default for BitmapCache {
    fn default() -> Self {
        Self::new()
    }
}

impl BitmapCache {
    /// C `mBitmapCacheInit`.
    pub fn new() -> Self {
        Self {
            cache: Vec::new(),
            status: Vec::new(),
            global_palette_version: 0,
            vram: Vec::new(),
            palette: Vec::new(),
            bits_size: 0,
            bits_start: [0; 2],
            stride: 0,
            buffer: 0,
            config: 0,
            sys: 0,
        }
    }

    /// Releases the cached rows, status entries and palette, like `_freeCache`.
    ///
    /// Configuration fields are left untouched, as in C.
    pub fn clear(&mut self) {
        self.cache = Vec::new();
        self.status = Vec::new();
        self.palette = Vec::new();
    }

    /// C `mBitmapCacheConfigure`.
    pub fn configure(&mut self, config: Configuration) {
        if config == self.config {
            return;
        }
        self.clear();
        self.config = config;
        self.redo_cache_size();
    }

    /// C `mBitmapCacheConfigureSystem`.
    pub fn configure_system(&mut self, sys: SystemInfo) {
        if sys == self.sys {
            return;
        }
        self.clear();
        self.sys = sys;
        self.redo_cache_size();

        let mut stride = sys_width(sys) as usize;
        let mut size = stride * sys_height(sys) as usize;
        let bpe = sys_entry_bpp(sys);
        if bpe > 3 {
            size <<= bpe - 3;
            stride <<= bpe - 3;
        } else {
            size >>= 3 - bpe;
            stride >>= 3 - bpe;
        }
        self.bits_size = size as u32;
        self.stride = stride as u32;
    }

    /// Sets the VRAM contents the cache decodes from.
    ///
    /// The C struct stores a borrowed pointer assigned by the core; idiomatic Rust owns the
    /// buffer instead. The core calls this whenever the backing VRAM changes.
    pub fn set_vram(&mut self, vram: Vec<u8>) {
        self.vram = vram;
    }

    pub fn vram(&self) -> &[u8] {
        &self.vram
    }

    /// Raw cache rows, `width * height * buffers` entries when allocated.
    pub fn cache(&self) -> &[u32] {
        &self.cache
    }

    /// Internal status entries, `height * buffers` entries when allocated.
    pub fn status(&self) -> &[BitmapCacheEntry] {
        &self.status
    }

    /// Palette entries, `1 << (1 << EntryBPP)` when allocated.
    pub fn palette(&self) -> &[u32] {
        &self.palette
    }

    pub fn global_palette_version(&self) -> u32 {
        self.global_palette_version
    }

    pub fn bits_size(&self) -> u32 {
        self.bits_size
    }

    pub fn stride(&self) -> u32 {
        self.stride
    }

    fn redo_cache_size(&mut self) {
        if !config_should_store(self.config) {
            return;
        }

        let height = sys_height(self.sys) as usize;
        let width = sys_width(self.sys) as usize;
        let buffers = sys_buffers(self.sys) as usize;
        let size = height * buffers;
        self.cache = vec![0; width * size];
        self.status = vec![BitmapCacheEntry::default(); size];
        if sys_uses_palette(self.sys) {
            self.palette = vec![0; 1usize << (1usize << sys_entry_bpp(self.sys))];
        } else {
            self.palette = Vec::new();
        }
    }

    /// C `mBitmapCacheWriteVRAM`.
    pub fn write_vram(&mut self, address: u32) {
        let buffers = sys_buffers(self.sys);
        for i in 0..buffers {
            let start = self.bits_start[i as usize];
            if address < start {
                continue;
            }
            let mut offset = address - start;
            if offset >= self.bits_size {
                continue;
            }
            offset /= self.stride;
            offset *= buffers;
            offset += self.buffer as u32;
            let entry = &mut self.status[offset as usize];
            entry.vram_clean = 0;
            entry.vram_version = entry.vram_version.wrapping_add(1);
        }
    }

    /// C `mBitmapCacheWritePalette`.
    pub fn write_palette(&mut self, entry: u32, color: u32) {
        if !sys_uses_palette(self.sys) {
            return;
        }
        let max_entry = 1usize << (1usize << sys_entry_bpp(self.sys));
        if entry as usize >= max_entry {
            return;
        }
        self.palette[entry as usize] = color;
        self.global_palette_version = self.global_palette_version.wrapping_add(1);
    }

    /// C `mBitmapCacheCleanRow`.
    ///
    /// `entry` is the caller-owned status array used by the C API (for example the Qt map view
    /// allocates its own `mBitmapCacheEntry` list). It must hold at least `height * buffers`
    /// entries.
    pub fn clean_row(&mut self, entry: &mut [BitmapCacheEntry], y: u32) {
        let width = sys_width(self.sys) as usize;
        let height = sys_height(self.sys) as usize;
        let buffers = sys_buffers(self.sys) as usize;
        let buffer = self.buffer as usize;

        let row_start = (buffer * height + y as usize) * width;
        let location = buffer + buffers * y as usize;
        let desired_status = BitmapCacheEntry {
            palette_version: self.global_palette_version,
            vram_version: entry[location].vram_version,
            vram_clean: 1,
        };

        entry[location] = desired_status;

        if !config_should_store(self.config) || self.status[location] == desired_status {
            return;
        }

        let offset = y as usize * width;
        let base = self.bits_start[buffer] as usize;
        let bpe = sys_entry_bpp(self.sys);
        let vram = &self.vram;
        let lookup = |x: usize| -> u32 {
            match bpe {
                3 => vram[base + offset + x] as u32,
                4 => {
                    let i = base + (offset + x) * 2;
                    color_from_555(u16::from_le_bytes([vram[i], vram[i + 1]]))
                }
                _ => unreachable!("bitmap cache only supports 8bpp and 15bpp entries"),
            }
        };

        if sys_uses_palette(self.sys) {
            for x in 0..width {
                self.cache[row_start + x] = self.palette[lookup(x) as usize];
            }
        } else {
            for x in 0..width {
                self.cache[row_start + x] = lookup(x);
            }
        }
        self.status[location] = desired_status;
    }

    /// C `mBitmapCacheCheckRow`.
    pub fn check_row(&self, entry: &[BitmapCacheEntry], y: u32) -> bool {
        let buffers = sys_buffers(self.sys) as usize;
        let location = self.buffer as usize + buffers * y as usize;
        let desired_status = BitmapCacheEntry {
            palette_version: self.global_palette_version,
            vram_version: entry[location].vram_version,
            vram_clean: 1,
        };
        entry[location] == desired_status
    }

    /// C `mBitmapCacheGetRow`.
    pub fn get_row(&self, y: u32) -> &[u32] {
        let width = sys_width(self.sys) as usize;
        let height = sys_height(self.sys) as usize;
        let start = (self.buffer as usize * height + y as usize) * width;
        &self.cache[start..start + width]
    }
}
