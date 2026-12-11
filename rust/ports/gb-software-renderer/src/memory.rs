//! The memory seam of the renderer.
//!
//! `struct GBVideoRenderer` in C holds raw pointers to the machine's VRAM, OAM and SGB RAMs; the
//! renderer reads VRAM/OAM while drawing and (for SGB transfers) writes the SGB RAMs. Those
//! buffers belong to the machine, so [`VideoMemory`] is the seam and the renderer never copies
//! them. [`OwnedMemory`] is a ready-made host for tests and standalone use.

/// `struct GBObj`, the four bytes of one OAM entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GbObj {
    /// `y`.
    pub y: u8,
    /// `x`.
    pub x: u8,
    /// `tile`.
    pub tile: u8,
    /// `attr`.
    pub attr: u8,
}

/// `GB_SIZE_VRAM`: two 8 KiB banks.
pub const GB_SIZE_VRAM: usize = 0x4000;
/// `GB_SIZE_VRAM_BANK0`.
pub const GB_SIZE_VRAM_BANK0: usize = 0x2000;
/// `SGB_SIZE_CHAR_RAM`.
pub const SGB_SIZE_CHAR_RAM: usize = 0x2000;
/// `SGB_SIZE_MAP_RAM`.
pub const SGB_SIZE_MAP_RAM: usize = 0x1000;
/// `SGB_SIZE_PAL_RAM`.
pub const SGB_SIZE_PAL_RAM: usize = 0x1000;
/// `SGB_SIZE_ATF_RAM`.
pub const SGB_SIZE_ATF_RAM: usize = 0x1000;
/// Size of the SGB attribute map (`malloc(90 * 45)` in `GBVideoReset`).
pub const SGB_ATTRIBUTES_SIZE: usize = 90 * 45;

/// The memory regions `struct GBVideoRenderer` points at.
///
/// Contracts:
///
/// - [`vram`](Self::vram) exposes at least 0x4000 bytes (both banks); map attributes live at
///   `0x3800`/`0x3C00` and CGB tile data in bank 1.
/// - [`oam`](Self::oam) exposes at least 160 bytes in `union GBOAM` layout.
/// - The SGB accessors may return empty slices for non-SGB models; the renderer only reaches
///   them through SGB commands and border rendering.
pub trait VideoMemory {
    /// `renderer->d.vram`.
    fn vram(&self) -> &[u8];
    /// `renderer->d.oam`, raw bytes.
    fn oam(&self) -> &[u8];

    /// `renderer->d.sgbCharRam`.
    fn sgb_char_ram(&self) -> &[u8] {
        &[]
    }
    /// `renderer->d.sgbMapRam`.
    fn sgb_map_ram(&self) -> &[u8] {
        &[]
    }
    /// `renderer->d.sgbPalRam`.
    fn sgb_pal_ram(&self) -> &[u8] {
        &[]
    }
    /// `renderer->d.sgbAttributes`.
    fn sgb_attributes(&self) -> &[u8] {
        &[]
    }
    /// `renderer->d.sgbAttributeFiles`.
    fn sgb_attribute_files(&self) -> &[u8] {
        &[]
    }

    /// `renderer->d.sgbCharRam`, writable (SGB transfers).
    fn sgb_char_ram_mut(&mut self) -> &mut [u8] {
        &mut []
    }
    /// `renderer->d.sgbMapRam`, writable (SGB transfers).
    fn sgb_map_ram_mut(&mut self) -> &mut [u8] {
        &mut []
    }
    /// `renderer->d.sgbPalRam`, writable (SGB transfers).
    fn sgb_pal_ram_mut(&mut self) -> &mut [u8] {
        &mut []
    }
    /// `renderer->d.sgbAttributes`, writable (SGB attribute commands).
    fn sgb_attributes_mut(&mut self) -> &mut [u8] {
        &mut []
    }
    /// `renderer->d.sgbAttributeFiles`, writable (SGB attribute transfers).
    fn sgb_attribute_files_mut(&mut self) -> &mut [u8] {
        &mut []
    }
}

/// An owned implementation of every region `struct GBVideoRenderer` points at.
#[derive(Clone, Debug)]
pub struct OwnedMemory {
    /// `renderer->d.vram`.
    pub vram: Vec<u8>,
    /// `union GBOAM`, raw.
    pub oam: [u8; 160],
    /// `renderer->d.sgbCharRam`.
    pub sgb_char_ram: Vec<u8>,
    /// `renderer->d.sgbMapRam`.
    pub sgb_map_ram: Vec<u8>,
    /// `renderer->d.sgbPalRam`.
    pub sgb_pal_ram: Vec<u8>,
    /// `renderer->d.sgbAttributes`.
    pub sgb_attributes: Vec<u8>,
    /// `renderer->d.sgbAttributeFiles`.
    pub sgb_attribute_files: Vec<u8>,
}

impl Default for OwnedMemory {
    fn default() -> Self {
        Self::new()
    }
}

impl OwnedMemory {
    /// An all-zero machine memory, matching a freshly reset video unit.
    #[must_use]
    pub fn new() -> Self {
        Self {
            vram: vec![0; GB_SIZE_VRAM],
            oam: [0; 160],
            sgb_char_ram: vec![0; SGB_SIZE_CHAR_RAM],
            sgb_map_ram: vec![0; SGB_SIZE_MAP_RAM],
            sgb_pal_ram: vec![0; SGB_SIZE_PAL_RAM],
            sgb_attributes: vec![0; SGB_ATTRIBUTES_SIZE],
            sgb_attribute_files: vec![0; SGB_SIZE_ATF_RAM],
        }
    }
}

impl VideoMemory for OwnedMemory {
    fn vram(&self) -> &[u8] {
        &self.vram
    }

    fn oam(&self) -> &[u8] {
        &self.oam
    }

    fn sgb_char_ram(&self) -> &[u8] {
        &self.sgb_char_ram
    }

    fn sgb_map_ram(&self) -> &[u8] {
        &self.sgb_map_ram
    }

    fn sgb_pal_ram(&self) -> &[u8] {
        &self.sgb_pal_ram
    }

    fn sgb_attributes(&self) -> &[u8] {
        &self.sgb_attributes
    }

    fn sgb_attribute_files(&self) -> &[u8] {
        &self.sgb_attribute_files
    }

    fn sgb_char_ram_mut(&mut self) -> &mut [u8] {
        &mut self.sgb_char_ram
    }

    fn sgb_map_ram_mut(&mut self) -> &mut [u8] {
        &mut self.sgb_map_ram
    }

    fn sgb_pal_ram_mut(&mut self) -> &mut [u8] {
        &mut self.sgb_pal_ram
    }

    fn sgb_attributes_mut(&mut self) -> &mut [u8] {
        &mut self.sgb_attributes
    }

    fn sgb_attribute_files_mut(&mut self) -> &mut [u8] {
        &mut self.sgb_attribute_files
    }
}
