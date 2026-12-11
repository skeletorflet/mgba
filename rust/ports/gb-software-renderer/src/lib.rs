//! Rust port of mGBA's GB software video renderer (`src/gb/renderers/software.c`) and its
//! cache-set wiring (`src/gb/renderers/cache-set.c`).
//!
//! [`Renderer`] is the scanline renderer used for pixel-exact DMG/CGB output: background,
//! window, sprites (8x8 and 8x16, priorities, flips), palette lookup, CGB tile attributes,
//! mid-scanline register effects and the SGB transfer/border paths. It owns the frame buffer and
//! the scanline buffer; the machine-owned memory (VRAM, OAM and the SGB RAMs) is reached through
//! [`VideoMemory`], exactly as the C struct reaches it through raw pointers.
//!
//! [`cache::GbVideoCache`] is the GB cache-set: it configures the map/tile caches and selects the
//! DMG/CGB map parsers from LCDC. The software renderer does not consult it (in C it only
//! forwards writes to `renderer->cache`), so it is a separate, machine-side component here.
//!
//! # Differential oracle
//!
//! `build.rs` compiles `src/gb/renderers/software.c` unmodified and links it with
//! `tests/support/oracle.c`, which supplies the `struct GBVideoRenderer` memory pointers and the
//! two link stubs the software path needs. The integration tests drive both implementations with
//! identical VRAM/OAM/palette/register/scanline sequences and compare complete frames, mid-frame
//! updates, window edges and sprite priority bit for bit.
//!
//! # Seams
//!
//! - `renderer->cache` (the `mCacheSet*`) is not stored in [`Renderer`]; the C software path only
//!   forwards to it, and the ported cache lives in [`cache`], driven by the machine.
//! - `temporaryBuffer` is never allocated by any path this port reaches.
//! - C does not bounds-check scanline coordinates or palette indices; this port guards the owned
//!   frame buffer and asserts palette indices, the only reachable differences being C's undefined
//!   behaviour on invalid input.
//! - The 256x224 owned buffer gives the SGB layout (`sgbOffset = stride * 40 + 48` for the inner
//!   screen) and holds the 160x144 DMG/CGB screen at its top-left corner, matching the C writes
//!   for `outputBufferStride = 256`.
//!
//! # Real baselines
//!
//! `tests/baseline.rs` decodes `cinema/gb/acid/dmg-acid2/baseline_0000.png` and replays it through
//! the background path with mGBA's default DMG palette, matching all 160x144 pixels. That replay
//! is synthetic: the acid2 ROM's own VRAM/OAM/register state is produced by executing `test.gb`,
//! which needs the machine (CPU and video timing), so reproducing the baseline *from the ROM*
//! remains a machine-side concern.

#![forbid(unsafe_code)]

pub mod cache;
mod color;
mod memory;
pub mod registers;
mod renderer;

pub use color::{
    BYTES_PER_PIXEL, M_COLOR_ALPHA, M_COLOR_BLUE, M_COLOR_GREEN, M_COLOR_RED, M_COLOR_WHITE,
    from_555, mix5bit,
};
pub use memory::{
    GB_SIZE_VRAM, GB_SIZE_VRAM_BANK0, GbObj, OwnedMemory, SGB_ATTRIBUTES_SIZE, SGB_SIZE_ATF_RAM,
    SGB_SIZE_CHAR_RAM, SGB_SIZE_MAP_RAM, SGB_SIZE_PAL_RAM, VideoMemory,
};
pub use registers as reg;
pub use registers::{
    GB_REG_BGP, GB_REG_LCDC, GB_REG_OBP0, GB_REG_OBP1, GB_REG_SCX, GB_REG_SCY, GB_REG_WX,
    GB_REG_WY, GbModel, lcdc_bg_enable, lcdc_enable, lcdc_obj_enable, lcdc_obj_size,
    lcdc_tile_data, lcdc_tile_map, lcdc_window, lcdc_window_tile_map, obj_bank, obj_cgb_palette,
    obj_palette, obj_priority, obj_x_flip, obj_y_flip, sgb, sgb_bg_palette, sgb_bg_priority,
    sgb_bg_tile, sgb_bg_x_flip, sgb_bg_y_flip,
};
pub use renderer::{
    GB_BASE_MAP, GB_SIZE_MAP, GB_VIDEO_HORIZONTAL_PIXELS, GB_VIDEO_MAX_LINE_OBJ, GB_VIDEO_MAX_OBJ,
    GB_VIDEO_VERTICAL_PIXELS, OUTPUT_HEIGHT, OUTPUT_STRIDE, OUTPUT_WIDTH, Renderer,
    SGB_VIDEO_HORIZONTAL_PIXELS, SGB_VIDEO_VERTICAL_PIXELS,
};
