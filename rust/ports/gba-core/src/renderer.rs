//! Renderer-facing state owned by `struct GBACore`.
//!
//! `core.c` does not draw; it selects a renderer, hands it a framebuffer, and forwards the
//! debugger's layer toggles and offsets into the software renderer's fields. Those are the
//! fields modelled here. Drawing itself belongs to `gba-video`'s [`gba_video::VideoRenderer`]
//! seam: [`SoftwareRenderer`] is the default renderer object the board associates, and it stores
//! the buffers a real renderer would draw into.

use gba_video::VideoRenderer;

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

/// The renderer object the board associates by default.
///
/// `core.c` uses `GBAVideoSoftwareRenderer`, whose drawing lives in
/// `renderers/software-*.c`; that code is not part of this unit. The object records the
/// framebuffer hand-off and delegates register writes to the dummy masks, which is the same
/// observable state `core.c` maintains.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoftwareRenderer {
    /// Copy of the state `core.c` manipulates.
    pub state: RendererState,
    /// Whether a scanline was drawn since the last frame.
    pub drew_scanline: bool,
    /// Whether `finishFrame` ran.
    pub frame_finished: bool,
    /// Frames presented (`mAVStream::postVideoFrame` calls live in the frontend).
    pub frames_presented: u32,
}

impl VideoRenderer for SoftwareRenderer {
    fn reset(&mut self) {
        self.drew_scanline = false;
        self.frame_finished = false;
    }

    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        gba_video::mask_video_register(address, value)
    }

    fn draw_scanline<H: gba_video::VideoHost + ?Sized>(&mut self, _host: &H, _y: i32) {
        self.drew_scanline = true;
    }

    fn finish_frame<H: gba_video::VideoHost + ?Sized>(&mut self, _host: &H) {
        self.frame_finished = true;
        self.frames_presented = self.frames_presented.wrapping_add(1);
    }
}
