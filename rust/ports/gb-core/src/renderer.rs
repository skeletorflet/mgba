//! The renderer-facing half of the GB core.
//!
//! `core.c` owns a `GBVideoSoftwareRenderer` for the framebuffer and a `GBVideoDummyRenderer`
//! the video unit starts on. The pixel FIFO of `src/gb/renderers/software.c` is not part of
//! `core.c`, so this module keeps the state the facade actually drives: the output buffer and
//! stride, the layer enables, the layer offsets, the palette shadow transmitted through
//! `writePalette`, the SGB border flag and the draw-call counters. [`SoftwareRenderer`] is the
//! `struct GBVideoRenderer` the machine calls; [`RendererControl`] is the part the facade reads
//! and writes.

use std::cell::RefCell;
use std::rc::Rc;

use gb_machine::Renderer;
use gb_video::{GbModel, VideoRenderer};

/// `GB_VIDEO_HORIZONTAL_PIXELS`.
pub const GB_VIDEO_HORIZONTAL_PIXELS: u32 = 160;
/// `GB_VIDEO_VERTICAL_PIXELS`.
pub const GB_VIDEO_VERTICAL_PIXELS: u32 = 144;

/// The shared renderer state. The facade mutates the layer flags and offsets through
/// [`SoftwareRenderer::control`]; the video unit mutates the palette and the counters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RendererControl {
    /// `mColor* outputBuffer != NULL`.
    pub has_output_buffer: bool,
    /// `renderer->outputBufferStride`.
    pub output_stride: usize,
    /// The model the renderer was initialised with.
    pub model: u8,
    /// `sgbBorders`.
    pub borders: bool,
    /// `disableBG`.
    pub disable_bg: bool,
    /// `disableWIN`.
    pub disable_win: bool,
    /// `disableOBJ`.
    pub disable_obj: bool,
    /// `offsetScx`.
    pub offset_scx: i16,
    /// `offsetScy`.
    pub offset_scy: i16,
    /// `offsetWx`.
    pub offset_wx: i16,
    /// `offsetWy`.
    pub offset_wy: i16,
    /// `objOffsetX`.
    pub obj_offset_x: i16,
    /// `objOffsetY`.
    pub obj_offset_y: i16,
    /// `renderer->palette` as transmitted by `writePalette`.
    pub palette: [u16; 64],
    /// `sgbRenderMode`.
    pub sgb_render_mode: i32,
    /// `drawRange` calls.
    pub draw_calls: u64,
    /// `finishScanline` calls.
    pub scanlines: u64,
    /// `finishFrame` calls.
    pub frames: u64,
    /// `writeVideoRegister` calls.
    pub register_writes: u64,
    /// `writeVRAM` calls.
    pub vram_writes: u64,
    /// `writeOAM` calls.
    pub oam_writes: u64,
    /// `writeSGBPacket` calls.
    pub sgb_packets: u64,
    /// `init` calls.
    pub init_calls: u64,
    /// `deinit` calls.
    pub deinit_calls: u64,
}

impl Default for RendererControl {
    fn default() -> Self {
        Self {
            has_output_buffer: false,
            output_stride: 0,
            model: 0,
            borders: false,
            disable_bg: false,
            disable_win: false,
            disable_obj: false,
            offset_scx: 0,
            offset_scy: 0,
            offset_wx: 0,
            offset_wy: 0,
            obj_offset_x: 0,
            obj_offset_y: 0,
            palette: [0; 64],
            sgb_render_mode: 0,
            draw_calls: 0,
            scanlines: 0,
            frames: 0,
            register_writes: 0,
            vram_writes: 0,
            oam_writes: 0,
            sgb_packets: 0,
            init_calls: 0,
            deinit_calls: 0,
        }
    }
}

/// The software renderer the facade installs (`GBVideoSoftwareRendererCreate`).
///
/// It keeps its own output buffer, sized by the model and the SGB border flag, exactly where
/// `core.c`'s `outputBuffer`/`outputBufferStride` live. The pixel FIFO is not modelled; the
/// counters and palette shadow are what the differential tests compare.
pub struct SoftwareRenderer {
    /// The state the facade shares.
    pub control: Rc<RefCell<RendererControl>>,
    output: Vec<u32>,
    stride: usize,
}

impl SoftwareRenderer {
    /// `GBVideoSoftwareRendererCreate`.
    #[must_use]
    pub fn new(control: Rc<RefCell<RendererControl>>) -> Self {
        let mut renderer = Self {
            control,
            output: Vec::new(),
            stride: 0,
        };
        renderer.resize();
        renderer
    }

    fn resize(&mut self) {
        let control = self.control.borrow();
        let (width, height) = if control.model & 0x20 != 0 && control.borders {
            (256, 224)
        } else {
            (GB_VIDEO_HORIZONTAL_PIXELS, GB_VIDEO_VERTICAL_PIXELS)
        };
        self.stride = width as usize;
        let size = self.stride * height as usize;
        self.output.resize(size, 0);
    }

    /// The output buffer and stride (`getPixels`).
    #[must_use]
    pub fn output(&self) -> (usize, &[u32]) {
        (self.stride, &self.output)
    }

    /// Replaces the output buffer (`putPixels`).
    pub fn set_output(&mut self, buffer: &[u32], stride: usize) {
        self.output.clear();
        self.output.extend_from_slice(buffer);
        self.stride = stride;
    }

    /// The shared control state.
    #[must_use]
    pub fn control(&self) -> &Rc<RefCell<RendererControl>> {
        &self.control
    }
}

impl VideoRenderer for SoftwareRenderer {
    fn init(&mut self, model: GbModel, borders: bool) {
        {
            let mut control = self.control.borrow_mut();
            control.model = model.0;
            control.borders = borders;
            control.init_calls += 1;
        }
        self.resize();
    }

    fn deinit(&mut self) {
        self.control.borrow_mut().deinit_calls += 1;
    }

    fn write_video_register(&mut self, _address: u16, value: u8) -> u8 {
        self.control.borrow_mut().register_writes += 1;
        value
    }

    fn write_sgb_packet(&mut self, _data: &[u8]) {
        self.control.borrow_mut().sgb_packets += 1;
    }

    fn write_vram(&mut self, _address: u16) {
        self.control.borrow_mut().vram_writes += 1;
    }

    fn write_oam(&mut self, _oam: u16) {
        self.control.borrow_mut().oam_writes += 1;
    }

    fn write_palette(&mut self, index: i32, value: u16) {
        let mut control = self.control.borrow_mut();
        if let Some(slot) = usize::try_from(index)
            .ok()
            .and_then(|index| control.palette.get_mut(index))
        {
            *slot = value;
        }
    }

    fn draw_range(&mut self, _start_x: i32, _end_x: i32, _y: i32) {
        self.control.borrow_mut().draw_calls += 1;
    }

    fn finish_scanline(&mut self, _y: i32) {
        self.control.borrow_mut().scanlines += 1;
    }

    fn finish_frame(&mut self) {
        self.control.borrow_mut().frames += 1;
    }

    fn enable_sgb_border(&mut self, enable: bool) {
        self.control.borrow_mut().borders = enable;
        self.resize();
    }

    fn set_sgb_render_mode(&mut self, mode: i32) {
        self.control.borrow_mut().sgb_render_mode = mode;
    }
}

impl Renderer for SoftwareRenderer {
    fn get_pixels(&self) -> (usize, &[u32]) {
        self.output()
    }
}

/// `enum GBLayer` values used by [`crate::GbCore::enable_video_layer`].
pub const GB_LAYER_BACKGROUND: u32 = 0;
/// `GB_LAYER_WINDOW`.
pub const GB_LAYER_WINDOW: u32 = 1;
/// `GB_LAYER_OBJ`.
pub const GB_LAYER_OBJ: u32 = 2;
