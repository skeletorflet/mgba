//! Renderer-facing state owned by `struct GBACore`.
//!
//! `core.c` does not draw; it selects a renderer, hands it a framebuffer, and forwards the
//! debugger's layer toggles and offsets into the software renderer's fields. Those are the
//! fields modelled here. Drawing itself belongs to `gba-video`'s [`gba_video::VideoRenderer`]
//! seam: [`SoftwareRenderer`] is the renderer the board associates.
//!
//! The drawing back-end is a settable [`VideoSink`]. `core.c` mutates the renderer object in
//! place, so a frontend that wants real pixels (the rasterizer in `gba-software-renderer`)
//! installs a sink instead of replacing the unit object. [`SoftwareRenderer`] keeps a mirror of
//! the three video memory regions the rasterizer samples, because the bus hands the renderer
//! only callbacks and not borrows: every memory write is recorded in a [`VideoMemoryUpdates`]
//! queue shared with [`SystemHost`](crate::SystemHost) and replayed into the mirror before a
//! draw, reset or frame end. The queue is what keeps writes that happen while the video unit is
//! checked out (Hblank DMA, savestate restore) from being lost.

use std::cell::RefCell;
use std::rc::Rc;

use gba_video::{VideoHost, VideoRenderer};

/// Bytes of VRAM a renderer samples (`GBA_SIZE_VRAM`).
const RENDERER_VRAM_SIZE: usize = 0x1_8000;
/// Palette RAM halfwords (`GBA_SIZE_PALETTE_RAM / 2`).
const RENDERER_PALETTE_WORDS: usize = 0x200;
/// OAM halfwords (`GBA_SIZE_OAM / 2`).
const RENDERER_OAM_WORDS: usize = 0x200;

/// Which renderer `_GBACoreReset` selected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RendererKind {
    /// `GBAVideoDummyRenderer`: masks registers, draws nothing.
    #[default]
    Dummy,
    /// `GBAVideoSoftwareRenderer`.
    Software,
    /// `GBAVideoProxyRenderer` around another renderer (video logger / thread proxy).
    Proxy,
}

/// `struct GBAVideoSoftwareRenderer` state that `core.c` touches directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RendererState {
    /// `renderer.outputBuffer`.
    pub has_output_buffer: bool,
    /// `renderer.outputBufferStride`.
    pub output_buffer_stride: usize,
    /// `renderer.scanlineDirty`.
    pub scanline_dirty: [u32; 160],
    /// `renderer.bg[id].offsetX/offsetY`.
    pub bg_offsets: [[i32; 2]; 4],
    /// `renderer.objOffsetX/objOffsetY`.
    pub obj_offset: [i32; 2],
    /// `renderer.winN[id].offsetX/offsetY`.
    pub win_offsets: [[i32; 2]; 2],
    /// `renderer.disableBG`.
    pub disable_bg: [bool; 4],
    /// `renderer.disableOBJ`.
    pub disable_obj: bool,
    /// `renderer.disableWIN`.
    pub disable_win: [bool; 2],
    /// `renderer.disableOBJWIN`.
    pub disable_objwin: bool,
    /// `renderer.oamDirty`.
    pub oam_dirty: bool,
    /// The selected renderer.
    pub kind: RendererKind,
}

impl Default for RendererState {
    fn default() -> Self {
        Self {
            has_output_buffer: false,
            output_buffer_stride: 0,
            scanline_dirty: [0; 160],
            bg_offsets: [[0; 2]; 4],
            obj_offset: [0; 2],
            win_offsets: [[0; 2]; 2],
            disable_bg: [false; 4],
            disable_obj: false,
            disable_win: [false; 2],
            disable_objwin: false,
            oam_dirty: false,
            kind: RendererKind::Software,
        }
    }
}

impl RendererState {
    /// `GBAVideoSoftwareRendererCreate` followed by `outputBuffer = NULL` (`_GBACoreInit`).
    #[must_use]
    pub fn new() -> Self {
        let mut state = Self::default();
        state.dirty_scanlines();
        state
    }

    /// `memset(renderer.scanlineDirty, 0xFFFFFFFF, ...)`.
    pub fn dirty_scanlines(&mut self) {
        self.scanline_dirty = [u32::MAX; 160];
    }

    /// `_GBACoreSetVideoBuffer`.
    pub fn set_video_buffer(&mut self, stride: usize) {
        self.has_output_buffer = true;
        self.output_buffer_stride = stride;
        self.dirty_scanlines();
    }

    /// `_GBACoreEnableVideoLayer`.
    pub fn enable_layer(&mut self, id: usize, enable: bool) {
        match id {
            0..=3 => self.disable_bg[id] = !enable,
            4 => self.disable_obj = !enable,
            5 => self.disable_win[0] = !enable,
            6 => self.disable_win[1] = !enable,
            7 => self.disable_objwin = !enable,
            _ => {}
        }
    }

    /// Whether layer `id` is disabled (`renderer.disable*`).
    #[must_use]
    pub fn disable_state(&self, id: usize) -> bool {
        match id {
            0..=3 => self.disable_bg[id],
            4 => self.disable_obj,
            5 => self.disable_win[0],
            6 => self.disable_win[1],
            7 => self.disable_objwin,
            _ => false,
        }
    }

    /// `_GBACoreAdjustVideoLayer`.
    pub fn adjust_layer(&mut self, id: usize, x: i32, y: i32) {
        match id {
            0..=3 => self.bg_offsets[id] = [x, y],
            4 => {
                self.obj_offset = [x, y];
                self.oam_dirty = true;
            }
            5 | 6 => self.win_offsets[id - 5] = [x, y],
            _ => return,
        }
        self.dirty_scanlines();
    }

    /// The current output buffer width in pixels: the renderer has no scaling.
    #[must_use]
    pub const fn width(&self) -> u32 {
        crate::GBA_VIDEO_HORIZONTAL_PIXELS
    }

    /// The current output buffer height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        crate::GBA_VIDEO_VERTICAL_PIXELS
    }
}

/// One machine-memory write the drawing back-end has not observed yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryUpdate {
    /// A VRAM byte (`renderer->writeVRAM`).
    Vram {
        /// Byte address as the bus reported it.
        address: u32,
        /// The byte now stored there.
        value: u8,
    },
    /// A palette halfword (`renderer->writePalette`).
    Palette {
        /// Byte address, even and inside palette RAM.
        address: u32,
        /// The halfword now stored there.
        value: u16,
    },
    /// An OAM halfword (`renderer->writeOAM`).
    Oam {
        /// Halfword index (`byte address >> 1`).
        index: u32,
        /// The halfword now stored there.
        value: u16,
    },
}

/// Queue of video-memory writes, shared between the bus host and the renderer.
///
/// The bus writes the region buffers directly, so the renderer cannot borrow them while it
/// draws. Recording the writes instead keeps the renderer's mirror exact no matter which unit
/// performed the store, including writes performed while the video unit is checked out.
#[derive(Clone, Debug, Default)]
pub struct VideoMemoryUpdates {
    queued: Rc<RefCell<Vec<MemoryUpdate>>>,
}

impl VideoMemoryUpdates {
    /// An empty queue.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a VRAM byte store.
    pub fn record_vram(&self, address: u32, value: u8) {
        self.queued
            .borrow_mut()
            .push(MemoryUpdate::Vram { address, value });
    }

    /// Records a palette halfword store.
    pub fn record_palette(&self, address: u32, value: u16) {
        self.queued
            .borrow_mut()
            .push(MemoryUpdate::Palette { address, value });
    }

    /// Records an OAM halfword store.
    pub fn record_oam(&self, index: u32, value: u16) {
        self.queued
            .borrow_mut()
            .push(MemoryUpdate::Oam { index, value });
    }

    /// Whether no write is pending.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queued.borrow().is_empty()
    }

    fn drain(&self, mut apply: impl FnMut(MemoryUpdate)) {
        let mut queued = self.queued.borrow_mut();
        for update in queued.drain(..) {
            apply(update);
        }
    }
}

/// The machine memory a [`VideoSink`] samples while it draws.
#[derive(Clone, Copy, Debug)]
pub struct VideoMemory<'a> {
    /// Byte-addressed VRAM, the visible 96 KiB.
    pub vram: &'a [u8],
    /// Palette RAM halfwords.
    pub palette: &'a [u16],
    /// OAM halfwords.
    pub oam: &'a [u16],
}

/// A settable drawing back-end for [`SoftwareRenderer`].
///
/// The callbacks are the ones `struct GBAVideoRenderer` gives the C software renderer, with the
/// three memory regions passed as borrowed slices instead of the renderer's own pointers.
pub trait VideoSink {
    /// `GBAVideoSoftwareRendererReset` (the ported renderer reads the palette).
    fn reset(&mut self, memory: &VideoMemory<'_>);
    /// `GBAVideoSoftwareRendererWriteVideoRegister`; returns the value the I/O block stores.
    fn write_video_register(&mut self, address: u16, value: u16) -> u16;
    /// `GBAVideoSoftwareRendererDrawScanline`.
    fn draw_scanline(&mut self, memory: &VideoMemory<'_>, y: i32);
    /// `GBAVideoSoftwareRendererFinishFrame`.
    fn finish_frame(&mut self);
    /// `renderer->writeVRAM`.
    fn write_vram(&mut self, _address: u32) {}
    /// `renderer->writePalette`.
    fn write_palette(&mut self, _address: u32, _value: u16) {}
    /// `renderer->writeOAM`.
    fn write_oam(&mut self, _index: u32) {}
    /// `_GBACoreAdjustVideoLayer`: moves a `GBA_LAYER_*` layer by `(x, y)`.
    fn set_layer_offset(&mut self, _id: usize, _x: i32, _y: i32) {}
}

/// The renderer object the board associates.
///
/// It owns the state `core.c` manipulates, the mirror of the video memory a sink samples, and
/// the optional drawing back-end. Without a sink it is the placeholder that only counts the
/// draw callbacks, which is what the facade tests observe.
pub struct SoftwareRenderer {
    /// Copy of the state `core.c` manipulates.
    pub state: RendererState,
    /// Whether a scanline was drawn since the last frame.
    pub drew_scanline: bool,
    /// Whether `finishFrame` ran.
    pub frame_finished: bool,
    /// Frames presented (`mAVStream::postVideoFrame` calls live in the frontend).
    pub frames_presented: u32,
    updates: VideoMemoryUpdates,
    vram: Vec<u8>,
    palette: [u16; RENDERER_PALETTE_WORDS],
    oam: [u16; RENDERER_OAM_WORDS],
    sink: Option<Box<dyn VideoSink>>,
}

impl Default for SoftwareRenderer {
    fn default() -> Self {
        Self {
            state: RendererState::default(),
            drew_scanline: false,
            frame_finished: false,
            frames_presented: 0,
            updates: VideoMemoryUpdates::new(),
            vram: vec![0; RENDERER_VRAM_SIZE],
            palette: [0; RENDERER_PALETTE_WORDS],
            oam: [0; RENDERER_OAM_WORDS],
            sink: None,
        }
    }
}

impl SoftwareRenderer {
    /// A renderer whose memory mirror is fed by `updates`.
    #[must_use]
    pub fn with_updates(updates: VideoMemoryUpdates) -> Self {
        Self {
            updates,
            ..Self::default()
        }
    }

    /// Installs the drawing back-end (`GBAVideoAssociateRenderer`).
    pub fn set_sink(&mut self, sink: Box<dyn VideoSink>) {
        self.sink = Some(sink);
    }

    /// The installed drawing back-end.
    #[must_use]
    pub fn sink(&self) -> Option<&(dyn VideoSink + '_)> {
        self.sink.as_deref()
    }

    /// The installed drawing back-end, mutably.
    pub fn sink_mut(&mut self) -> Option<&mut (dyn VideoSink + '_)> {
        match self.sink.as_mut() {
            Some(sink) => Some(&mut **sink),
            None => None,
        }
    }

    /// Removes the drawing back-end.
    pub fn take_sink(&mut self) -> Option<Box<dyn VideoSink>> {
        self.sink.take()
    }

    /// `_GBACoreAdjustVideoLayer`: forwards the layer placement to the installed sink.
    pub fn set_layer_offset(&mut self, id: usize, x: i32, y: i32) {
        if let Some(sink) = self.sink.as_mut() {
            sink.set_layer_offset(id, x, y);
        }
    }

    /// The current mirror a sink would sample.
    #[must_use]
    pub fn memory(&self) -> VideoMemory<'_> {
        VideoMemory {
            vram: &self.vram,
            palette: &self.palette,
            oam: &self.oam,
        }
    }

    /// Replays every recorded write into the mirror and forwards it to the sink.
    fn apply_updates(&mut self) {
        if self.updates.is_empty() {
            return;
        }
        let vram = &mut self.vram;
        let palette = &mut self.palette;
        let oam = &mut self.oam;
        let mut sink = self.sink.as_deref_mut();
        self.updates.drain(|update| match update {
            MemoryUpdate::Vram { address, value } => {
                // VRAM is 0x18000 bytes; the CPU mirror at 0x18000..0x20000 aliases the
                // first 0x8000 bytes, so mask only the mirrored half rather than the whole
                // address (0x18000 is not a power of two).
                let index = if address < RENDERER_VRAM_SIZE as u32 {
                    address as usize
                } else {
                    address as usize & (0x8000 - 1)
                };
                vram[index] = value;
                if let Some(sink) = sink.as_mut() {
                    sink.write_vram(address);
                }
            }
            MemoryUpdate::Palette { address, value } => {
                let index = (address as usize >> 1) & (RENDERER_PALETTE_WORDS - 1);
                palette[index] = value;
                if let Some(sink) = sink.as_mut() {
                    sink.write_palette(address, value);
                }
            }
            MemoryUpdate::Oam { index, value } => {
                let index = index as usize & (RENDERER_OAM_WORDS - 1);
                oam[index] = value;
                if let Some(sink) = sink.as_mut() {
                    sink.write_oam(index as u32);
                }
            }
        });
    }
}

impl VideoRenderer for SoftwareRenderer {
    fn reset(&mut self) {
        self.drew_scanline = false;
        self.frame_finished = false;
        self.apply_updates();
        let memory = VideoMemory {
            vram: &self.vram,
            palette: &self.palette,
            oam: &self.oam,
        };
        if let Some(sink) = self.sink.as_mut() {
            sink.reset(&memory);
        }
    }

    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        match self.sink.as_mut() {
            Some(sink) => sink.write_video_register(address, value),
            None => gba_video::mask_video_register(address, value),
        }
    }

    fn draw_scanline<H: VideoHost + ?Sized>(&mut self, _host: &H, y: i32) {
        self.drew_scanline = true;
        self.apply_updates();
        let memory = VideoMemory {
            vram: &self.vram,
            palette: &self.palette,
            oam: &self.oam,
        };
        if let Some(sink) = self.sink.as_mut() {
            sink.draw_scanline(&memory, y);
        }
    }

    fn finish_frame<H: VideoHost + ?Sized>(&mut self, _host: &H) {
        self.apply_updates();
        if let Some(sink) = self.sink.as_mut() {
            sink.finish_frame();
        }
        self.frame_finished = true;
        self.frames_presented = self.frames_presented.wrapping_add(1);
    }

    fn write_palette(&mut self, address: u32, value: u16) {
        let index = (address as usize >> 1) & (RENDERER_PALETTE_WORDS - 1);
        self.palette[index] = value;
        if let Some(sink) = self.sink.as_mut() {
            sink.write_palette(address, value);
        }
    }

    fn write_oam(&mut self, index: u32) {
        if let Some(sink) = self.sink.as_mut() {
            sink.write_oam(index);
        }
    }
}
