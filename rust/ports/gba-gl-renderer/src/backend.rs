//! OpenGL backend, ported from `src/platform/opengl/{gl,gles2}.c` and
//! `src/feature/video-backend.c`.
//!
//! The C code has two backends: a legacy fixed-function desktop one for OpenGL 1.x and the
//! shader-based one in `gles2.c`. The fixed-function matrix/scissor compositor cannot be
//! expressed through `glow`, so this port keeps the shader-based compositor and the legacy
//! backend's layer/image bookkeeping (double-buffered image texture, POT sizing, layer
//! rectangles) in a single [`Backend`]. The observable behavior of both entry points is the
//! same: per-layer textures with integer dimensions, image uploads through `set_image`, and a
//! final composite pass.
//!
//! Everything `unsafe` lives in this module. [`Ctx`] is a safe façade over the GL calls both
//! the backend and the GBA renderer need; public types never expose raw GL entry points.

use std::fmt;

use glow::HasContext;

use crate::shaders;

/// Number of `enum VideoLayer` entries in the C backend (`VIDEO_LAYER_MAX`).
pub const VIDEO_LAYER_MAX: usize = 13;
/// `VIDEO_LAYER_BACKGROUND`.
pub const VIDEO_LAYER_BACKGROUND: usize = 0;
/// `VIDEO_LAYER_BEZEL`.
pub const VIDEO_LAYER_BEZEL: usize = 1;
/// `VIDEO_LAYER_IMAGE`.
pub const VIDEO_LAYER_IMAGE: usize = 2;
/// `VIDEO_LAYER_OVERLAY0`.
pub const VIDEO_LAYER_OVERLAY0: usize = 3;

/// `enum VideoLayer` index.
pub type Layer = usize;

/// `struct mRectangle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rectangle {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width in pixels.
    pub width: i32,
    /// Height in pixels.
    pub height: i32,
}

impl Rectangle {
    /// `mRectangleUnion`.
    pub fn union(&mut self, add: &Self) {
        let x0 = self.x.min(add.x);
        let y0 = self.y.min(add.y);
        let x1 = (self.x + self.width).max(add.x + add.width);
        let y1 = (self.y + self.height).max(add.y + add.height);
        self.x = x0;
        self.y = y0;
        self.width = x1 - x0;
        self.height = y1 - y0;
    }

    /// `mRectangleCenter`.
    pub fn center_in(&self, rect: &mut Self) {
        rect.x = self.x + (self.width - rect.width) / 2;
        rect.y = self.y + (self.height - rect.height) / 2;
    }
}

/// `glGetString(GL_VERSION)` plus the version parsing both backends do.
#[derive(Clone, Debug)]
pub struct GlInfo {
    /// The raw version string.
    pub version: String,
    /// `strncmp(version, "OpenGL ES ", 10) == 0`.
    pub is_es: bool,
    /// Major version.
    pub major: i32,
    /// Minor version.
    pub minor: i32,
}

impl GlInfo {
    /// Reads and parses the version string.
    #[must_use]
    pub fn load(ctx: &Ctx<'_>) -> Self {
        let version = ctx.version_string();
        let is_es = version.starts_with("OpenGL ES ");
        let rest = version.strip_prefix("OpenGL ES ").unwrap_or(&version);
        let mut parts = rest.split(['.', ' ']);
        let major = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        Self {
            version,
            is_es,
            major,
            minor,
        }
    }

    /// Vertex shader header `mGLES2ShaderInit` picks.
    #[must_use]
    pub fn vertex_header(&self) -> &'static str {
        if self.is_es {
            shaders::GLES2_HEADER
        } else if self.major == 2 {
            shaders::GL2_HEADER
        } else {
            shaders::GL32_VERTEX_HEADER
        }
    }

    /// Fragment shader header `mGLES2ShaderInit` picks.
    #[must_use]
    pub fn fragment_header(&self) -> &'static str {
        if self.is_es {
            shaders::GLES2_HEADER
        } else if self.major == 2 {
            shaders::GL2_HEADER
        } else {
            shaders::GL32_FRAGMENT_HEADER
        }
    }

    /// Header for the GBA renderer (`_gles3Header` or `_gl3Header`).
    #[must_use]
    pub fn renderer_header(&self) -> &'static str {
        if self.is_es {
            shaders::GLES3_HEADER
        } else {
            shaders::GL3_HEADER
        }
    }
}

/// A GL failure with the shader/program log or the GL error code that produced it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlError {
    /// What was being attempted.
    pub context: String,
    /// Driver log or `glGetError` value.
    pub details: String,
}

impl GlError {
    fn new(context: impl Into<String>, details: impl Into<String>) -> Self {
        Self {
            context: context.into(),
            details: details.into(),
        }
    }

    fn from_code(context: impl Into<String>, code: u32) -> Self {
        Self::new(context, format!("GL error 0x{code:04X}"))
    }
}

impl fmt::Display for GlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.details.is_empty() {
            write!(f, "{}", self.context)
        } else {
            write!(f, "{}: {}", self.context, self.details)
        }
    }
}

impl std::error::Error for GlError {}

/// Uniform type tag, matching the `GLenum` stored by `struct mGLES2Uniform`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UniformKind {
    /// `GL_FLOAT`.
    Float,
    /// `GL_FLOAT_VEC2`.
    FloatVec2,
    /// `GL_FLOAT_VEC3`.
    FloatVec3,
    /// `GL_FLOAT_VEC4`.
    FloatVec4,
    /// `GL_INT`.
    Int,
    /// `GL_INT_VEC2`.
    IntVec2,
    /// `GL_INT_VEC3`.
    IntVec3,
    /// `GL_INT_VEC4`.
    IntVec4,
    /// `GL_BOOL`.
    Bool,
    /// `GL_BOOL_VEC2`.
    BoolVec2,
    /// `GL_BOOL_VEC3`.
    BoolVec3,
    /// `GL_BOOL_VEC4`.
    BoolVec4,
    /// `GL_FLOAT_MAT2`.
    FloatMat2,
    /// `GL_FLOAT_MAT3`.
    FloatMat3,
    /// `GL_FLOAT_MAT4`.
    FloatMat4,
}

/// `union mGLES2UniformValue`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UniformValue {
    /// `GL_FLOAT` / `GL_BOOL`.
    Float(f32),
    /// `GL_INT` / `GL_BOOL`.
    Int(i32),
    /// `GL_FLOAT_VEC2`.
    FloatVec2([f32; 2]),
    /// `GL_FLOAT_VEC3`.
    FloatVec3([f32; 3]),
    /// `GL_FLOAT_VEC4`.
    FloatVec4([f32; 4]),
    /// `GL_INT_VEC2`.
    IntVec2([i32; 2]),
    /// `GL_INT_VEC3`.
    IntVec3([i32; 3]),
    /// `GL_INT_VEC4`.
    IntVec4([i32; 4]),
    /// `GL_FLOAT_MAT2`.
    FloatMat2([f32; 4]),
    /// `GL_FLOAT_MAT3`.
    FloatMat3([f32; 9]),
    /// `GL_FLOAT_MAT4`.
    FloatMat4([f32; 16]),
}

/// `struct mGLES2Uniform` without the C `readableName`/range fields the renderer never reads.
#[derive(Clone, Debug)]
pub struct Uniform {
    /// GLSL name.
    pub name: String,
    /// Uniform type.
    pub kind: UniformKind,
    /// Default value.
    pub value: UniformValue,
}

impl Uniform {
    /// Convenience constructor.
    #[must_use]
    pub fn new(name: &str, kind: UniformKind, value: UniformValue) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            value,
        }
    }
}

/// A uniform resolved against a linked program.
#[derive(Clone, Debug)]
pub struct ShaderUniform {
    /// GLSL name.
    pub name: String,
    /// Uniform type.
    pub kind: UniformKind,
    /// Current value.
    pub value: UniformValue,
    pub(crate) location: Option<glow::UniformLocation>,
}

/// Description and initial values for a [`Shader`].
#[derive(Default)]
pub struct ShaderConfig<'a> {
    /// Vertex shader body, or `None` for `_nullVertexShader`.
    pub vertex: Option<&'a str>,
    /// Fragment shader body, or `None` for `_nullFragmentShader`.
    pub fragment: Option<&'a str>,
    /// `shader->width`.
    pub width: i32,
    /// `shader->height`.
    pub height: i32,
    /// `shader->integerScaling`.
    pub integer_scaling: bool,
    /// `shader->floatFramebuffer`.
    pub float_framebuffer: bool,
    /// Custom uniforms.
    pub uniforms: Vec<Uniform>,
}

/// `struct mGLES2Shader`: program, VAO, offscreen attachment and uniforms.
pub struct Shader {
    pub(crate) program: glow::Program,
    pub(crate) vao: Option<glow::VertexArray>,
    pub(crate) fbo: Option<glow::Framebuffer>,
    pub(crate) tex: Option<glow::Texture>,
    /// `width` (negative values scale the frame width).
    pub width: i32,
    /// `height` (negative values scale the frame height).
    pub height: i32,
    /// `integerScaling`.
    pub integer_scaling: bool,
    /// `floatFramebuffer`.
    pub float_framebuffer: bool,
    /// `filter`.
    pub filter: bool,
    /// `blend`.
    pub blend: bool,
    /// `dirty`: the offscreen texture needs to be (re)allocated.
    pub dirty: bool,
    /// `uniforms`.
    pub uniforms: Vec<ShaderUniform>,
    alive: bool,
    pub(crate) owns_attachment: bool,
    pub(crate) tex_location: Option<glow::UniformLocation>,
    pub(crate) tex_size_location: Option<glow::UniformLocation>,
    pub(crate) output_size_location: Option<glow::UniformLocation>,
    pub(crate) position_location: Option<u32>,
}

impl Shader {
    /// `mGLES2ShaderInit`.
    pub fn new(
        ctx: &Ctx<'_>,
        info: &GlInfo,
        vbo: glow::Buffer,
        config: ShaderConfig<'_>,
    ) -> Result<Self, GlError> {
        let fbo = ctx.gen_framebuffer("shader framebuffer")?;
        ctx.bind_framebuffer(Some(fbo));
        let tex = ctx.gen_texture("shader texture")?;
        ctx.bind_texture(Some(tex));
        ctx.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::NEAREST as i32,
        );
        ctx.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::NEAREST as i32,
        );
        ctx.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        ctx.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        let format = if config.float_framebuffer {
            TexFormat {
                internal: glow::RGB32F as i32,
                format: glow::RGB,
                ty: glow::FLOAT,
            }
        } else {
            TexFormat {
                internal: glow::RGB as i32,
                format: glow::RGB,
                ty: glow::UNSIGNED_BYTE,
            }
        };
        let (width, height) = if config.width > 0 && config.height > 0 {
            (config.width, config.height)
        } else {
            (512, 512)
        };
        ctx.tex_image_2d(width, height, format, None);
        ctx.framebuffer_texture_2d(glow::COLOR_ATTACHMENT0, tex);

        let program = match ctx.compile_program(
            info.vertex_header(),
            info.fragment_header(),
            config.vertex.unwrap_or(shaders::NULL_VERTEX),
            config.fragment.unwrap_or(shaders::NULL_FRAGMENT),
            "shader program",
        ) {
            Ok(program) => program,
            Err(error) => {
                ctx.bind_framebuffer(None);
                ctx.delete_framebuffer(fbo);
                ctx.delete_texture(tex);
                return Err(error);
            }
        };
        let tex_location = ctx.get_uniform_location(program, "tex");
        let tex_size_location = ctx.get_uniform_location(program, "texSize");
        let output_size_location = ctx.get_uniform_location(program, "outputSize");

        let vao = ctx.gen_vertex_array("shader vertex array")?;
        ctx.bind_vertex_array(Some(vao));
        ctx.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        let position_location = ctx.get_attrib_location(program, "position");
        if let Some(location) = position_location {
            ctx.enable_vertex_attrib_array(location);
            ctx.vertex_attrib_pointer_f32(location, 2, glow::FLOAT, false, 0, 0);
        }

        let uniforms = config
            .uniforms
            .into_iter()
            .map(|uniform| ShaderUniform {
                location: ctx.get_uniform_location(program, &uniform.name),
                name: uniform.name,
                kind: uniform.kind,
                value: uniform.value,
            })
            .collect();

        ctx.bind_vertex_array(None);
        ctx.bind_framebuffer(None);

        Ok(Self {
            program,
            vao: Some(vao),
            fbo: Some(fbo),
            tex: Some(tex),
            width: config.width,
            height: config.height,
            integer_scaling: config.integer_scaling,
            float_framebuffer: config.float_framebuffer,
            filter: false,
            blend: false,
            dirty: true,
            uniforms,
            alive: true,
            owns_attachment: true,
            tex_location,
            tex_size_location,
            output_size_location,
            position_location,
        })
    }

    /// Updates a custom uniform by name.
    pub fn set_uniform(&mut self, name: &str, value: UniformValue) {
        if let Some(uniform) = self.uniforms.iter_mut().find(|u| u.name == name) {
            uniform.value = value;
        }
    }

    /// Reads a custom uniform by name.
    #[must_use]
    pub fn uniform(&self, name: &str) -> Option<&ShaderUniform> {
        self.uniforms.iter().find(|u| u.name == name)
    }

    /// Drops the attachment created by [`Shader::new`] while keeping the program and VAO.
    ///
    /// `mGLES2ContextInit` deletes the overlay shader's framebuffer/texture and aliases it to
    /// the initial shader's, and `finalShader` is retargeted to the default framebuffer.
    pub(crate) fn release_attachment(&mut self, ctx: &Ctx<'_>) {
        if self.owns_attachment {
            if let Some(fbo) = self.fbo.take() {
                ctx.delete_framebuffer(fbo);
            }
            if let Some(tex) = self.tex.take() {
                ctx.delete_texture(tex);
            }
            self.owns_attachment = false;
        }
    }

    /// Deletes the GL objects. `Backend` calls this; standalone users must too.
    pub fn deinit(&mut self, ctx: &Ctx<'_>) {
        if !self.alive {
            return;
        }
        self.alive = false;
        self.release_attachment(ctx);
        ctx.delete_program(self.program);
        if let Some(vao) = self.vao.take() {
            ctx.delete_vertex_array(vao);
        }
    }
}

/// Texture format triple `(internalFormat, format, type)`.
#[derive(Clone, Copy, Debug)]
pub struct TexFormat {
    pub internal: i32,
    pub format: u32,
    pub ty: u32,
}

/// The shader-based video backend (`mGLES2Context`).
pub struct Backend<'a> {
    ctx: Ctx<'a>,
    info: GlInfo,
    layer_dims: [Rectangle; VIDEO_LAYER_MAX],
    image_sizes: [Rectangle; VIDEO_LAYER_MAX],
    width: i32,
    height: i32,
    x: i32,
    y: i32,
    tex: [Option<glow::Texture>; VIDEO_LAYER_MAX],
    vbo: glow::Buffer,
    initial: Shader,
    final_shader: Shader,
    interframe: Shader,
    overlay: Shader,
    shaders: Vec<Shader>,
    deinitialized: bool,
    pub filter: bool,
    pub lock_aspect_ratio: bool,
    pub lock_integer_scaling: bool,
    pub interframe_blending: bool,
}

impl<'a> Backend<'a> {
    /// `mGLES2ContextCreate` + `mGLES2ContextInit`.
    pub fn new(gl: &'a glow::Context) -> Result<Self, GlError> {
        let ctx = Ctx::new(gl);
        let info = GlInfo::load(&ctx);
        let mut textures = Vec::with_capacity(VIDEO_LAYER_MAX);
        for _ in 0..VIDEO_LAYER_MAX {
            textures.push(ctx.gen_texture("layer texture")?);
        }
        for &tex in &textures {
            ctx.bind_texture(Some(tex));
            ctx.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            ctx.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
        }
        let vbo = ctx.gen_buffer("backend vertex buffer")?;
        ctx.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        ctx.buffer_data_f32(
            glow::ARRAY_BUFFER,
            &[-1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 1.0, -1.0],
            glow::STATIC_DRAW,
        );

        let initial = Shader::new(
            &ctx,
            &info,
            vbo,
            ShaderConfig {
                vertex: Some(shaders::OVERLAY_VERTEX),
                fragment: Some(shaders::INITIAL_FRAGMENT),
                width: -1,
                height: -1,
                uniforms: vec![
                    Uniform::new("gamma", UniformKind::Float, UniformValue::Float(1.0)),
                    Uniform::new(
                        "scale",
                        UniformKind::FloatVec3,
                        UniformValue::FloatVec3([1.0; 3]),
                    ),
                    Uniform::new(
                        "bias",
                        UniformKind::FloatVec3,
                        UniformValue::FloatVec3([0.0; 3]),
                    ),
                    Uniform::new(
                        "desaturation",
                        UniformKind::FloatVec3,
                        UniformValue::FloatVec3([0.0; 3]),
                    ),
                ],
                ..ShaderConfig::default()
            },
        )?;
        let mut final_shader = Shader::new(&ctx, &info, vbo, ShaderConfig::default())?;
        final_shader.release_attachment(&ctx);
        let interframe = Shader::new(
            &ctx,
            &info,
            vbo,
            ShaderConfig {
                fragment: Some(shaders::INTERFRAME_FRAGMENT),
                width: -1,
                height: -1,
                ..ShaderConfig::default()
            },
        )?;
        let mut overlay = Shader::new(
            &ctx,
            &info,
            vbo,
            ShaderConfig {
                vertex: Some(shaders::OVERLAY_VERTEX),
                fragment: Some(shaders::THRU_FRAGMENT),
                width: -1,
                height: -1,
                ..ShaderConfig::default()
            },
        )?;
        overlay.release_attachment(&ctx);
        overlay.fbo = initial.fbo;
        overlay.tex = initial.tex;

        let backend = Self {
            ctx,
            info,
            layer_dims: [Rectangle::default(); VIDEO_LAYER_MAX],
            image_sizes: [Rectangle {
                x: 0,
                y: 0,
                width: -1,
                height: -1,
            }; VIDEO_LAYER_MAX],
            width: 1,
            height: 1,
            x: 0,
            y: 0,
            tex: textures
                .into_iter()
                .map(Some)
                .collect::<Vec<_>>()
                .try_into()
                .expect("layer texture count"),
            vbo,
            initial,
            final_shader,
            interframe,
            overlay,
            shaders: Vec::new(),
            deinitialized: false,
            filter: false,
            lock_aspect_ratio: false,
            lock_integer_scaling: false,
            interframe_blending: false,
        };
        // `mGLES2ContextInit` leaves the vertex array unbound at the end.
        backend.ctx.bind_vertex_array(None);
        backend.ctx.bind_framebuffer(None);
        Ok(backend)
    }

    /// The context/version information selected at construction.
    #[must_use]
    pub fn info(&self) -> &GlInfo {
        &self.info
    }

    /// `VideoBackendGetFrame`: union of every layer rectangle.
    #[must_use]
    pub fn frame(&self) -> Rectangle {
        let mut frame = Rectangle::default();
        for dims in &self.layer_dims {
            frame.union(dims);
        }
        frame
    }

    /// `VideoBackendGetFrameSize`.
    #[must_use]
    pub fn frame_size(&self) -> (i32, i32) {
        let frame = self.frame();
        (frame.width, frame.height)
    }

    /// `mGLES2ContextSetLayerDimensions`.
    pub fn set_layer_dimensions(&mut self, layer: Layer, dims: Rectangle) {
        if layer >= VIDEO_LAYER_MAX {
            return;
        }
        if dims.width != self.layer_dims[layer].width
            || dims.height != self.layer_dims[layer].height
        {
            self.layer_dims[layer].width = dims.width;
            self.layer_dims[layer].height = dims.height;
            if let Some(tex) = self.tex[layer] {
                self.ctx.bind_texture(Some(tex));
                if self.image_sizes[layer].width <= 0 || self.image_sizes[layer].height <= 0 {
                    self.set_tex_dims(dims.width, dims.height);
                }
            }
        }
        self.layer_dims[layer].x = dims.x;
        self.layer_dims[layer].y = dims.y;

        let frame = self.frame();
        if frame.width != self.width || frame.height != self.height {
            for shader in &mut self.shaders {
                if shader.width < 0 || shader.height < 0 {
                    shader.dirty = true;
                }
            }
            self.initial.dirty = true;
            self.width = frame.width;
            self.height = frame.height;
        }
        self.x = frame.x;
        self.y = frame.y;
    }

    /// `mGLES2ContextLayerDimensions`.
    #[must_use]
    pub fn layer_dimensions(&self, layer: Layer) -> Rectangle {
        if layer >= VIDEO_LAYER_MAX {
            return Rectangle::default();
        }
        self.layer_dims[layer]
    }

    fn set_tex_dims(&self, width: i32, height: i32) {
        // Non-`COLOR_16_BIT`, little-endian configuration (`_setTexDims`).
        self.ctx.tex_image_2d(
            width,
            height,
            TexFormat {
                internal: glow::RGBA as i32,
                format: glow::RGBA,
                ty: glow::UNSIGNED_BYTE,
            },
            None,
        );
    }

    /// `mGLES2ContextResized`.
    pub fn resized(&mut self, w: u32, h: u32, max_w: u32, max_h: u32) {
        let mut draw_w = w;
        let mut draw_h = h;
        if max_w != 0 && draw_w > max_w {
            draw_w = max_w;
        }
        if max_h != 0 && draw_h > max_h {
            draw_h = max_h;
        }
        let (lock_w, lock_h) = self.frame_size();
        if self.lock_aspect_ratio && lock_w > 0 && lock_h > 0 {
            lock_aspect_ratio_uint(lock_w as u32, lock_h as u32, &mut draw_w, &mut draw_h);
        }
        if self.lock_integer_scaling {
            if lock_w > 0 {
                lock_integer_ratio_uint(lock_w as u32, &mut draw_w);
            }
            if lock_h > 0 {
                lock_integer_ratio_uint(lock_h as u32, &mut draw_h);
            }
        }
        for shader in &mut self.shaders {
            if shader.width == 0 || shader.height == 0 {
                shader.dirty = true;
            }
        }
        self.final_shader.dirty = true;
        self.interframe.dirty = true;
        if let (Some(tex), Some(fbo)) = (self.final_shader.tex, self.final_shader.fbo) {
            self.ctx.bind_texture(Some(tex));
            self.ctx.tex_image_2d(
                draw_w as i32,
                draw_h as i32,
                TexFormat {
                    internal: glow::RGB as i32,
                    format: glow::RGB,
                    ty: glow::UNSIGNED_BYTE,
                },
                None,
            );
            self.ctx.bind_framebuffer(Some(fbo));
        }
        self.ctx.viewport(
            ((w - draw_w) / 2) as i32,
            ((h - draw_h) / 2) as i32,
            draw_w as i32,
            draw_h as i32,
        );
    }

    /// `mGLES2ContextClear`.
    pub fn clear(&self) {
        self.ctx.bind_framebuffer(self.final_shader.fbo);
        self.ctx.clear_color(0.0, 0.0, 0.0, 1.0);
        self.ctx.clear(glow::COLOR_BUFFER_BIT);
    }

    /// `mGLES2ContextSetImageSize`.
    pub fn set_image_size(&mut self, layer: Layer, width: i32, height: i32) {
        if layer >= VIDEO_LAYER_MAX {
            return;
        }
        let (width, height) = if width <= 0 || height <= 0 {
            self.image_sizes[layer].width = -1;
            self.image_sizes[layer].height = -1;
            (self.layer_dims[layer].width, self.layer_dims[layer].height)
        } else {
            self.image_sizes[layer].width = width;
            self.image_sizes[layer].height = height;
            (width, height)
        };
        if let Some(tex) = self.tex[layer] {
            self.ctx.bind_texture(Some(tex));
            self.set_tex_dims(width, height);
        }
    }

    /// `mGLES2ContextImageSize`.
    #[must_use]
    pub fn image_size(&self, layer: Layer) -> (i32, i32) {
        if layer >= VIDEO_LAYER_MAX {
            return (0, 0);
        }
        if self.image_sizes[layer].width <= 0 || self.image_sizes[layer].height <= 0 {
            (self.layer_dims[layer].width, self.layer_dims[layer].height)
        } else {
            (
                self.image_sizes[layer].width,
                self.image_sizes[layer].height,
            )
        }
    }

    /// `mGLES2ContextPostFrame`: uploads one layer.
    pub fn set_image(&mut self, layer: Layer, frame: &[u8]) {
        if layer >= VIDEO_LAYER_MAX {
            return;
        }
        let Some(tex) = self.tex[layer] else {
            return;
        };
        let mut width = self.image_sizes[layer].width;
        let mut height = self.image_sizes[layer].height;
        if width <= 0 || height <= 0 {
            width = self.layer_dims[layer].width;
            height = self.layer_dims[layer].height;
        }
        self.ctx.bind_texture(Some(tex));
        self.ctx.tex_image_2d(
            width,
            height,
            TexFormat {
                internal: glow::RGBA as i32,
                format: glow::RGBA,
                ty: glow::UNSIGNED_BYTE,
            },
            Some(frame),
        );
    }

    /// `mGLES2ContextDrawFrame`.
    pub fn draw_frame(&mut self) {
        self.ctx.active_texture(glow::TEXTURE0);
        let viewport = self.ctx.viewport_value();
        self.final_shader.filter = self.filter;

        if self.initial.dirty {
            let frame = self.frame();
            if let Some(tex) = self.initial.tex {
                self.ctx.bind_texture(Some(tex));
                self.ctx.tex_image_2d(
                    frame.width,
                    frame.height,
                    TexFormat {
                        internal: glow::RGB as i32,
                        format: glow::RGB,
                        ty: glow::UNSIGNED_BYTE,
                    },
                    None,
                );
            }
            self.initial.dirty = false;
        }

        let ctx = self.ctx;
        let width = self.width;
        let height = self.height;
        let x = self.x;
        let y = self.y;
        let layer_dims = self.layer_dims;
        let tex = self.tex;
        let mut current = None;
        let draw = DrawContext {
            width,
            height,
            x,
            y,
            layer_dims: &layer_dims,
        };
        for layer in 0..VIDEO_LAYER_MAX {
            let dims = layer_dims[layer];
            if dims.width < 1 || dims.height < 1 {
                continue;
            }
            if let Some(texture) = tex[layer] {
                ctx.bind_texture(Some(texture));
            }
            if layer != VIDEO_LAYER_IMAGE {
                self.overlay.blend = layer > VIDEO_LAYER_BACKGROUND;
                draw_shader_ex(&ctx, &draw, &mut self.overlay, Some(layer), tex[layer]);
                current = self.overlay.tex;
            } else {
                draw_shader_ex(&ctx, &draw, &mut self.initial, Some(layer), tex[layer]);
                current = self.initial.tex;
                if self.interframe_blending {
                    self.interframe.blend = true;
                    ctx.viewport(0, 0, viewport[2], viewport[3]);
                    draw_shader(&ctx, &draw, &mut self.interframe, current);
                    current = self.interframe.tex;
                }
            }
        }

        for shader in &mut self.shaders {
            ctx.viewport(0, 0, viewport[2], viewport[3]);
            draw_shader(&ctx, &draw, shader, current);
            current = shader.tex;
        }
        ctx.viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
        draw_shader(&ctx, &draw, &mut self.final_shader, current);
        if self.interframe_blending {
            self.interframe.blend = false;
            if let Some(tex) = self.tex[VIDEO_LAYER_IMAGE] {
                ctx.bind_texture(Some(tex));
            }
            draw_shader_ex(
                &ctx,
                &draw,
                &mut self.initial,
                Some(VIDEO_LAYER_IMAGE),
                tex[VIDEO_LAYER_IMAGE],
            );
            ctx.viewport(0, 0, viewport[2], viewport[3]);
            draw_shader(&ctx, &draw, &mut self.interframe, self.initial.tex);
        }
        ctx.bind_framebuffer(None);
        ctx.use_program(None);
        ctx.bind_vertex_array(None);
    }

    /// `mGLES2ContextUseFramebuffer`.
    pub fn use_framebuffer(&mut self) {
        if self.final_shader.fbo.is_none() {
            self.final_shader.fbo = self.ctx.gen_framebuffer("final framebuffer").ok();
        }
        if self.final_shader.tex.is_none() {
            let tex = self.ctx.gen_texture("final texture").ok();
            if let Some(tex) = tex {
                self.ctx.bind_texture(Some(tex));
                self.ctx.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MIN_FILTER,
                    glow::NEAREST as i32,
                );
                self.ctx.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MAG_FILTER,
                    glow::NEAREST as i32,
                );
                self.ctx.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_S,
                    glow::CLAMP_TO_EDGE as i32,
                );
                self.ctx.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_T,
                    glow::CLAMP_TO_EDGE as i32,
                );
                self.ctx.bind_texture(None);
            }
            self.final_shader.tex = tex;
            self.final_shader.owns_attachment = true;
        }
        if let (Some(fbo), Some(tex)) = (self.final_shader.fbo, self.final_shader.tex) {
            self.ctx.bind_framebuffer(Some(fbo));
            self.ctx
                .framebuffer_texture_2d(glow::COLOR_ATTACHMENT0, tex);
            self.ctx.bind_framebuffer(None);
        }
    }

    /// RGBA readback of the final framebuffer, for tests and screenshots.
    pub fn read_pixels(&self, width: i32, height: i32) -> Result<Vec<u8>, GlError> {
        self.ctx.bind_framebuffer(self.final_shader.fbo);
        let mut out = vec![0; (width * height * 4) as usize];
        self.ctx.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
        self.ctx.pixel_store_i32(glow::PACK_ROW_LENGTH, 0);
        self.ctx.read_pixels(
            Rectangle {
                x: 0,
                y: 0,
                width,
                height,
            },
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            &mut out,
        );
        self.ctx.bind_framebuffer(None);
        if let Some(code) = self.ctx.error() {
            return Err(GlError::from_code("read pixels", code));
        }
        Ok(out)
    }

    /// `mGLES2ShaderAttach`: replaces the user shader pass list.
    pub fn attach_shaders(&mut self, shaders: Vec<Shader>) {
        self.shaders = shaders;
        for shader in &mut self.shaders {
            if let Some(fbo) = shader.fbo {
                self.ctx.bind_framebuffer(Some(fbo));
                self.ctx.clear_color(0.0, 0.0, 0.0, 1.0);
                self.ctx.clear(glow::COLOR_BUFFER_BIT);
            }
            if let Some(vao) = shader.vao {
                self.ctx.bind_vertex_array(Some(vao));
                self.ctx.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
                if let Some(location) = shader.position_location {
                    self.ctx.enable_vertex_attrib_array(location);
                    self.ctx
                        .vertex_attrib_pointer_f32(location, 2, glow::FLOAT, false, 0, 0);
                }
            }
        }
        self.ctx.bind_vertex_array(None);
        self.ctx.bind_framebuffer(None);
    }

    /// `mGLES2ShaderDetach`.
    pub fn detach_shaders(&mut self) {
        self.shaders.clear();
    }

    /// The textures the backend draws into, in `GBA_GL_TEX_*` order. Used by tests.
    #[must_use]
    pub fn layer_texture(&self, layer: Layer) -> Option<glow::Texture> {
        self.tex.get(layer).copied().flatten()
    }

    /// The final pass' framebuffer after [`Backend::use_framebuffer`].
    #[must_use]
    pub fn final_framebuffer(&self) -> Option<glow::Framebuffer> {
        self.final_shader.fbo
    }

    /// `mGLES2ShaderFree` plus `mGLES2ContextDeinit`. Called by `Drop`.
    pub fn deinit(&mut self) {
        if self.deinitialized {
            return;
        }
        self.deinitialized = true;
        for shader in &mut std::mem::take(&mut self.shaders) {
            shader.deinit(&self.ctx);
        }
        self.initial.deinit(&self.ctx);
        self.final_shader.deinit(&self.ctx);
        self.interframe.deinit(&self.ctx);
        self.overlay.deinit(&self.ctx);
        for tex in &mut self.tex {
            if let Some(tex) = tex.take() {
                self.ctx.delete_texture(tex);
            }
        }
        self.ctx.delete_buffer(self.vbo);
    }
}

impl Drop for Backend<'_> {
    fn drop(&mut self) {
        self.deinit();
    }
}

struct DrawContext<'b> {
    width: i32,
    height: i32,
    x: i32,
    y: i32,
    layer_dims: &'b [Rectangle; VIDEO_LAYER_MAX],
}

fn draw_shader(
    ctx: &Ctx<'_>,
    draw: &DrawContext<'_>,
    shader: &mut Shader,
    bound: Option<glow::Texture>,
) {
    draw_shader_ex(ctx, draw, shader, None, bound);
}

fn draw_shader_ex(
    ctx: &Ctx<'_>,
    draw: &DrawContext<'_>,
    shader: &mut Shader,
    layer: Option<Layer>,
    bound: Option<glow::Texture>,
) {
    let context_width = draw.width;
    let context_height = draw.height;
    let context_x = draw.x;
    let context_y = draw.y;
    let layer_dims = draw.layer_dims;
    let viewport = ctx.viewport_value();
    let mut draw_w = shader.width;
    let mut draw_h = shader.height;
    let mut pad_w = 0;
    let mut pad_h = 0;
    if draw_w == 0 {
        draw_w = viewport[2];
        pad_w = viewport[0];
    } else if draw_w < 0 {
        draw_w = context_width * -draw_w;
    }
    if draw_h == 0 {
        draw_h = viewport[3];
        pad_h = viewport[1];
    } else if draw_h < 0 {
        draw_h = context_height * -draw_h;
    }
    if shader.integer_scaling {
        pad_w = 0;
        pad_h = 0;
        if context_width != 0 {
            draw_w -= draw_w % context_width;
        }
        if context_height != 0 {
            draw_h -= draw_h % context_height;
        }
    }
    let (internal, ty) = if shader.float_framebuffer {
        (glow::RGB32F as i32, glow::FLOAT)
    } else {
        (glow::RGB as i32, glow::UNSIGNED_BYTE)
    };

    let reallocate = shader.dirty && (shader.width <= 0 || shader.height <= 0);
    if let (true, Some(tex)) = (reallocate, shader.tex) {
        ctx.bind_texture(Some(tex));
        ctx.tex_image_2d(
            draw_w + pad_w * 2,
            draw_h + pad_h * 2,
            TexFormat {
                internal,
                format: glow::RGB,
                ty,
            },
            None,
        );
        ctx.bind_texture(bound);
    }
    shader.dirty = false;

    if let Some(layer) = layer {
        if let Some(dims) = layer_dims.get(layer) {
            ctx.viewport(
                dims.x - context_x,
                context_height - dims.y - dims.height + context_y,
                dims.width,
                dims.height,
            );
        }
    } else {
        ctx.viewport(pad_w, pad_h, draw_w, draw_h);
    }

    ctx.bind_framebuffer(shader.fbo);
    if shader.fbo.is_none() {
        ctx.draw_buffers(&[glow::BACK]);
    }
    if shader.blend {
        ctx.enable(glow::BLEND);
        ctx.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
    } else {
        ctx.disable(glow::BLEND);
        if layer.is_none_or(|layer| layer == VIDEO_LAYER_BACKGROUND) {
            ctx.clear_color(0.0, 0.0, 0.0, 1.0);
            ctx.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    ctx.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        if shader.filter {
            glow::LINEAR as i32
        } else {
            glow::NEAREST as i32
        },
    );
    ctx.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        if shader.filter {
            glow::LINEAR as i32
        } else {
            glow::NEAREST as i32
        },
    );
    ctx.use_program(Some(shader.program));
    if let Some(location) = shader.tex_location.as_ref() {
        ctx.uniform_1_i32(Some(location), 0);
    }
    if let Some(location) = shader.tex_size_location.as_ref() {
        ctx.uniform_2_f32(Some(location), context_width as f32, context_height as f32);
    }
    if let Some(location) = shader.output_size_location.as_ref() {
        ctx.uniform_2_f32(Some(location), draw_w as f32, draw_h as f32);
    }
    if let Some(vao) = shader.vao {
        ctx.bind_vertex_array(Some(vao));
    }
    for uniform in &shader.uniforms {
        set_uniform(ctx, uniform);
    }
    ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
    ctx.bind_texture(shader.tex);
}

fn set_uniform(ctx: &Ctx<'_>, uniform: &ShaderUniform) {
    let location = uniform.location.as_ref();
    match (uniform.kind, uniform.value) {
        (UniformKind::Float, UniformValue::Float(f)) => ctx.uniform_1_f32(location, f),
        (UniformKind::Int, UniformValue::Int(i)) | (UniformKind::Bool, UniformValue::Int(i)) => {
            ctx.uniform_1_i32(location, i);
        }
        (UniformKind::Bool, UniformValue::Float(f)) => ctx.uniform_1_i32(location, f as i32),
        (UniformKind::FloatVec2, UniformValue::FloatVec2(v)) => {
            ctx.uniform_2_f32(location, v[0], v[1]);
        }
        (UniformKind::FloatVec3, UniformValue::FloatVec3(v)) => {
            ctx.uniform_3_f32(location, v[0], v[1], v[2]);
        }
        (UniformKind::FloatVec4, UniformValue::FloatVec4(v)) => {
            ctx.uniform_4_f32(location, v);
        }
        (UniformKind::IntVec2, UniformValue::IntVec2(v))
        | (UniformKind::BoolVec2, UniformValue::IntVec2(v)) => {
            ctx.uniform_2_i32(location, v[0], v[1]);
        }
        (UniformKind::IntVec3, UniformValue::IntVec3(v))
        | (UniformKind::BoolVec3, UniformValue::IntVec3(v)) => {
            ctx.uniform_3_i32(location, v[0], v[1], v[2]);
        }
        (UniformKind::IntVec4, UniformValue::IntVec4(v))
        | (UniformKind::BoolVec4, UniformValue::IntVec4(v)) => {
            ctx.uniform_4_i32(location, v);
        }
        (UniformKind::FloatMat2, UniformValue::FloatMat2(v)) => {
            ctx.uniform_matrix_2_f32(location, &v);
        }
        (UniformKind::FloatMat3, UniformValue::FloatMat3(v)) => {
            ctx.uniform_matrix_3_f32(location, &v);
        }
        (UniformKind::FloatMat4, UniformValue::FloatMat4(v)) => {
            ctx.uniform_matrix_4_f32(location, &v);
        }
        // The C switch silently ignores mismatched tags.
        _ => {}
    }
}

fn lock_aspect_ratio_uint(ref_w: u32, ref_h: u32, w: &mut u32, h: &mut u32) {
    if *w * ref_h > *h * ref_w {
        *w = *h * ref_w / ref_h;
    } else if *w * ref_h < *h * ref_w {
        *h = *w * ref_h / ref_w;
    }
}

fn lock_integer_ratio_uint(reference: u32, val: &mut u32) {
    if *val >= reference {
        *val -= *val % reference;
    }
}

/// Safe façade over the `glow` calls the port needs. All `unsafe` GL entry points live here.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    gl: &'a glow::Context,
}

impl<'a> Ctx<'a> {
    /// Wraps a loaded `glow` context.
    #[must_use]
    pub fn new(gl: &'a glow::Context) -> Self {
        Self { gl }
    }

    /// `glGetString(GL_VERSION)`.
    #[must_use]
    pub fn version_string(&self) -> String {
        unsafe { self.gl.get_parameter_string(glow::VERSION) }
    }

    /// `glGetError`, returning the first pending error.
    #[must_use]
    pub fn error(&self) -> Option<u32> {
        let code = unsafe { self.gl.get_error() };
        (code != glow::NO_ERROR).then_some(code)
    }

    pub fn gen_framebuffer(&self, what: &str) -> Result<glow::Framebuffer, GlError> {
        unsafe {
            self.gl
                .create_framebuffer()
                .map_err(|e| GlError::new(what, e))
        }
    }

    pub fn delete_framebuffer(&self, fbo: glow::Framebuffer) {
        unsafe { self.gl.delete_framebuffer(fbo) };
    }

    pub fn gen_texture(&self, what: &str) -> Result<glow::Texture, GlError> {
        unsafe { self.gl.create_texture().map_err(|e| GlError::new(what, e)) }
    }

    pub fn delete_texture(&self, tex: glow::Texture) {
        unsafe { self.gl.delete_texture(tex) };
    }

    pub fn gen_buffer(&self, what: &str) -> Result<glow::Buffer, GlError> {
        unsafe { self.gl.create_buffer().map_err(|e| GlError::new(what, e)) }
    }

    pub fn delete_buffer(&self, buffer: glow::Buffer) {
        unsafe { self.gl.delete_buffer(buffer) };
    }

    pub fn buffer_data_i32(&self, target: u32, data: &[i32], usage: u32) {
        let bytes = data
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect::<Vec<u8>>();
        unsafe { self.gl.buffer_data_u8_slice(target, &bytes, usage) };
    }

    pub fn buffer_data_f32(&self, target: u32, data: &[f32], usage: u32) {
        let bytes = data
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect::<Vec<u8>>();
        unsafe { self.gl.buffer_data_u8_slice(target, &bytes, usage) };
    }

    pub fn gen_vertex_array(&self, what: &str) -> Result<glow::VertexArray, GlError> {
        unsafe {
            self.gl
                .create_vertex_array()
                .map_err(|e| GlError::new(what, e))
        }
    }

    pub fn delete_vertex_array(&self, vao: glow::VertexArray) {
        unsafe { self.gl.delete_vertex_array(vao) };
    }

    pub fn bind_framebuffer(&self, fbo: Option<glow::Framebuffer>) {
        unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, fbo) };
    }

    pub fn bind_texture(&self, tex: Option<glow::Texture>) {
        unsafe { self.gl.bind_texture(glow::TEXTURE_2D, tex) };
    }

    pub fn active_texture(&self, unit: u32) {
        unsafe { self.gl.active_texture(unit) };
    }

    pub fn tex_parameter_i32(&self, target: u32, parameter: u32, value: i32) {
        unsafe { self.gl.tex_parameter_i32(target, parameter, value) };
    }

    /// `glTexImage2D` with no pixel data.
    pub fn tex_image_2d(&self, width: i32, height: i32, format: TexFormat, data: Option<&[u8]>) {
        unsafe {
            self.gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                format.internal,
                width,
                height,
                0,
                format.format,
                format.ty,
                glow::PixelUnpackData::Slice(data),
            );
        }
    }

    /// `glTexImage2D` with `uint16_t` pixels (palette RAM, used with 5-6-5 uploads).
    pub fn tex_image_2d_u16(
        &self,
        width: i32,
        height: i32,
        format: TexFormat,
        data: Option<&[u16]>,
    ) {
        let bytes = data.map(|data| unsafe {
            std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2)
        });
        self.tex_image_2d(width, height, format, bytes);
    }

    pub fn tex_sub_image_2d(&self, region: Rectangle, format: u32, ty: u32, data: &[u8]) {
        unsafe {
            self.gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                region.x,
                region.y,
                region.width,
                region.height,
                format,
                ty,
                glow::PixelUnpackData::Slice(Some(data)),
            );
        }
    }

    pub fn framebuffer_texture_2d(&self, attachment: u32, tex: glow::Texture) {
        unsafe {
            self.gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                attachment,
                glow::TEXTURE_2D,
                Some(tex),
                0,
            );
        }
    }

    /// Checks `GL_FRAMEBUFFER_COMPLETE` after bindings changed.
    pub fn check_framebuffer(&self, waypoint: &str) -> Result<(), GlError> {
        let status = unsafe { self.gl.check_framebuffer_status(glow::FRAMEBUFFER) };
        if status == glow::FRAMEBUFFER_COMPLETE {
            Ok(())
        } else {
            Err(GlError::new(
                waypoint,
                format!("framebuffer status 0x{status:04X}"),
            ))
        }
    }

    pub fn use_program(&self, program: Option<glow::Program>) {
        unsafe { self.gl.use_program(program) };
    }

    pub fn compile_shader(
        &self,
        ty: u32,
        source: &str,
        what: &str,
    ) -> Result<glow::Shader, GlError> {
        let shader = unsafe { self.gl.create_shader(ty) };
        let shader = shader.map_err(|e| GlError::new(what, e))?;
        unsafe { self.gl.shader_source(shader, source) };
        unsafe { self.gl.compile_shader(shader) };
        let ok = unsafe { self.gl.get_shader_compile_status(shader) };
        if !ok {
            let log = unsafe { self.gl.get_shader_info_log(shader) };
            unsafe { self.gl.delete_shader(shader) };
            return Err(GlError::new(what, log));
        }
        Ok(shader)
    }

    pub fn compile_program(
        &self,
        vertex_header: &str,
        fragment_header: &str,
        vertex_body: &str,
        fragment_body: &str,
        what: &str,
    ) -> Result<glow::Program, GlError> {
        let vertex_source = format!("{vertex_header}{vertex_body}");
        let fragment_source = format!("{fragment_header}{fragment_body}");
        let vertex = self.compile_shader(glow::VERTEX_SHADER, &vertex_source, what)?;
        let fragment = self
            .compile_shader(glow::FRAGMENT_SHADER, &fragment_source, what)
            .inspect_err(|_| unsafe { self.gl.delete_shader(vertex) })?;
        let program = unsafe { self.gl.create_program() };
        let program = match program {
            Ok(program) => program,
            Err(e) => {
                unsafe {
                    self.gl.delete_shader(vertex);
                    self.gl.delete_shader(fragment);
                }
                return Err(GlError::new(what, e));
            }
        };
        unsafe {
            self.gl.attach_shader(program, vertex);
            self.gl.attach_shader(program, fragment);
            self.gl.link_program(program);
        }
        let ok = unsafe { self.gl.get_program_link_status(program) };
        if !ok {
            let log = unsafe { self.gl.get_program_info_log(program) };
            unsafe {
                self.gl.delete_shader(vertex);
                self.gl.delete_shader(fragment);
                self.gl.delete_program(program);
            }
            return Err(GlError::new(what, log));
        }
        unsafe {
            self.gl.delete_shader(vertex);
            self.gl.delete_shader(fragment);
        }
        Ok(program)
    }

    pub fn delete_program(&self, program: glow::Program) {
        unsafe { self.gl.delete_program(program) };
    }

    pub fn get_uniform_location(
        &self,
        program: glow::Program,
        name: &str,
    ) -> Option<glow::UniformLocation> {
        unsafe { self.gl.get_uniform_location(program, name) }
    }

    pub fn get_attrib_location(&self, program: glow::Program, name: &str) -> Option<u32> {
        unsafe { self.gl.get_attrib_location(program, name) }
    }

    pub fn uniform_1_f32(&self, location: Option<&glow::UniformLocation>, x: f32) {
        unsafe { self.gl.uniform_1_f32(location, x) };
    }

    pub fn uniform_2_f32(&self, location: Option<&glow::UniformLocation>, x: f32, y: f32) {
        unsafe { self.gl.uniform_2_f32(location, x, y) };
    }

    pub fn uniform_3_f32(&self, location: Option<&glow::UniformLocation>, x: f32, y: f32, z: f32) {
        unsafe { self.gl.uniform_3_f32(location, x, y, z) };
    }

    pub fn uniform_4_f32(&self, location: Option<&glow::UniformLocation>, value: [f32; 4]) {
        unsafe {
            self.gl
                .uniform_4_f32(location, value[0], value[1], value[2], value[3]);
        }
    }

    pub fn uniform_1_i32(&self, location: Option<&glow::UniformLocation>, x: i32) {
        unsafe { self.gl.uniform_1_i32(location, x) };
    }

    pub fn uniform_2_i32(&self, location: Option<&glow::UniformLocation>, x: i32, y: i32) {
        unsafe { self.gl.uniform_2_i32(location, x, y) };
    }

    pub fn uniform_3_i32(&self, location: Option<&glow::UniformLocation>, x: i32, y: i32, z: i32) {
        unsafe { self.gl.uniform_3_i32(location, x, y, z) };
    }

    pub fn uniform_4_i32(&self, location: Option<&glow::UniformLocation>, value: [i32; 4]) {
        unsafe {
            self.gl
                .uniform_4_i32(location, value[0], value[1], value[2], value[3]);
        }
    }

    pub fn uniform_1_i32_slice(&self, location: Option<&glow::UniformLocation>, value: &[i32]) {
        unsafe { self.gl.uniform_1_i32_slice(location, value) };
    }

    pub fn uniform_2_i32_slice(&self, location: Option<&glow::UniformLocation>, value: &[i32]) {
        unsafe { self.gl.uniform_2_i32_slice(location, value) };
    }

    pub fn uniform_4_i32_slice(&self, location: Option<&glow::UniformLocation>, value: &[i32]) {
        unsafe { self.gl.uniform_4_i32_slice(location, value) };
    }

    pub fn uniform_1_f32_slice(&self, location: Option<&glow::UniformLocation>, value: &[f32]) {
        unsafe { self.gl.uniform_1_f32_slice(location, value) };
    }

    pub fn uniform_matrix_2_f32(&self, location: Option<&glow::UniformLocation>, value: &[f32]) {
        unsafe { self.gl.uniform_matrix_2_f32_slice(location, false, value) };
    }

    pub fn uniform_matrix_3_f32(&self, location: Option<&glow::UniformLocation>, value: &[f32]) {
        unsafe { self.gl.uniform_matrix_3_f32_slice(location, false, value) };
    }

    pub fn uniform_matrix_4_f32(&self, location: Option<&glow::UniformLocation>, value: &[f32]) {
        unsafe { self.gl.uniform_matrix_4_f32_slice(location, false, value) };
    }

    pub fn viewport(&self, x: i32, y: i32, width: i32, height: i32) {
        unsafe { self.gl.viewport(x, y, width, height) };
    }

    #[must_use]
    pub fn viewport_value(&self) -> [i32; 4] {
        let mut out = [0; 4];
        unsafe { self.gl.get_parameter_i32_slice(glow::VIEWPORT, &mut out) };
        out
    }

    pub fn scissor(&self, x: i32, y: i32, width: i32, height: i32) {
        unsafe { self.gl.scissor(x, y, width, height) };
    }

    pub fn enable(&self, cap: u32) {
        unsafe { self.gl.enable(cap) };
    }

    pub fn disable(&self, cap: u32) {
        unsafe { self.gl.disable(cap) };
    }

    pub fn clear_color(&self, r: f32, g: f32, b: f32, a: f32) {
        unsafe { self.gl.clear_color(r, g, b, a) };
    }

    pub fn clear(&self, mask: u32) {
        unsafe { self.gl.clear(mask) };
    }

    pub fn clear_depth_f32(&self, depth: f32) {
        unsafe { self.gl.clear_depth_f32(depth) };
    }

    pub fn clear_stencil(&self, value: i32) {
        unsafe { self.gl.clear_stencil(value) };
    }

    pub fn clear_buffer_i32(&self, target: u32, draw_buffer: u32, values: &[i32]) {
        unsafe { self.gl.clear_buffer_i32_slice(target, draw_buffer, values) };
    }

    pub fn draw_buffers(&self, buffers: &[u32]) {
        unsafe { self.gl.draw_buffers(buffers) };
    }

    pub fn draw_arrays(&self, mode: u32, first: i32, count: i32) {
        unsafe { self.gl.draw_arrays(mode, first, count) };
    }

    pub fn depth_mask(&self, value: bool) {
        unsafe { self.gl.depth_mask(value) };
    }

    pub fn stencil_mask(&self, mask: u32) {
        unsafe { self.gl.stencil_mask(mask) };
    }

    pub fn stencil_func(&self, func: u32, reference: i32, mask: u32) {
        unsafe { self.gl.stencil_func(func, reference, mask) };
    }

    pub fn stencil_op(&self, stencil_fail: u32, depth_fail: u32, pass: u32) {
        unsafe { self.gl.stencil_op(stencil_fail, depth_fail, pass) };
    }

    pub fn blend_func(&self, src: u32, dst: u32) {
        unsafe { self.gl.blend_func(src, dst) };
    }

    pub fn depth_func(&self, func: u32) {
        unsafe { self.gl.depth_func(func) };
    }

    pub fn pixel_store_i32(&self, parameter: u32, value: i32) {
        unsafe { self.gl.pixel_store_i32(parameter, value) };
    }

    pub fn read_pixels(&self, region: Rectangle, format: u32, ty: u32, out: &mut [u8]) {
        unsafe {
            self.gl.read_pixels(
                region.x,
                region.y,
                region.width,
                region.height,
                format,
                ty,
                glow::PixelPackData::Slice(Some(out)),
            );
        }
    }

    pub fn finish(&self) {
        unsafe { self.gl.finish() };
    }

    pub fn bind_buffer(&self, target: u32, buffer: Option<glow::Buffer>) {
        unsafe { self.gl.bind_buffer(target, buffer) };
    }

    pub fn bind_vertex_array(&self, vao: Option<glow::VertexArray>) {
        unsafe { self.gl.bind_vertex_array(vao) };
    }

    pub fn enable_vertex_attrib_array(&self, index: u32) {
        unsafe { self.gl.enable_vertex_attrib_array(index) };
    }

    pub fn vertex_attrib_pointer_f32(
        &self,
        index: u32,
        size: i32,
        ty: u32,
        normalized: bool,
        stride: i32,
        offset: i32,
    ) {
        unsafe {
            self.gl
                .vertex_attrib_pointer_f32(index, size, ty, normalized, stride, offset);
        }
    }
}
