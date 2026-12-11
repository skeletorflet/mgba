//! Rust port of mGBA's GBA software video renderer, from
//! `src/gba/renderers/{video-software,software-bg,software-mode0,software-obj,common}.c`.
//!
//! [`Renderer`] owns the frame buffer and all register-derived state. [`RendererHost`] is the
//! seam to the machine: VRAM, palette RAM and OAM are read through it and never copied into the
//! renderer. The per-scanline surface mirrors the C API (`write_video_register`, `write_vram`,
//! `write_oam`, `write_palette`, `draw_scanline`, `finish_frame`, `get_pixels`, `put_pixels`),
//! so `gba-video` can drive it the same way it drives `struct GBAVideoRenderer`.
//!
//! Configuration matches the C oracle: native `mColor` is the default 32-bit XBGR8 value, so
//! all blending and palette arithmetic is bit-exact with the reference build.
//!
//! Seams that belong to the machine rather than the renderer:
//!
//! - `RendererHost` provides the three memory regions the C renderer reads through
//!   `struct GBAVideoRenderer`: byte-addressed VRAM (`0x18000`), palette RAM (512 halfwords) and
//!   OAM (512 halfwords, the raw view of `union GBAOAM`). The renderer never copies them.
//! - The `mCacheSet` pointer (`renderer->d.cache`) is not modelled; the original only forwards
//!   palette/VRAM/register writes to it, and the oracle leaves it `NULL`.
//! - `temporaryBuffer` is host memory that the ported paths never allocate.
//! - `GBAVideoSoftwareRendererLoadState`/`SaveState` are unimplemented in the original and
//!   return `false`/`None` here.
//! - `GBAVideoObjSizes` lives in `src/gba/video.c`; the oracle defines the same table.
//! - Logging (`mLOG`) is not part of the pixel contract and is omitted; the oracle stubs it.
//!
//! The differential tests compile the five C renderer files unmodified and compare every
//! scanline and every frame byte for byte. One C arm (transformed sprite with mosaic attribute)
//! writes out of bounds past the scanline in the original; that undefined behaviour is excluded
//! from the generated OAM corpus, and [`Renderer`] bounds-checks the corresponding write.

#![forbid(unsafe_code)]

mod bg;
mod color;
mod pixel;
pub mod registers;
mod renderer;
mod sprite;

pub use color::{M_COLOR_BLUE, M_COLOR_GREEN, M_COLOR_RED, M_COLOR_WHITE};
pub use registers as reg;
pub use renderer::{
    Background, BlendEffect, ENABLED_MAX, FLAG_INDEX, FLAG_IS_BACKGROUND, FLAG_OBJWIN,
    FLAG_ORDER_MASK, FLAG_PRIORITY, FLAG_REBLEND, FLAG_TARGET_1, FLAG_TARGET_2, FLAG_UNWRITTEN,
    GBA_VIDEO_HORIZONTAL_PIXELS, GBA_VIDEO_VERTICAL_PIXELS, MAX_WINDOW, OBJ_HBLANK_FREE_LENGTH,
    OBJ_LENGTH, OFFSET_INDEX, OFFSET_PRIORITY, Renderer, RendererHost, SOFTWARE_MAGIC,
    ScanlineCache, VIDEO_VERTICAL_TOTAL_PIXELS, Window, WindowControl, WindowN, WindowRegion,
    is_writable,
};
pub use sprite::{GBA_VIDEO_OBJ_SIZES, Obj, Sprite};
