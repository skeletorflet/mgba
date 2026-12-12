#![allow(dead_code)]
//! Hidden OpenGL context used by the differential tests.
//!
//! The renderer is exercised through a framebuffer object, never through the window surface, so
//! the window stays invisible. If no GL 3.3 context can be created the tests fail loudly with the
//! driver error instead of silently skipping.

use glutin::config::ConfigTemplateBuilder;
use glutin::context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version};
use glutin::display::GetGlDisplay;
use glutin::prelude::*;
use glutin::surface::{Surface, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use raw_window_handle::HasWindowHandle;
use winit::dpi::PhysicalSize;
use winit::event_loop::EventLoop;
#[cfg(windows)]
use winit::platform::windows::EventLoopBuilderExtWindows;
use winit::window::{Window, WindowAttributes};

/// Owns a current GL 3.3 context, its hidden window and surface.
pub struct TestContext {
    /// The loaded GL function table. Declared first so it drops before the context.
    pub gl: glow::Context,
    _surface: Surface<WindowSurface>,
    _context: PossiblyCurrentContext,
    _window: Window,
    _event_loop: EventLoop<()>,
}

impl TestContext {
    /// Creates a hidden window with a desktop OpenGL 3.3 core context.
    pub fn new() -> Result<Self, String> {
        let mut builder = EventLoop::builder();
        #[cfg(windows)]
        builder.with_any_thread(true);
        let event_loop = builder.build().map_err(|e| e.to_string())?;
        let window_attributes = WindowAttributes::default()
            .with_visible(false)
            .with_inner_size(PhysicalSize::new(16u32, 16u32));
        let template = ConfigTemplateBuilder::new();
        let (window, config) = DisplayBuilder::new()
            .with_window_attributes(Some(window_attributes))
            .build(&event_loop, template, |mut configs| {
                configs.next().expect("no OpenGL framebuffer configuration")
            })
            .map_err(|e| e.to_string())?;
        let window = window.ok_or_else(|| "glutin did not create a window".to_string())?;
        let raw_window_handle = window.window_handle().map_err(|e| e.to_string())?.as_raw();
        let display = config.display();
        let context_attributes = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw_window_handle));
        let not_current = unsafe {
            display
                .create_context(&config, &context_attributes)
                .map_err(|e| e.to_string())?
        };
        let surface_attributes = window
            .build_surface_attributes(Default::default())
            .map_err(|e| e.to_string())?;
        let surface = unsafe {
            display
                .create_window_surface(&config, &surface_attributes)
                .map_err(|e| e.to_string())?
        };
        let context = not_current
            .make_current(&surface)
            .map_err(|e| e.to_string())?;
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|symbol| display.get_proc_address(symbol))
        };
        Ok(Self {
            gl,
            _surface: surface,
            _context: context,
            _window: window,
            _event_loop: event_loop,
        })
    }

    /// `glGetString(GL_VERSION)`, for the test report.
    pub fn version(&self) -> String {
        use glow::HasContext;
        unsafe { self.gl.get_parameter_string(glow::VERSION) }
    }
}

use std::sync::{Mutex, MutexGuard};

use gba_gl_renderer::renderer::Host;

/// VRAM size for the GBA.
pub const VRAM_SIZE: usize = 0x18000;
/// Palette RAM halfwords.
pub const PALETTE_WORDS: usize = 512;
/// OAM halfwords.
pub const OAM_WORDS: usize = 512;

/// Machine memory shared by both renderers.
pub struct Memory {
    pub vram: Vec<u8>,
    pub palette: Vec<u16>,
    pub oam: Vec<u16>,
}

impl Memory {
    #[must_use]
    pub fn new() -> Self {
        Self {
            vram: vec![0; VRAM_SIZE],
            palette: vec![0; PALETTE_WORDS],
            oam: vec![0; OAM_WORDS],
        }
    }

    pub fn vram16(&mut self, address: usize, value: u16) {
        self.vram[address..address + 2].copy_from_slice(&value.to_le_bytes());
    }

    pub fn oam_obj(&mut self, index: usize, a: u16, b: u16, c: u16) {
        let base = index * 4;
        self.oam[base] = a;
        self.oam[base + 1] = b;
        self.oam[base + 2] = c;
        self.oam[base + 3] = 0;
    }

    pub fn oam_matrix(&mut self, index: usize, a: i16, b: i16, c: i16, d: i16) {
        let base = index * 16;
        self.oam[base + 3] = a as u16;
        self.oam[base + 7] = b as u16;
        self.oam[base + 11] = c as u16;
        self.oam[base + 15] = d as u16;
    }
}

impl Default for Memory {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for Memory {
    fn vram(&self) -> &[u8] {
        &self.vram
    }

    fn palette(&self) -> &[u16] {
        &self.palette
    }

    fn oam(&self) -> &[u16] {
        &self.oam
    }
}

impl gba_software_renderer::RendererHost for Memory {
    fn vram(&self) -> &[u8] {
        &self.vram
    }

    fn palette(&self) -> &[u16] {
        &self.palette
    }

    fn oam(&self) -> &[u16] {
        &self.oam
    }
}

static GL_LOCK: Mutex<()> = Mutex::new(());

/// Serializes GL contexts; window-class registration and drivers are not always thread-safe.
pub fn gl_lock() -> MutexGuard<'static, ()> {
    GL_LOCK.lock().unwrap_or_else(|error| error.into_inner())
}
