#![forbid(unsafe_code)]
//! Rust port of mGBA's GB memory bus:
//!
//! - [`Memory`] mirrors `struct GBMemory` and `src/gb/memory.c`: the ROM/SRAM/video dispatch,
//!   the working RAM banks and echo mirror, OAM/HRAM/I/O/IE, the cart open bus, DMA/HDMA, the
//!   active-region cache used by the SM83 core, `GBView8` and `GBPatch8`.
//! - [`MemoryHost`] replaces the `struct GB*` the C unit reaches through. It owns the cart ROM,
//!   save RAM, RTC registers and video/OAM arrays, the MBC (bank selection, `mbcRead`/`mbcWrite`,
//!   the `mbcRead*`/`mbcWriteHigh` flags), the I/O page backend, and the machine callbacks
//!   (renderer notifications, CPU block and access-source state).
//!
//! Address decoding, mirroring, masks, open-bus decay, the VRAM/OAM mode restrictions and the
//! DMA/HDMA timing are kept byte-for-byte. The MBC itself is not part of this crate: the host
//! exposes the bank views and the read/write entry points, so an MBC port can live beside it.
//!
//! Serialization (`GBMemorySerialize`) stays with the machine state serializer: it encodes the
//! whole `struct GB` and every MBC union variant, not just this unit.

pub mod memory;

pub use memory::{
    ActiveView, Event, GB_BASE_CART_BANK0, GB_BASE_CART_BANK1, GB_BASE_EXTERNAL_RAM, GB_BASE_HRAM,
    GB_BASE_IE, GB_BASE_IO, GB_BASE_OAM, GB_BASE_UNUSABLE, GB_BASE_VRAM, GB_BASE_WORKING_RAM_BANK0,
    GB_BASE_WORKING_RAM_BANK1, GB_REG_DMA, GB_REG_HDMA1, GB_REG_HDMA2, GB_REG_HDMA3, GB_REG_HDMA4,
    GB_REG_HDMA5, GB_REG_IE, GB_REG_IF, GB_REG_SVBK, GB_SIZE_CART_BANK0, GB_SIZE_CART_HALFBANK,
    GB_SIZE_EXTERNAL_RAM, GB_SIZE_HRAM, GB_SIZE_IO, GB_SIZE_OAM, GB_SIZE_VRAM, GB_SIZE_VRAM_BANK0,
    GB_SIZE_WORKING_RAM, GB_SIZE_WORKING_RAM_BANK0, GbModel, MbcType, Memory, MemoryAccessSource,
    MemoryHost,
};
