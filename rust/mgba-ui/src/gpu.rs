//! GPU framebuffer presenter for `View > Shader`.
//!
//! eframe owns the egui painter, but with the `glow` backend it also gives the application a
//! real OpenGL context (and exposes it again in `on_exit`). This module uses that context to
//! draw the emulator framebuffer through a GLSL fragment shader from an
//! [`egui_glow::CallbackFn`] paint callback, so scanlines, the LCD grid and CRT run on the GPU.
//!
//! One program serves every mode: `u_effect` selects passthrough (0), scanlines (1), LCD grid
//! (2) or CRT (3), `u_intensity` is the menu's strength in `0.0..=1.0`, `u_time` drives the
//! CRT's slow phosphor shimmer and `u_resolution` converts the fragment's UV back to source
//! pixels so the scanline rows stay aligned with the framebuffer at any window scale. The
//! framebuffer is uploaded to one GL texture, reallocated only when its size changes; the
//! program, a VAO, the legacy vertex buffer and the callback closure are created once.
//! Sampling is `GL_NEAREST`, the correct filter for the default integer scaling.
//!
//! On GLSL 1.40+/ES 3.00 the quad comes from `gl_VertexID` and no vertex buffer is needed; the
//! 1.20/ES 1.00 path uploads four corners into a static vertex buffer.
//!
//! Shader sources are generated for the GLSL dialect egui_glow detected (desktop 1.20/1.40,
//! GL ES 1.00/3.00), matching its own shader selection. A shader that fails to compile or link
//! returns the driver's info log to the caller, which falls back to the CPU effect and shows a
//! warning.

use std::sync::{Arc, Mutex};

use eframe::egui_glow::{CallbackFn, Painter, ShaderVersion};
use eframe::glow::{self, HasContext as _};

use crate::effects::Effect;

/// The four corners of a full-viewport triangle strip, in normalised device coordinates.
const QUAD: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0];

/// Vertex shader body for a GLSL 1.40+/ES 3.00 context, using `gl_VertexID` for the quad.
///
/// The texture's first row is the framebuffer's top scanline, so the UV's V axis is flipped to
/// put V=0 at the top of the screen (the opposite convention to OpenGL's texture origin).
const VERTEX_ID: &str = r#"
{VARYING} vec2 v_uv;

void main() {
    vec2 position = vec2(
        (gl_VertexID & 1) == 0 ? -1.0 : 1.0,
        (gl_VertexID & 2) == 0 ? -1.0 : 1.0
    );
    v_uv = vec2(position.x * 0.5 + 0.5, 0.5 - position.y * 0.5);
    gl_Position = vec4(position, 0.0, 1.0);
}
"#;

/// Vertex shader body for GLSL 1.20/ES 1.00, which have no `gl_VertexID`.
const VERTEX_ATTRIB: &str = r#"
{ATTR} vec2 a_position;
{VARYING} vec2 v_uv;

void main() {
    v_uv = vec2(a_position.x * 0.5 + 0.5, 0.5 - a_position.y * 0.5);
    gl_Position = vec4(a_position, 0.0, 1.0);
}
"#;

/// Fragment shader body; `{VARYING}`, `{TEX}` and `{FRAG_OUT}` are dialect replacements.
///
/// The constants mirror [`crate::effects`]' CPU implementations so switching a GPU mode to its
/// fallback keeps the same look: 96/255 scanline darkening, 40/255 and 80/255 LCD lines and
/// crossings, 0.12 barrel curvature and a 0.45 vignette, all scaled by the intensity.
const FRAGMENT: &str = r#"
uniform sampler2D u_texture;
uniform vec2 u_resolution;
uniform float u_intensity;
uniform float u_time;
uniform int u_effect;
{VARYING} vec2 v_uv;

vec3 sampleFrame(vec2 uv) {
    return {TEX}(u_texture, clamp(uv, vec2(0.0), vec2(1.0))).rgb;
}

float scanFactor(float y) {
    float row = floor(y * u_resolution.y);
    return 1.0 - 0.376 * u_intensity * mod(row, 2.0);
}

void main() {
    vec3 color;
    if (u_effect == 1) {
        color = sampleFrame(v_uv) * scanFactor(v_uv.y);
    } else if (u_effect == 2) {
        vec2 cell = floor(v_uv * u_resolution);
        float row = mod(cell.y, 2.0);
        float column = mod(cell.x, 2.0);
        float line = 1.0 - 0.157 * u_intensity;
        float crossing = 1.0 - 0.314 * u_intensity;
        float factor = 1.0;
        if (row > 0.5 && column > 0.5) {
            factor = crossing;
        } else if (row > 0.5 || column > 0.5) {
            factor = line;
        }
        color = sampleFrame(v_uv) * factor;
    } else if (u_effect == 3) {
        vec2 uv = v_uv * 2.0 - 1.0;
        float radius2 = dot(uv, uv);
        vec2 source = (uv * (1.0 + 0.12 * u_intensity * radius2)) * 0.5 + 0.5;
        if (source.x < 0.0 || source.y < 0.0 || source.x > 1.0 || source.y > 1.0) {
            color = vec3(0.0);
        } else {
            float dim = clamp(1.0 - 0.45 * u_intensity * radius2, 0.10, 1.0);
            float shimmer = 1.0 + 0.008 * u_intensity * sin(u_time * 7.0 + v_uv.y * 24.0);
            color = sampleFrame(source) * scanFactor(source.y) * dim * shimmer;
        }
    } else {
        color = sampleFrame(v_uv);
    }
    {FRAG_OUT} = vec4(color, 1.0);
}
"#;

/// Uniform locations for the one shader program.
struct Uniforms {
    texture: Option<glow::UniformLocation>,
    resolution: Option<glow::UniformLocation>,
    intensity: Option<glow::UniformLocation>,
    time: Option<glow::UniformLocation>,
    effect: Option<glow::UniformLocation>,
}

/// GPU resources and the uniforms for the next callback draw.
struct State {
    program: glow::Program,
    vertex_array: Option<glow::VertexArray>,
    /// `None` on a modern context, where the vertex shader builds the quad from `gl_VertexID`.
    vertex_buffer: Option<glow::Buffer>,
    texture: glow::Texture,
    uniforms: Uniforms,
    width: i32,
    height: i32,
    effect: i32,
    intensity: f32,
    time: f32,
}

/// The GLSL presenter: shared drawing state plus the paint callback that uses it.
///
/// The callback is allocated once in [`Renderer::new`] and reused for every frame; only the
/// framebuffer texture contents and the five uniform values change per presented frame.
pub struct Renderer {
    state: Arc<Mutex<State>>,
    callback: Arc<CallbackFn>,
}

impl Renderer {
    /// Compiles the program and allocates the buffers, texture and callback.
    ///
    /// # Errors
    ///
    /// Returns the driver's compile or link log when the shader is rejected, or the GL error
    /// string when an object cannot be created. The caller falls back to the CPU effect.
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        let version = ShaderVersion::get(gl);
        let (vertex_source, fragment_source) = sources(version);
        // SAFETY: the caller passes the context eframe made current for this window, and every
        // object created here is deleted in `Renderer::destroy` (or abandoned with it at exit).
        unsafe {
            let vertex = compile(gl, glow::VERTEX_SHADER, &vertex_source)
                .map_err(|error| format!("vertex shader: {error}"))?;
            let fragment = match compile(gl, glow::FRAGMENT_SHADER, &fragment_source) {
                Ok(shader) => shader,
                Err(error) => {
                    gl.delete_shader(vertex);
                    return Err(format!("fragment shader: {error}"));
                }
            };
            let program = match link(gl, vertex, fragment) {
                Ok(program) => program,
                Err(error) => {
                    gl.delete_shader(vertex);
                    gl.delete_shader(fragment);
                    return Err(error);
                }
            };
            gl.delete_shader(vertex);
            gl.delete_shader(fragment);

            let uniforms = Uniforms {
                texture: gl.get_uniform_location(program, "u_texture"),
                resolution: gl.get_uniform_location(program, "u_resolution"),
                intensity: gl.get_uniform_location(program, "u_intensity"),
                time: gl.get_uniform_location(program, "u_time"),
                effect: gl.get_uniform_location(program, "u_effect"),
            };

            let (vertex_buffer, vertex_array) = if version.is_new_shader_interface() {
                // `gl_VertexID` generates the quad; bind an empty VAO so the draw never depends
                // on the attribute state egui's painter happened to leave bound.
                (None, gl.create_vertex_array().ok())
            } else {
                let vertex_buffer = gl
                    .create_buffer()
                    .map_err(|error| format!("vertex buffer: {error}"))?;
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(vertex_buffer));
                // Keep the array in a local so the byte slice below outlives the upload call.
                let quad = QUAD;
                // SAFETY: `quad` is a live local `[f32; 8]`; uploading its bytes is a read of
                // initialised memory, and the buffer keeps its own copy after the call.
                let bytes = std::slice::from_raw_parts(
                    quad.as_ptr().cast::<u8>(),
                    std::mem::size_of_val(&quad),
                );
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                // A core profile needs a VAO; a 2.x compatibility context may not expose one.
                (Some(vertex_buffer), gl.create_vertex_array().ok())
            };

            let texture = gl
                .create_texture()
                .map_err(|error| format!("framebuffer texture: {error}"))?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::NEAREST as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::NEAREST as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            let placeholder = [0u8, 0, 0, 255];
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                1,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&placeholder)),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);

            let state = Arc::new(Mutex::new(State {
                program,
                vertex_array,
                vertex_buffer,
                texture,
                uniforms,
                width: 0,
                height: 0,
                effect: 0,
                intensity: 0.0,
                time: 0.0,
            }));
            let callback_state = Arc::clone(&state);
            let callback = Arc::new(CallbackFn::new(move |_info, painter: &Painter| {
                match callback_state.lock() {
                    Ok(state) => state.paint(painter.gl()),
                    Err(poisoned) => poisoned.into_inner().paint(painter.gl()),
                }
            }));
            Ok(Self { state, callback })
        }
    }

    /// The reusable paint callback to hand to [`eframe::egui::PaintCallback`].
    #[must_use]
    pub fn callback(&self) -> Arc<CallbackFn> {
        Arc::clone(&self.callback)
    }

    /// Uploads the framebuffer (`0x00BBGGRR` words) to the shared texture.
    ///
    /// The texture is reallocated only when the framebuffer size changes; otherwise the reused
    /// storage is refreshed with `glTexSubImage2D`. The `u32` words are uploaded as RGBA bytes
    /// on the little-endian targets this frontend supports, and the shader ignores the unused
    /// alpha byte.
    pub fn upload(
        &self,
        gl: &glow::Context,
        pixels: &[u32],
        width: usize,
        height: usize,
    ) {
        let (Ok(width), Ok(height)) = (i32::try_from(width), i32::try_from(height)) else {
            return;
        };
        if width <= 0
            || height <= 0
            || pixels.len() < (width as usize).saturating_mul(height as usize)
        {
            return;
        }
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        // SAFETY: `pixels` is a live slice; reading its bytes as `&[u8]` is valid (any bit
        // pattern is a valid byte) and the length is exact. The GL call copies the bytes.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                pixels.as_ptr().cast::<u8>(),
                std::mem::size_of_val(pixels),
            )
        };
        // SAFETY: the context is current (called from the UI thread with eframe's glow context),
        // and `texture` was created by this renderer on that context.
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(state.texture));
            if state.width == width && state.height == height {
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    width,
                    height,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(bytes)),
                );
            } else {
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    width,
                    height,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(bytes)),
                );
                state.width = width;
                state.height = height;
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    /// Sets the uniforms for the next callback draw.
    ///
    /// `effect` must be a `Gpu*` mode; `intensity` is the menu's percent value and `time` is
    /// seconds since the window opened.
    pub fn set_uniforms(&self, effect: Effect, intensity: u8, time: f32) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.effect = effect.gpu_index().unwrap_or(0);
        state.intensity = f32::from(intensity.min(100)) / 100.0;
        state.time = time;
    }

    /// Deletes the program, buffer, vertex array and texture on a current context.
    ///
    /// Does nothing if a paint callback still holds the shared state (the objects are then left
    /// to the context teardown instead of being deleted under a pending draw).
    pub fn destroy(self, gl: &glow::Context) {
        let Self { state, callback } = self;
        drop(callback);
        if let Ok(state) = Arc::try_unwrap(state) {
            let state = state.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner());
            // SAFETY: the objects were created by this renderer on `gl`; this runs from
            // `on_exit`, before the context is destroyed, and the callback was dropped above.
            unsafe {
                gl.delete_program(state.program);
                if let Some(vertex_buffer) = state.vertex_buffer {
                    gl.delete_buffer(vertex_buffer);
                }
                if let Some(vertex_array) = state.vertex_array {
                    gl.delete_vertex_array(vertex_array);
                }
                gl.delete_texture(state.texture);
            }
        }
    }
}

impl State {
    /// Draws the full-viewport quad with the current uniforms.
    fn paint(&self, gl: &glow::Context) {
        if self.width <= 0 || self.height <= 0 {
            return;
        }
        // SAFETY: the callback is invoked by egui_glow with the window's context current, and
        // it restores its own program/VAO/texture state after the callback returns.
        unsafe {
            gl.use_program(Some(self.program));
            if let Some(vertex_array) = self.vertex_array {
                gl.bind_vertex_array(Some(vertex_array));
            }
            let legacy = self.vertex_buffer.is_some();
            if legacy {
                gl.bind_buffer(glow::ARRAY_BUFFER, self.vertex_buffer);
                gl.enable_vertex_attrib_array(0);
                gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            gl.uniform_1_i32(self.uniforms.texture.as_ref(), 0);
            gl.uniform_2_f32(
                self.uniforms.resolution.as_ref(),
                self.width as f32,
                self.height as f32,
            );
            gl.uniform_1_f32(self.uniforms.intensity.as_ref(), self.intensity);
            gl.uniform_1_f32(self.uniforms.time.as_ref(), self.time);
            gl.uniform_1_i32(self.uniforms.effect.as_ref(), self.effect);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            if legacy {
                gl.disable_vertex_attrib_array(0);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
            }
            if self.vertex_array.is_some() {
                gl.bind_vertex_array(None);
            }
        }
    }
}

/// The driver's OpenGL and GLSL version strings, for the one-line startup diagnostic.
#[must_use]
pub fn profile(gl: &glow::Context) -> String {
    // SAFETY: both parameters are available in every GL 2.0+ context, which egui_glow requires.
    unsafe {
        format!(
            "{} / GLSL {}",
            gl.get_parameter_string(glow::VERSION),
            gl.get_parameter_string(glow::SHADING_LANGUAGE_VERSION)
        )
    }
}

/// Builds the vertex and fragment sources for the detected GLSL dialect.
fn sources(version: ShaderVersion) -> (String, String) {
    let (attribute, vertex_varying, fragment_varying, texture, frag_out) = match version {
        ShaderVersion::Gl120 | ShaderVersion::Es100 => (
            "attribute",
            "varying",
            "varying",
            "texture2D",
            "gl_FragColor",
        ),
        ShaderVersion::Gl140 | ShaderVersion::Es300 => {
            ("in", "out", "in", "texture", "frag_color")
        }
    };
    let mut vertex = String::from(version.version_declaration());
    let vertex_body = if version.is_new_shader_interface() {
        VERTEX_ID
    } else {
        VERTEX_ATTRIB
    };
    vertex.push_str(
        &vertex_body
            .replace("{ATTR}", attribute)
            .replace("{VARYING}", vertex_varying),
    );
    let mut fragment = String::from(version.version_declaration());
    if version.is_embedded() {
        fragment.push_str("precision mediump float;\n");
    }
    if version.is_new_shader_interface() {
        fragment.push_str("out vec4 frag_color;\n");
    }
    fragment.push_str(
        &FRAGMENT
            .replace("{VARYING}", fragment_varying)
            .replace("{TEX}", texture)
            .replace("{FRAG_OUT}", frag_out),
    );
    (vertex, fragment)
}

/// Compiles one shader stage, returning the driver's log on failure.
///
/// # Safety
///
/// `gl` must be current on the calling thread and `kind` must be a shader stage type.
unsafe fn compile(
    gl: &glow::Context,
    kind: u32,
    source: &str,
) -> Result<glow::Shader, String> {
    unsafe {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if gl.get_shader_compile_status(shader) {
            Ok(shader)
        } else {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            Err(log)
        }
    }
}

/// Attaches, links and detaches the two stages.
///
/// # Safety
///
/// `gl` must be current on the calling thread, and both shaders must be compiled.
unsafe fn link(
    gl: &glow::Context,
    vertex: glow::Shader,
    fragment: glow::Shader,
) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        gl.attach_shader(program, vertex);
        gl.attach_shader(program, fragment);
        gl.bind_attrib_location(program, 0, "a_position");
        gl.link_program(program);
        let linked = gl.get_program_link_status(program);
        let log = gl.get_program_info_log(program);
        gl.detach_shader(program, vertex);
        gl.detach_shader(program, fragment);
        if linked {
            Ok(program)
        } else {
            gl.delete_program(program);
            Err(format!("link: {log}"))
        }
    }
}
