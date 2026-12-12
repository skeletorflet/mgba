//! Game Boy Advance OpenGL video sink (`Video > Renderer > OpenGL`).
//!
//! [`gba_gl_renderer`] is the port of mGBA's `src/gba/renderers/gl.c`: the machine calls the
//! same `reset`/`writeVideoRegister`/`drawScanline`/`finishFrame` hooks the software rasterizer
//! gets, but the drawing happens into the renderer's own framebuffers on eframe's glow context.
//! This module adapts those hooks to [`gba_core::VideoSink`] and reads the finished frame back.
//!
//! # Readback cost
//!
//! The GL renderer composites into an off-screen framebuffer; there is no path from its texture
//! into egui's texture atlas. Every presented frame is therefore copied to the CPU with
//! `glReadPixels` (after `glFinish`) and then converted from RGBA to the frontend's
//! `0x00BBGGRR` words, so the existing CPU effects, GPU GLSL presenter, screenshots, rewind ring
//! and recorder keep working unchanged. At the native 240x160 that is a 150 KiB synchronous
//! readback per frame; `with_pixels` caches the readback until the next `finish_frame` so a
//! frame with several consumers (texture update, rewind capture, screenshot) pays it once.
//!
//! The renderer is created lazily from the eframe context, and a shader compile/link failure is
//! reported to the caller, which installs the software sink again and shows an OSD warning.

use std::cell::RefCell;
use std::rc::Rc;

use eframe::glow;
use gba_core::{VideoMemory, VideoSink};
use gba_gl_renderer::{GBA_VIDEO_HORIZONTAL_PIXELS, GBA_VIDEO_VERTICAL_PIXELS, Host as GlHost};

const WIDTH: usize = GBA_VIDEO_HORIZONTAL_PIXELS as usize;
const HEIGHT: usize = GBA_VIDEO_VERTICAL_PIXELS as usize;

/// An owned handle to eframe's glow context.
///
/// [`gba_gl_renderer::Renderer`] borrows its context for the renderer's whole lifetime, while
/// eframe hands the window an [`std::sync::Arc`] and the session outlives any single frame.
/// This handle keeps a reference-counted owner alive and hands out a `'static` borrow whose
/// validity is bounded by that owner: the session releases the renderer in
/// [`crate::gba::GbaSession::disable_gl`] (called by `App::on_exit`) before this handle drops.
pub(crate) struct Context {
    raw: *const glow::Context,
    _owner: std::sync::Arc<glow::Context>,
}

impl Context {
    /// Keeps `owner` alive and records where the context lives.
    pub(crate) fn new(owner: std::sync::Arc<glow::Context>) -> Self {
        let raw = std::sync::Arc::as_ptr(&owner);
        Self { raw, _owner: owner }
    }

    /// The context as the renderer's `'static` borrow.
    ///
    /// The borrow must not outlive this handle: it is stored only in the session's GL
    /// renderer, which `App::on_exit` and every renderer switch release before the handle is
    /// dropped.
    pub(crate) fn reference(&self) -> &'static glow::Context {
        // SAFETY: `raw` came from `_owner` and that owner is kept alive here, so the pointer is
        // valid for as long as this handle exists.
        unsafe { &*self.raw }
    }
}

/// The host seam the GL renderer samples (`renderer->d.vram`/`palette`/`oam`).
struct MemoryHost<'a, 'b>(&'a VideoMemory<'b>);

impl GlHost for MemoryHost<'_, '_> {
    fn vram(&self) -> &[u8] {
        self.0.vram
    }

    fn palette(&self) -> &[u16] {
        self.0.palette
    }

    fn oam(&self) -> &[u16] {
        self.0.oam
    }
}

/// The live GL renderer plus the CPU copy presented to the rest of the frontend.
pub(crate) struct GlVideo {
    renderer: gba_gl_renderer::Renderer<'static>,
    staging: Vec<u32>,
    width: usize,
    height: usize,
    /// Whether `staging` holds the readback of the last finished frame.
    valid: bool,
    error: Option<String>,
}

impl GlVideo {
    /// Creates the renderer and its framebuffers on `gl`.
    ///
    /// # Errors
    ///
    /// Returns the driver's shader compile/link log or the GL object-creation error. The caller
    /// keeps the software sink and reports it as an OSD warning.
    pub(crate) fn new(
        gl: &'static glow::Context,
        memory: &VideoMemory<'_>,
    ) -> Result<Self, String> {
        let renderer = gba_gl_renderer::Renderer::new(gl, &MemoryHost(memory))
            .map_err(|error| error.to_string())?;
        let scale = usize::try_from(renderer.scale()).unwrap_or(1).max(1);
        let width = WIDTH * scale;
        let height = HEIGHT * scale;
        Ok(Self {
            renderer,
            staging: vec![0; width * height],
            width,
            height,
            valid: false,
            error: None,
        })
    }

    /// The driver's `GL_VERSION` string.
    pub(crate) fn version(&self) -> &str {
        &self.renderer.info().version
    }

    /// The last readback error, once.
    pub(crate) fn take_error(&mut self) -> Option<String> {
        self.error.take()
    }

    pub(crate) fn reset(&mut self, memory: &VideoMemory<'_>) {
        self.renderer.reset(&MemoryHost(memory));
        self.valid = false;
    }

    pub(crate) fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        self.renderer
            .write_video_register(u32::from(address), value)
    }

    pub(crate) fn draw_scanline(&mut self, memory: &VideoMemory<'_>, y: i32) {
        self.renderer.draw_scanline(&MemoryHost(memory), y);
    }

    pub(crate) fn finish_frame(&mut self) {
        self.renderer.finish_frame();
        self.valid = false;
    }

    pub(crate) fn write_vram(&mut self, address: u32) {
        self.renderer.write_vram(address);
    }

    pub(crate) fn write_palette(&mut self, address: u32, value: u16) {
        self.renderer.write_palette(address, value);
    }

    pub(crate) fn write_oam(&mut self, index: u32) {
        self.renderer.write_oam(index);
    }

    pub(crate) fn set_layer_offset(&mut self, id: usize, x: i32, y: i32) {
        self.renderer.set_layer_offset(id, x, y);
    }

    /// The finished frame as `0x00BBGGRR` words, read back from the GL output framebuffer.
    ///
    /// The readback is synchronous (`glFinish` + `glReadPixels`) and cached until the next
    /// [`GlVideo::finish_frame`]. The GL renderer's RGBA bytes are channel-packed exactly like
    /// the software rasterizer's words, so the CPU effects and the GLSL presenter see the same
    /// layout they always did.
    pub(crate) fn pixels(&mut self) -> (usize, &[u32]) {
        if self.valid {
            return (self.width, &self.staging);
        }
        let rgba = match self.renderer.get_pixels() {
            Ok(rgba) => rgba,
            Err(error) => {
                self.error = Some(format!("GBA OpenGL readback failed: {error}"));
                return (self.width, &self.staging);
            }
        };
        let needed = self.width * self.height;
        if rgba.len() < needed * 4 {
            self.error = Some(format!(
                "GBA OpenGL readback returned {} bytes, expected {}",
                rgba.len(),
                needed * 4
            ));
            return (self.width, &self.staging);
        }
        for (dest, source) in self.staging.iter_mut().zip(rgba.as_chunks::<4>().0) {
            *dest =
                u32::from(source[0]) | (u32::from(source[1]) << 8) | (u32::from(source[2]) << 16);
        }
        self.valid = true;
        (self.width, &self.staging)
    }

    /// `GBAVideoSoftwareRendererPutPixels`: shows a captured frame (rewind) until the GL
    /// renderer finishes the next one.
    pub(crate) fn put_pixels(&mut self, stride: usize, pixels: &[u32]) {
        if stride < self.width || pixels.len() < stride * self.height {
            return;
        }
        for y in 0..self.height {
            let source = &pixels[y * stride..y * stride + self.width];
            self.staging[y * self.width..(y + 1) * self.width].copy_from_slice(source);
        }
        self.valid = true;
    }
}

/// The [`VideoSink`] installed on the machine while OpenGL is selected.
pub(crate) struct Sink {
    pub(crate) state: Rc<RefCell<GlVideo>>,
}

impl VideoSink for Sink {
    fn reset(&mut self, memory: &VideoMemory<'_>) {
        self.state.borrow_mut().reset(memory);
    }

    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        self.state.borrow_mut().write_video_register(address, value)
    }

    fn draw_scanline(&mut self, memory: &VideoMemory<'_>, y: i32) {
        self.state.borrow_mut().draw_scanline(memory, y);
    }

    fn finish_frame(&mut self) {
        self.state.borrow_mut().finish_frame();
    }

    fn write_vram(&mut self, address: u32) {
        self.state.borrow_mut().write_vram(address);
    }

    fn write_palette(&mut self, address: u32, value: u16) {
        self.state.borrow_mut().write_palette(address, value);
    }

    fn write_oam(&mut self, index: u32) {
        self.state.borrow_mut().write_oam(index);
    }

    fn set_layer_offset(&mut self, id: usize, x: i32, y: i32) {
        self.state.borrow_mut().set_layer_offset(id, x, y);
    }
}
