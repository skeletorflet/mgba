//! Rust port of mGBA's OpenGL video backend and GBA GL renderer.
//!
//! Ported from `src/platform/opengl/{gl,gles2}.c`, `src/feature/video-backend.c` and
//! `src/gba/renderers/gl.c`.
//!
//! - [`backend`] is the shader-based `VideoBackend` (`mGLES2Context`) with GL/GLES shader
//!   compile/link helpers, texture uploads, context/version handling and error reporting.
//! - [`renderer`] is the GBA GL renderer: register shadow state, VRAM/palette/OAM caching and the
//!   original multi-pass draw pipeline.
//!
//! The public API is safe Rust. All `unsafe` GL entry points are confined to [`backend::Ctx`].

pub mod backend;
pub mod renderer;
pub mod shaders;

pub use backend::{
    Backend, Ctx, GlError, GlInfo, Layer, Rectangle, Shader, ShaderConfig, ShaderUniform,
    TexFormat, Uniform, UniformKind, UniformValue, VIDEO_LAYER_BACKGROUND, VIDEO_LAYER_BEZEL,
    VIDEO_LAYER_IMAGE, VIDEO_LAYER_MAX, VIDEO_LAYER_OVERLAY0,
};
pub use renderer::{
    BASE_TILE, GBA_VIDEO_HORIZONTAL_PIXELS, GBA_VIDEO_OBJ_SIZES, GBA_VIDEO_VERTICAL_PIXELS, Host,
    OBJ_HBLANK_FREE_LENGTH, OBJ_LENGTH, OPENGL_MAGIC, Renderer, reg,
};
