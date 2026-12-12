//! SDL2 window, presentation and scaling, ported from `sw-sdl2.c`, `gl-sdl.c` and
//! `gl-common.c`.
//!
//! [`SoftwareVideo`] is the streaming-texture path: the renderer's `0x00BBGGRR` words are
//! converted once per frame into an RGB565 texture at the machine's maximum frame size (240x160
//! GBA, 256x224 GB with SGB border), and the visible rectangle is copied to a logical-size
//! renderer that keeps the aspect ratio and enables integer scaling.
//!
//! [`GlPresenter`] is the `gl-sdl.c` path: an SDL OpenGL window and context, a one-quad shader
//! that draws the GBA GL renderer's output texture, and `SDL_GL_SwapWindow`. The GBA renderer
//! itself lives in [`crate::gba`]; this module only owns the window, the context and the blit.
//! `Video::new_gl` falls back to the software path when SDL cannot create the context.
//!
//! Pause draws two bars over the last frame in both paths.

use std::sync::Arc;

use glow::HasContext as _;
use sdl2::VideoSubsystem;
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect;
use sdl2::render::{BlendMode, Texture, WindowCanvas};
use sdl2::video::{FullscreenType, GLContext, GLProfile, Window, WindowBuilder};

use crate::GlFrame;
use crate::frame_to_rgb565;

/// `--scale`/`-1`..`-8`; zero and negative multipliers mean 1x.
#[must_use]
pub const fn clamped_scale(multiplier: i32) -> u32 {
    if multiplier < 1 {
        1
    } else if multiplier > 8 {
        8
    } else {
        multiplier as u32
    }
}

/// The initial window size for a visible frame and a scale multiplier.
#[must_use]
pub const fn window_size(base: (u32, u32), scale: u32) -> (u32, u32) {
    (base.0 * scale, base.1 * scale)
}

/// Viewport state: the integer scale multiplier and the fullscreen flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    scale: u32,
    fullscreen: bool,
}

impl Viewport {
    /// `multiplier` is the parsed `--scale`/`-N` value (`0` means unset).
    #[must_use]
    pub const fn new(multiplier: i32, fullscreen: bool) -> Self {
        Self {
            scale: clamped_scale(multiplier),
            fullscreen,
        }
    }

    #[must_use]
    pub const fn scale(self) -> u32 {
        self.scale
    }

    #[must_use]
    pub const fn fullscreen(self) -> bool {
        self.fullscreen
    }

    #[must_use]
    pub const fn window_size(self, base: (u32, u32)) -> (u32, u32) {
        window_size(base, self.scale)
    }

    /// Flips the flag after SDL accepted the transition.
    pub const fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
    }
}

/// The streaming-texture presentation (`sw-sdl2.c`).
pub struct SoftwareVideo {
    canvas: WindowCanvas,
    texture: Texture,
    texture_width: u32,
    texture_height: u32,
    width: u32,
    height: u32,
    viewport: Viewport,
    rgb565: Vec<u8>,
}

impl SoftwareVideo {
    fn new(
        video: &VideoSubsystem,
        title: &str,
        base: (u32, u32),
        max: (u32, u32),
        viewport: Viewport,
    ) -> Result<Self, String> {
        let (width, height) = viewport.window_size(base);
        let window = WindowBuilder::new(video, title, width, height)
            .position_centered()
            .resizable()
            .build()
            .map_err(|error| format!("could not create window: {error}"))?;
        let mut canvas = window
            .into_canvas()
            .build()
            .map_err(|error| format!("could not create renderer: {error}"))?;
        canvas
            .set_logical_size(base.0, base.1)
            .map_err(|error| format!("could not set logical size: {error}"))?;
        // Some drivers (notably the dummy one) do not implement integer scaling; aspect ratio
        // and logical sizing still hold without it.
        let _ = canvas.set_integer_scale(true);
        if viewport.fullscreen() {
            let _ = canvas.window_mut().set_fullscreen(FullscreenType::Desktop);
        }
        let texture = canvas
            .create_texture_streaming(PixelFormatEnum::RGB565, max.0, max.1)
            .map_err(|error| format!("could not create streaming texture: {error}"))?;
        Ok(Self {
            canvas,
            texture,
            texture_width: max.0,
            texture_height: max.1,
            width: base.0,
            height: base.1,
            viewport,
            rgb565: Vec::new(),
        })
    }

    fn present(
        &mut self,
        pixels: &[u32],
        stride: usize,
        width: u32,
        height: u32,
        paused: bool,
    ) -> Result<(), String> {
        if (width, height) != (self.width, self.height) {
            self.width = width;
            self.height = height;
            self.canvas
                .set_logical_size(width, height)
                .map_err(|error| format!("could not set logical size: {error}"))?;
            if !self.viewport.fullscreen() {
                self.canvas
                    .window_mut()
                    .set_size(
                        width * self.viewport.scale(),
                        height * self.viewport.scale(),
                    )
                    .map_err(|error| format!("could not resize window: {error}"))?;
            }
        }
        frame_to_rgb565(
            pixels,
            stride,
            usize::try_from(width).unwrap_or(0),
            usize::try_from(height).unwrap_or(0),
            usize::try_from(self.texture_width).unwrap_or(0),
            usize::try_from(self.texture_height).unwrap_or(0),
            &mut self.rgb565,
        );
        self.texture
            .update(
                None,
                &self.rgb565,
                usize::try_from(self.texture_width * 2).unwrap_or(0),
            )
            .map_err(|error| format!("could not update texture: {error}"))?;
        self.canvas.set_draw_color(Color::RGB(0, 0, 0));
        self.canvas.clear();
        self.canvas
            .copy(&self.texture, Some(Rect::new(0, 0, width, height)), None)
            .map_err(|error| format!("could not copy texture: {error}"))?;
        if paused {
            self.draw_pause_bars();
        }
        self.canvas.present();
        Ok(())
    }

    fn draw_pause_bars(&mut self) {
        self.canvas.set_blend_mode(BlendMode::Blend);
        self.canvas.set_draw_color(Color::RGBA(255, 255, 255, 200));
        let bar_width = (self.width / 12).max(2);
        let bar_height = (self.height / 3).max(4);
        let gap = bar_width;
        let top = (self.height - bar_height) / 2;
        let left = self.width / 2 - bar_width - gap / 2;
        let right = self.width / 2 + gap / 2;
        let _ = self
            .canvas
            .fill_rect(Rect::new(left as i32, top as i32, bar_width, bar_height));
        let _ = self
            .canvas
            .fill_rect(Rect::new(right as i32, top as i32, bar_width, bar_height));
        self.canvas.set_blend_mode(BlendMode::None);
    }

    fn toggle_fullscreen(&mut self) {
        let target = if self.viewport.fullscreen() {
            FullscreenType::Off
        } else {
            FullscreenType::Desktop
        };
        if self.canvas.window_mut().set_fullscreen(target).is_ok() {
            self.viewport.toggle_fullscreen();
        }
    }
}

/// The OpenGL presentation (`gl-sdl.c`/`gl-common.c`).
pub struct GlPresenter {
    window: Window,
    context: GLContext,
    glow: Arc<glow::Context>,
    program: glow::Program,
    vertex_buffer: glow::Buffer,
    viewport: Viewport,
}

impl GlPresenter {
    fn new(
        video: &VideoSubsystem,
        title: &str,
        base: (u32, u32),
        viewport: Viewport,
        es: bool,
    ) -> Result<Self, String> {
        if es {
            // `SDL_GL_CONTEXT_PROFILE_ES` + ES 2.0, the attributes the C `BUILD_GLES2` build
            // implies. They must be set before the window is created; a driver without ES
            // support fails the context creation below rather than silently giving desktop GL.
            let attributes = video.gl_attr();
            attributes.set_context_profile(GLProfile::GLES);
            attributes.set_context_version(2, 0);
        }
        let (width, height) = viewport.window_size(base);
        let window = WindowBuilder::new(video, title, width, height)
            .position_centered()
            .resizable()
            .opengl()
            .build()
            .map_err(|error| format!("could not create GL window: {error}"))?;
        let context = window
            .gl_create_context()
            .map_err(|error| format!("could not create GL context: {error}"))?;
        window
            .gl_make_current(&context)
            .map_err(|error| format!("could not make GL context current: {error}"))?;
        let _ = video.gl_set_swap_interval(sdl2::video::SwapInterval::VSync);
        // SAFETY: the context was just made current on this thread, and `glow` only stores the
        // loader results; every entry point is called while this context stays current.
        let glow = unsafe {
            glow::Context::from_loader_function(|name| {
                video.gl_get_proc_address(name) as *const std::ffi::c_void
            })
        };
        let glow = Arc::new(glow);
        let mut presenter = Self::with_context(window, context, glow, viewport)?;
        if viewport.fullscreen() {
            let _ = presenter.window.set_fullscreen(FullscreenType::Desktop);
        }
        Ok(presenter)
    }

    fn with_context(
        window: Window,
        context: GLContext,
        glow: Arc<glow::Context>,
        viewport: Viewport,
    ) -> Result<Self, String> {
        let gl = &*glow;
        // SAFETY: the SDL GL context is current on this thread for the whole call.
        unsafe {
            let program = gl.create_program().map_err(|error| error.to_string())?;
            let vertex = compile(
                gl,
                glow::VERTEX_SHADER,
                "attribute vec2 position; attribute vec2 uv; varying vec2 v_uv;
                 void main() { v_uv = uv; gl_Position = vec4(position, 0.0, 1.0); }",
            )?;
            let fragment = compile(
                gl,
                glow::FRAGMENT_SHADER,
                "varying vec2 v_uv; uniform sampler2D image;
                 void main() { gl_FragColor = texture2D(image, v_uv); }",
            )?;
            gl.attach_shader(program, vertex);
            gl.attach_shader(program, fragment);
            gl.link_program(program);
            gl.detach_shader(program, vertex);
            gl.detach_shader(program, fragment);
            gl.delete_shader(vertex);
            gl.delete_shader(fragment);
            if !gl.get_program_link_status(program) {
                let log = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(format!("GL presenter shader link failed: {log}"));
            }
            let vertex_buffer = gl.create_buffer().map_err(|error| error.to_string())?;
            Ok(Self {
                window,
                context,
                glow,
                program,
                vertex_buffer,
                viewport,
            })
        }
    }

    /// The glow context, for the GBA GL renderer.
    ///
    /// The borrow is `'static` only in the sense that [`Arc`] keeps the loader table alive; the
    /// renderer is dropped before this presenter (it lives on the core, which is dropped before
    /// the video in `main`).
    fn glow(&self) -> &'static glow::Context {
        let raw = Arc::as_ptr(&self.glow);
        // SAFETY: `glow` is kept alive by the `Arc` stored in `self`.
        unsafe { &*raw }
    }

    fn present(&mut self, frame: GlFrame, paused: bool) -> Result<(), String> {
        let gl = &*self.glow;
        let (drawable_width, drawable_height) = self.window.drawable_size();
        let (drawable_width, drawable_height) = (
            i32::try_from(drawable_width).unwrap_or(240),
            i32::try_from(drawable_height).unwrap_or(160),
        );
        let (frame_width, frame_height) = (
            i32::try_from(frame.width).unwrap_or(240),
            i32::try_from(frame.height).unwrap_or(160),
        );
        let (x, y, width, height) = fit(drawable_width, drawable_height, frame_width, frame_height);
        // SAFETY: the context is current and all objects below belong to it.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.viewport(0, 0, drawable_width, drawable_height);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(self.program));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(frame.texture));
            if let Some(location) = gl.get_uniform_location(self.program, "image") {
                gl.uniform_1_i32(Some(&location), 0);
            }
            gl.viewport(x, y, width, height);
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vertex_buffer));
            let vertices: [f32; 16] = [
                -1.0, -1.0, 0.0, 1.0, // bottom-left: texture row 0 is the top
                1.0, -1.0, 1.0, 1.0, // bottom-right
                -1.0, 1.0, 0.0, 0.0, // top-left
                1.0, 1.0, 1.0, 0.0, // top-right
            ];
            let bytes = std::slice::from_raw_parts(
                vertices.as_ptr().cast::<u8>(),
                std::mem::size_of_val(&vertices),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            if let Some(location) = gl.get_attrib_location(self.program, "position") {
                gl.enable_vertex_attrib_array(location);
                gl.vertex_attrib_pointer_f32(location, 2, glow::FLOAT, false, 16, 0);
            }
            if let Some(location) = gl.get_attrib_location(self.program, "uv") {
                gl.enable_vertex_attrib_array(location);
                gl.vertex_attrib_pointer_f32(location, 2, glow::FLOAT, false, 16, 8);
            }
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            if let Some(location) = gl.get_attrib_location(self.program, "position") {
                gl.disable_vertex_attrib_array(location);
            }
            if let Some(location) = gl.get_attrib_location(self.program, "uv") {
                gl.disable_vertex_attrib_array(location);
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            if paused {
                draw_pause_bars(gl, drawable_height, x, y, width, height);
            }
            gl.use_program(None);
        }
        self.window.gl_swap_window();
        Ok(())
    }

    fn toggle_fullscreen(&mut self) {
        let target = if self.viewport.fullscreen() {
            FullscreenType::Off
        } else {
            FullscreenType::Desktop
        };
        if self.window.set_fullscreen(target).is_ok() {
            self.viewport.toggle_fullscreen();
        }
    }
}

impl Drop for GlPresenter {
    fn drop(&mut self) {
        let gl = &*self.glow;
        // SAFETY: the context is still current and current objects are alive.
        unsafe {
            gl.delete_program(self.program);
            gl.delete_buffer(self.vertex_buffer);
        }
        let _ = &self.context; // released after the window, before `glow`.
    }
}

/// The GL frame rectangle inside a drawable, keeping the aspect ratio and preferring an integer
/// scale (matching `mSDLGLDoViewport`'s recenter behaviour).
#[must_use]
pub fn fit(
    drawable_width: i32,
    drawable_height: i32,
    frame_width: i32,
    frame_height: i32,
) -> (i32, i32, i32, i32) {
    if frame_width <= 0 || frame_height <= 0 || drawable_width <= 0 || drawable_height <= 0 {
        return (0, 0, drawable_width.max(1), drawable_height.max(1));
    }
    let mut scale = (drawable_width / frame_width).min(drawable_height / frame_height);
    if scale < 1 {
        // Smaller than 1x: fit fractionally instead of cropping.
        let scale_x = drawable_width as f32 / frame_width as f32;
        let scale_y = drawable_height as f32 / frame_height as f32;
        let width = (frame_width as f32 * scale_x.min(scale_y)).round() as i32;
        let height = (frame_height as f32 * scale_x.min(scale_y)).round() as i32;
        return (
            (drawable_width - width) / 2,
            (drawable_height - height) / 2,
            width.max(1),
            height.max(1),
        );
    }
    scale = scale.max(1);
    let width = frame_width * scale;
    let height = frame_height * scale;
    (
        (drawable_width - width) / 2,
        (drawable_height - height) / 2,
        width,
        height,
    )
}

fn compile(gl: &glow::Context, kind: u32, source: &str) -> Result<glow::Shader, String> {
    // SAFETY: the caller holds the current context.
    unsafe {
        let shader = gl.create_shader(kind).map_err(|error| error.to_string())?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            return Err(format!("GL presenter shader compile failed: {log}"));
        }
        Ok(shader)
    }
}

fn draw_pause_bars(
    gl: &glow::Context,
    drawable_height: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) {
    // The GL viewport origin is the bottom-left; the bars are vertically symmetric, so the
    // software overlay's top offset maps to a bottom offset of the same size.
    let bar_width = (width / 12).max(2);
    let bar_height = (height / 3).max(4);
    let gap = bar_width;
    let left = x + width / 2 - bar_width - gap / 2;
    let right = x + width / 2 + gap / 2;
    let bottom = y + (height - bar_height) / 2;
    // SAFETY: the caller holds the current context.
    unsafe {
        gl.enable(glow::SCISSOR_TEST);
        gl.clear_color(1.0, 1.0, 1.0, 0.784);
        gl.scissor(left, bottom, bar_width, bar_height);
        gl.clear(glow::COLOR_BUFFER_BIT);
        gl.scissor(right, bottom, bar_width, bar_height);
        gl.clear(glow::COLOR_BUFFER_BIT);
        gl.disable(glow::SCISSOR_TEST);
        let _ = drawable_height;
    }
}

/// The window and the selected presentation path.
pub enum Video {
    /// Streaming-texture presentation (`sw-sdl2.c`), used for Game Boy and the GL fallback.
    Software(SoftwareVideo),
    /// OpenGL presentation (`gl-sdl.c`).
    Gl(GlPresenter),
}

impl Video {
    /// Creates the software presentation path.
    pub fn new(
        video: &VideoSubsystem,
        title: &str,
        base: (u32, u32),
        max: (u32, u32),
        scale: u32,
        fullscreen: bool,
    ) -> Result<Self, String> {
        let viewport = Viewport {
            scale: clamped_scale(i32::try_from(scale).unwrap_or(1)),
            fullscreen,
        };
        Ok(Self::Software(SoftwareVideo::new(
            video, title, base, max, viewport,
        )?))
    }

    /// Creates the OpenGL presentation path, or an error when SDL cannot provide a context.
    pub fn new_gl(
        video: &VideoSubsystem,
        title: &str,
        base: (u32, u32),
        scale: u32,
        fullscreen: bool,
    ) -> Result<Self, String> {
        Self::new_gl_profile(video, title, base, scale, fullscreen, false)
    }

    /// Creates the OpenGL presentation path, explicitly requesting an OpenGL ES 2 profile.
    ///
    /// This is the `BUILD_GLES2` path: `gles2-sdl.c` links GLES and the renderer selects its ES
    /// shaders from `GL_VERSION`. SDL rejects the context when the driver has no ES support,
    /// which the caller turns into the same software fallback as any other GL failure.
    pub fn new_gl_es(
        video: &VideoSubsystem,
        title: &str,
        base: (u32, u32),
        scale: u32,
        fullscreen: bool,
    ) -> Result<Self, String> {
        Self::new_gl_profile(video, title, base, scale, fullscreen, true)
    }

    fn new_gl_profile(
        video: &VideoSubsystem,
        title: &str,
        base: (u32, u32),
        scale: u32,
        fullscreen: bool,
        es: bool,
    ) -> Result<Self, String> {
        let viewport = Viewport {
            scale: clamped_scale(i32::try_from(scale).unwrap_or(1)),
            fullscreen,
        };
        Ok(Self::Gl(GlPresenter::new(
            video, title, base, viewport, es,
        )?))
    }

    /// The glow context for the GBA GL renderer, when GL presentation was selected.
    #[must_use]
    pub fn gl_context(&self) -> Option<&'static glow::Context> {
        match self {
            Self::Software(_) => None,
            Self::Gl(presenter) => Some(presenter.glow()),
        }
    }

    /// Whether the OpenGL path is active.
    #[must_use]
    pub const fn is_gl(&self) -> bool {
        matches!(self, Self::Gl(_))
    }

    /// Uploads `pixels` and presents them on the software path.
    pub fn present(
        &mut self,
        pixels: &[u32],
        stride: usize,
        width: u32,
        height: u32,
        paused: bool,
    ) -> Result<(), String> {
        match self {
            Self::Software(video) => video.present(pixels, stride, width, height, paused),
            Self::Gl(_) => Ok(()),
        }
    }

    /// Presents an already-rendered GL frame (`gl-sdl.c`'s swap).
    pub fn present_gl(&mut self, frame: GlFrame, paused: bool) -> Result<(), String> {
        match self {
            Self::Gl(presenter) => presenter.present(frame, paused),
            Self::Software(_) => Ok(()),
        }
    }

    pub fn toggle_fullscreen(&mut self) {
        match self {
            Self::Software(video) => video.toggle_fullscreen(),
            Self::Gl(presenter) => presenter.toggle_fullscreen(),
        }
    }

    #[must_use]
    pub const fn fullscreen(&self) -> bool {
        match self {
            Self::Software(video) => video.viewport.fullscreen(),
            Self::Gl(presenter) => presenter.viewport.fullscreen(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_matches_the_graphics_parser() {
        assert_eq!(clamped_scale(0), 1);
        assert_eq!(clamped_scale(-3), 1);
        assert_eq!(clamped_scale(1), 1);
        assert_eq!(clamped_scale(8), 8);
        assert_eq!(clamped_scale(99), 8);
        assert_eq!(window_size((240, 160), 3), (720, 480));
        assert_eq!(window_size((160, 144), 1), (160, 144));
    }

    #[test]
    fn viewport_scales_and_toggles_fullscreen() {
        let mut viewport = Viewport::new(2, false);
        assert_eq!(viewport.scale(), 2);
        assert!(!viewport.fullscreen());
        assert_eq!(viewport.window_size((240, 160)), (480, 320));
        viewport.toggle_fullscreen();
        assert!(viewport.fullscreen());
        assert_eq!(viewport.window_size((240, 160)), (480, 320));
        viewport.toggle_fullscreen();
        assert!(!viewport.fullscreen());

        assert_eq!(Viewport::new(0, true).scale(), 1);
        assert_eq!(Viewport::new(-4, true).scale(), 1);
        assert_eq!(Viewport::new(9, true).scale(), 8);
    }

    #[test]
    fn gl_fit_uses_integer_scale_when_possible() {
        assert_eq!(fit(720, 480, 240, 160), (0, 0, 720, 480));
        assert_eq!(fit(800, 600, 240, 160), (40, 60, 720, 480));
        // Smaller than the frame: aspect-preserving fractional fit.
        let (x, y, width, height) = fit(120, 160, 240, 160);
        assert_eq!((x, width), (0, 120));
        assert_eq!(height, 80);
        assert_eq!(y, 40);
        // Degenerate drawable sizes stay non-zero so `glViewport` is always valid.
        let (_, _, width, height) = fit(0, 0, 240, 160);
        assert!(width > 0 && height > 0);
    }
}
