//! The renderer-facing logger: `struct mVideoLogger` and its helper functions from
//! `src/feature/video-logger.c`.
//!
//! A logger serializes renderer activity into the packet stream a [`crate::LogContext`]
//! stores, and — when created read-only — replays that stream back into a sink. Each packet
//! is a [`DirtyInfo`]: four little-endian `u32`s naming the operation, its address and two
//! operands. Packet payloads (VRAM blocks and buffer writes) follow the 16-byte packet and are
//! read by the sink with [`Logger::read_data`].
//!
//! The C struct's `parsePacket`/`vramBlock` function pointers are split differently here,
//! because both need to reach back into the logger and the renderer that owns it:
//!
//! - [`PacketSink`] is passed to [`Logger::run`]; its `parse_packet` gets the logger back so it
//!   can consume payloads or inject packets, just like the C callback.
//! - VRAM flushes take the source VRAM from the caller of [`Logger::draw_scanline`] and
//!   [`Logger::draw_range`]. In C this is the proxy renderer's `vramBlock` callback; the bytes
//!   written are identical.
//!
//! The logger's `init`/`deinit`/`reset` hooks only exist so a proxy renderer can install its
//! buffers; allocation and teardown are [`Logger::renderer_init`] and
//! [`Logger::renderer_deinit`] here. `lock`/`unlock`/`wait`/`wake`/`postEvent` belong to the
//! threaded player (thread-proxy) and are not called by this unit; `flush` writes its packet
//! without blocking.

use std::cell::RefCell;
use std::rc::Rc;

use crate::context::{self, InjectionPoint, Inner, LogContext, MAX_CHANNELS};

/// `enum mVideoLoggerDirtyType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum DirtyType {
    /// `DIRTY_DUMMY`.
    #[default]
    Dummy = 0,
    /// `DIRTY_FLUSH`.
    Flush = 1,
    /// `DIRTY_SCANLINE`.
    Scanline = 2,
    /// `DIRTY_REGISTER`.
    Register = 3,
    /// `DIRTY_OAM`.
    Oam = 4,
    /// `DIRTY_PALETTE`.
    Palette = 5,
    /// `DIRTY_VRAM`.
    Vram = 6,
    /// `DIRTY_FRAME`.
    Frame = 7,
    /// `DIRTY_RANGE`.
    Range = 8,
    /// `DIRTY_BUFFER`.
    Buffer = 9,
}

impl DirtyType {
    /// The raw value of the C enumerator.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self as u32
    }

    /// Decodes a raw enumerator value.
    #[must_use]
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Dummy,
            1 => Self::Flush,
            2 => Self::Scanline,
            3 => Self::Register,
            4 => Self::Oam,
            5 => Self::Palette,
            6 => Self::Vram,
            7 => Self::Frame,
            8 => Self::Range,
            9 => Self::Buffer,
            _ => return None,
        })
    }
}

/// `enum mVideoLoggerEvent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Event {
    /// `LOGGER_EVENT_NONE`.
    None = 0,
    /// `LOGGER_EVENT_INIT`.
    Init = 1,
    /// `LOGGER_EVENT_DEINIT`.
    Deinit = 2,
    /// `LOGGER_EVENT_RESET`.
    Reset = 3,
    /// `LOGGER_EVENT_GET_PIXELS`.
    GetPixels = 4,
    /// `LOGGER_EVENT_LOAD_STATE`.
    LoadState = 5,
    /// `LOGGER_EVENT_SAVE_STATE`.
    SaveState = 6,
}

/// `struct mVideoLoggerDirtyInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirtyInfo {
    /// The operation.
    pub kind: DirtyType,
    /// `address`: VRAM offset, register address, scanline/range Y or buffer id.
    pub address: u32,
    /// `value`: the written value, range start or buffer offset.
    pub value: u32,
    /// `value2`: range end or buffer length.
    pub value2: u32,
}

impl DirtyInfo {
    /// The 16-byte on-disk form.
    #[must_use]
    pub fn to_bytes(self) -> [u8; 16] {
        let mut bytes = [0u8; 16];
        bytes[0..4].copy_from_slice(&self.kind.raw().to_le_bytes());
        bytes[4..8].copy_from_slice(&self.address.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.value.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.value2.to_le_bytes());
        bytes
    }

    /// Decodes the 16-byte form; `None` when the type is not a valid enumerator.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; 16]) -> Option<Self> {
        Some(Self {
            kind: DirtyType::from_raw(u32::from_le_bytes(
                bytes[0..4].try_into().expect("4 bytes"),
            ))?,
            address: u32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes")),
            value: u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes")),
            value2: u32::from_le_bytes(bytes[12..16].try_into().expect("4 bytes")),
        })
    }
}

/// The packet consumer a read-only logger replays into.
///
/// This is the C `parsePacket` callback. The `logger` argument is the same object
/// [`PacketSink::parse_packet`] was called on, so the sink can consume packet payloads with
/// [`Logger::read_data`] or inject packets with the `inject_*` methods.
pub trait PacketSink {
    /// `parsePacket`: returns whether the run loop should continue.
    fn parse_packet(&mut self, packet: &DirtyInfo, logger: &mut Logger) -> bool;
}

/// The `mVL_FLAG_BLOCK_COMPRESSED`-independent sentinel the C writer stores in `value2`.
const SENTINEL: u32 = 0xDEAD_BEEF;

/// `struct mVideoLogger`, without the callback pointers that depend on its owner.
pub struct Logger {
    /// `logger->block`: a blocking player shims the renderer while set.
    pub block: bool,
    /// `logger->waitOnFlush`: whether `flush` waits for the player side.
    pub wait_on_flush: bool,
    readonly: bool,
    channel: Option<(Rc<RefCell<Inner>>, usize)>,

    /// `logger->vramSize`.
    pub vram_size: usize,
    /// `logger->oamSize`.
    pub oam_size: usize,
    /// `logger->paletteSize`.
    pub palette_size: usize,

    vram: Vec<u16>,
    oam: Vec<u16>,
    palette: Vec<u16>,
    vram_dirty_bitmap: Vec<u32>,
}

impl Logger {
    /// `mVideoLoggerRendererCreate`: selects the recording or playback data path.
    ///
    /// The memory sizes are set later with [`Logger::set_memory_sizes`] and the buffers
    /// allocated by [`Logger::renderer_init`], mirroring the order a proxy renderer uses.
    #[must_use]
    pub fn renderer_create(readonly: bool) -> Self {
        Self {
            block: readonly,
            wait_on_flush: !readonly,
            readonly,
            channel: None,
            vram_size: 0,
            oam_size: 0,
            palette_size: 0,
            vram: Vec::new(),
            oam: Vec::new(),
            palette: Vec::new(),
            vram_dirty_bitmap: Vec::new(),
        }
    }

    /// Sets the sizes a proxy renderer would store in `logger->vramSize` and friends.
    pub fn set_memory_sizes(&mut self, vram_size: usize, oam_size: usize, palette_size: usize) {
        self.vram_size = vram_size;
        self.oam_size = oam_size;
        self.palette_size = palette_size;
    }

    /// `mVideoLoggerRendererInit`.
    pub fn renderer_init(&mut self) {
        self.vram = vec![0; self.vram_size / 2];
        self.oam = vec![0; self.oam_size / 2];
        self.palette = vec![0; self.palette_size / 2];
        self.vram_dirty_bitmap = vec![0; round_up(self.vram_size, 17)];
    }

    /// `mVideoLoggerRendererDeinit`.
    pub fn renderer_deinit(&mut self) {
        self.vram = Vec::new();
        self.oam = Vec::new();
        self.palette = Vec::new();
        self.vram_dirty_bitmap = Vec::new();
    }

    /// `mVideoLoggerRendererReset`.
    pub fn renderer_reset(&mut self) {
        self.vram_dirty_bitmap.fill(0);
    }

    /// `mVideoLoggerAttachChannel`.
    pub fn attach(&mut self, context: &LogContext, channel_id: usize) -> bool {
        match context.channel_handle(channel_id) {
            Some(handle) => {
                self.channel = Some(handle);
                true
            }
            None => false,
        }
    }

    /// The logger's playback VRAM, as the proxy renderer points its backend at.
    #[must_use]
    pub fn vram(&self) -> &[u16] {
        &self.vram
    }

    /// Mutable playback VRAM.
    pub fn vram_mut(&mut self) -> &mut [u16] {
        &mut self.vram
    }

    /// The logger's playback OAM.
    #[must_use]
    pub fn oam(&self) -> &[u16] {
        &self.oam
    }

    /// Mutable playback OAM.
    pub fn oam_mut(&mut self) -> &mut [u16] {
        &mut self.oam
    }

    /// The logger's playback palette.
    #[must_use]
    pub fn palette(&self) -> &[u16] {
        &self.palette
    }

    /// Mutable playback palette.
    pub fn palette_mut(&mut self) -> &mut [u16] {
        &mut self.palette
    }

    /// The VRAM dirty bitmap (`logger->vramDirtyBitmap`).
    #[must_use]
    pub fn vram_dirty_bitmap(&self) -> &[u32] {
        &self.vram_dirty_bitmap
    }

    /// `mVideoLoggerRendererWriteVideoRegister`.
    pub fn write_video_register(&mut self, address: u32, value: u16) {
        let _ = self.emit(DirtyType::Register, address, u32::from(value), SENTINEL);
    }

    /// `mVideoLoggerRendererWriteVRAM`, which only marks the containing block.
    pub fn write_vram(&mut self, address: u32) {
        let index = (address >> 17) as usize;
        if let Some(word) = self.vram_dirty_bitmap.get_mut(index) {
            let bit = 1u32 << (address >> 12);
            if *word & bit != 0 {
                return;
            }
            *word |= bit;
        }
    }

    /// `mVideoLoggerRendererWritePalette`.
    pub fn write_palette(&mut self, address: u32, value: u16) {
        let _ = self.emit(DirtyType::Palette, address, u32::from(value), SENTINEL);
    }

    /// `mVideoLoggerRendererWriteOAM`.
    pub fn write_oam(&mut self, address: u32, value: u16) {
        let _ = self.emit(DirtyType::Oam, address, u32::from(value), SENTINEL);
    }

    /// `_flushVRAM`, using `vram` as the `vramBlock` source.
    ///
    /// `vram` must cover every marked 4 KiB block, as the C callback's pointer does.
    fn flush_vram(&mut self, vram: &[u8]) {
        let words = self.vram_dirty_bitmap.len();
        for i in 0..words {
            let bitmap = self.vram_dirty_bitmap[i];
            if bitmap == 0 {
                continue;
            }
            self.vram_dirty_bitmap[i] = 0;
            for j in 0..MAX_CHANNELS {
                if bitmap & (1 << j) == 0 {
                    continue;
                }
                let address = (j as u32) * 0x1000;
                let _ = self.emit(DirtyType::Vram, address, 0x1000, SENTINEL);
                let start = j * 0x1000;
                let block = vram.get(start..start + 0x1000).unwrap_or(&[]);
                self.write_bytes(block);
            }
        }
    }

    /// `mVideoLoggerRendererDrawScanline`.
    pub fn draw_scanline(&mut self, vram: &[u8], y: i32) {
        self.flush_vram(vram);
        let _ = self.emit(DirtyType::Scanline, y as u32, 0, SENTINEL);
    }

    /// `mVideoLoggerRendererDrawRange`.
    pub fn draw_range(&mut self, vram: &[u8], start_x: i32, end_x: i32, y: i32) {
        self.flush_vram(vram);
        let _ = self.emit(DirtyType::Range, y as u32, start_x as u32, end_x as u32);
    }

    /// `mVideoLoggerRendererFlush`.
    ///
    /// The C `wait` callback (`waitOnFlush` plus `logger->wait`) belongs to the threaded
    /// player; this unit only writes the flush packet.
    pub fn flush(&mut self) {
        let _ = self.emit(DirtyType::Flush, 0, 0, SENTINEL);
    }

    /// `mVideoLoggerRendererFinishFrame`.
    pub fn finish_frame(&mut self) {
        let _ = self.emit(DirtyType::Frame, 0, 0, SENTINEL);
    }

    /// `mVideoLoggerWriteBuffer`.
    pub fn write_buffer(&mut self, buffer_id: u32, offset: u32, length: u32, data: &[u8]) {
        let _ = self.emit(DirtyType::Buffer, buffer_id, offset, length);
        self.write_bytes(&data[..length as usize]);
    }

    /// `mVideoLoggerInjectionPoint`.
    pub fn injection_point(&mut self, point: InjectionPoint) {
        if let Some((context, id)) = self.channel.as_ref() {
            context.borrow_mut().channels[*id].injection_point = point;
        }
    }

    /// `mVideoLoggerIgnoreAfterInjection`.
    pub fn ignore_after_injection(&mut self, mask: u32) {
        if let Some((context, id)) = self.channel.as_ref() {
            context.borrow_mut().channels[*id].ignore_packets = mask;
        }
    }

    /// `mVideoLoggerInjectVideoRegister`.
    pub fn inject_video_register(&mut self, address: u32, value: u16) {
        self.set_injecting(true);
        self.write_video_register(address, value);
        self.set_injecting(false);
    }

    /// `mVideoLoggerInjectPalette`.
    pub fn inject_palette(&mut self, address: u32, value: u16) {
        self.set_injecting(true);
        self.write_palette(address, value);
        self.set_injecting(false);
    }

    /// `mVideoLoggerInjectOAM`.
    pub fn inject_oam(&mut self, address: u32, value: u16) {
        self.set_injecting(true);
        self.write_oam(address, value);
        self.set_injecting(false);
    }

    /// `readData`: fills `data` from the attached channel.
    ///
    /// The C `block` argument is ignored by the channel reader, as in the original.
    pub fn read_data(&mut self, data: &mut [u8], _block: bool) -> bool {
        let length = data.len();
        let Some((context, id)) = self.channel.clone() else {
            return false;
        };
        let read = {
            let mut inner = context.borrow_mut();
            context::read_channel(&mut inner, id, Some(data), length)
        };
        read == length
    }

    /// `readData(logger, NULL, length, block)`: consumes payload bytes without storing them.
    pub fn discard_data(&mut self, length: usize, _block: bool) -> bool {
        let Some((context, id)) = self.channel.clone() else {
            return false;
        };
        let read = {
            let mut inner = context.borrow_mut();
            context::read_channel(&mut inner, id, None, length)
        };
        read == length
    }

    /// `mVideoLoggerRendererRun`.
    pub fn run(&mut self, sink: &mut dyn PacketSink, block: bool) -> bool {
        let mut ignore_packets = 0u32;
        if let Some((InjectionPoint::Immediate, false, _)) = self.channel_state() {
            self.run_injected(sink);
            if let Some((_, _, mask)) = self.channel_state() {
                ignore_packets = mask;
            }
        }

        let mut raw = [0u8; 16];
        while self.read_data(&mut raw, block) {
            let raw_type = u32::from_le_bytes(raw[0..4].try_into().expect("4 bytes"));
            if raw_type < u32::BITS && ignore_packets & (1 << raw_type) != 0 {
                continue;
            }
            let Some(kind) = DirtyType::from_raw(raw_type) else {
                return false;
            };
            let packet = DirtyInfo {
                kind,
                address: u32::from_le_bytes(raw[4..8].try_into().expect("4 bytes")),
                value: u32::from_le_bytes(raw[8..12].try_into().expect("4 bytes")),
                value2: u32::from_le_bytes(raw[12..16].try_into().expect("4 bytes")),
            };
            match kind {
                DirtyType::Scanline => {
                    if let Some((InjectionPoint::FirstScanline, false, _)) = self.channel_state()
                        && packet.address == 0
                    {
                        self.run_injected(sink);
                        if let Some((_, _, mask)) = self.channel_state() {
                            ignore_packets = mask;
                        }
                    }
                    if !sink.parse_packet(&packet, self) {
                        return true;
                    }
                }
                DirtyType::Register
                | DirtyType::Palette
                | DirtyType::Oam
                | DirtyType::Vram
                | DirtyType::Flush
                | DirtyType::Frame
                | DirtyType::Range
                | DirtyType::Buffer => {
                    if !sink.parse_packet(&packet, self) {
                        return true;
                    }
                }
                DirtyType::Dummy => return false,
            }
        }
        !block
    }

    /// `mVideoLoggerRendererRunInjected`.
    pub fn run_injected(&mut self, sink: &mut dyn PacketSink) -> bool {
        self.set_injecting(true);
        let result = self.run(sink, false);
        self.set_injecting(false);
        result
    }

    fn channel_state(&self) -> Option<(InjectionPoint, bool, u32)> {
        let (context, id) = self.channel.as_ref()?;
        let inner = context.borrow();
        let channel = &inner.channels[*id];
        Some((
            channel.injection_point,
            channel.injecting,
            channel.ignore_packets,
        ))
    }

    fn set_injecting(&mut self, injecting: bool) {
        if let Some((context, id)) = self.channel.as_ref() {
            context.borrow_mut().channels[*id].injecting = injecting;
        }
    }

    fn emit(&mut self, kind: DirtyType, address: u32, value: u32, value2: u32) -> bool {
        let packet = DirtyInfo {
            kind,
            address,
            value,
            value2,
        };
        self.write_bytes(&packet.to_bytes())
    }

    fn write_bytes(&mut self, data: &[u8]) -> bool {
        let Some((context, id)) = self.channel.clone() else {
            return false;
        };
        let injecting = context.borrow().channels[id].injecting;
        if self.readonly && !injecting {
            return false;
        }
        let written = {
            let mut inner = context.borrow_mut();
            context::write_channel(&mut inner, id, data)
        };
        written == data.len()
    }
}

/// `_roundUp`: the number of `1 << shift`-sized words needed for `value`.
fn round_up(value: usize, shift: u32) -> usize {
    (value + (1 << shift) - 1) >> shift
}
