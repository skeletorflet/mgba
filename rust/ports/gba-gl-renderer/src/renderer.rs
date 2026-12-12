//! GBA OpenGL renderer, ported from `src/gba/renderers/gl.c`.
//!
//! The renderer keeps the C draw architecture: four background framebuffers, an object
//! framebuffer with color/flags/depth-stencil attachments, a window framebuffer, a backdrop
//! flags texture and the final composite pass. Register writes update CPU shadow state and mark
//! dirty flags; uploads and draws are batched per scanline exactly like the original.
//!
//! Host memory (VRAM, palette RAM, OAM) is read through [`Host`] and never copied into the
//! renderer, matching `renderer->d.vram`/`palette`/`oam`. The one exception is the OAM matrix
//! cache: the C renderer dereferences OAM during `drawScanline`/`finishFrame`, while this API
//! borrows the host only for the calls that receive it, so the 32 affine matrices are cached
//! when OAM is cleaned.
//!
//! `loadState`/`saveState` are unimplemented in the C renderer and return `false`/`None` here.
//! `putPixels` is a TODO in the original and is a no-op here. The cache-set forwarding hooks
//! (`renderer->cache`) are not modelled, matching the software renderer port; the machine is
//! expected to forward its own cache writes.

use crate::backend::{Ctx, GlError, GlInfo, TexFormat};
use crate::shaders;

/// `GBA_VIDEO_HORIZONTAL_PIXELS`.
pub const GBA_VIDEO_HORIZONTAL_PIXELS: i32 = 240;
/// `GBA_VIDEO_VERTICAL_PIXELS`.
pub const GBA_VIDEO_VERTICAL_PIXELS: i32 = 160;
/// `BASE_TILE`.
pub const BASE_TILE: u32 = 0x1_0000;
/// `OPENGL_MAGIC`.
pub const OPENGL_MAGIC: u32 = 0x6E72_6C67;
/// `OBJ_LENGTH`.
pub const OBJ_LENGTH: i32 = 1210;
/// `OBJ_HBLANK_FREE_LENGTH`.
pub const OBJ_HBLANK_FREE_LENGTH: i32 = 954;

const GBA_GL_FBO_OBJ: usize = 0;
const GBA_GL_FBO_BACKDROP: usize = 1;
const GBA_GL_FBO_WINDOW: usize = 2;
const GBA_GL_FBO_OUTPUT: usize = 3;
const GBA_GL_FBO_MAX: usize = 4;

const GBA_GL_TEX_OBJ_COLOR: usize = 0;
const GBA_GL_TEX_OBJ_FLAGS: usize = 1;
const GBA_GL_TEX_OBJ_DEPTH: usize = 2;
const GBA_GL_TEX_BACKDROP: usize = 3;
const GBA_GL_TEX_WINDOW: usize = 4;
const GBA_GL_TEX_MAX: usize = 5;

const GBA_GL_UNIFORM_MAX: usize = 14;

const VS_LOC: usize = 0;
const VS_MAXPOS: usize = 1;

const BG_VRAM: usize = 2;
const BG_PALETTE: usize = 3;
const BG_SCREENBASE: usize = 4;
const BG_CHARBASE: usize = 5;
const BG_SIZE: usize = 6;
const BG_OFFSET: usize = 7;
const BG_TRANSFORM: usize = 8;
const BG_RANGE: usize = 9;
const BG_MOSAIC: usize = 10;
const BG_OLDCHARBASE: usize = 11;

const OBJ_VRAM: usize = 2;
const OBJ_PALETTE: usize = 3;
const OBJ_CHARBASE: usize = 4;
const OBJ_TILE: usize = 5;
const OBJ_STRIDE: usize = 6;
const OBJ_LOCALPALETTE: usize = 7;
const OBJ_INFLAGS: usize = 8;
const OBJ_TRANSFORM: usize = 9;
const OBJ_DIMS: usize = 10;
const OBJ_OBJWIN: usize = 11;
const OBJ_MOSAIC: usize = 12;
const OBJ_CYCLES: usize = 13;

const WIN_DISPCNT: usize = 2;
const WIN_BLEND: usize = 3;
const WIN_FLAGS: usize = 4;
const WIN_WIN0: usize = 5;
const WIN_WIN1: usize = 6;
const WIN_CIRCLE0: usize = 7;
const WIN_CIRCLE1: usize = 8;
const WIN_DISABLE_INTERP: usize = 9;

const FINALIZE_SCALE: usize = 2;
const FINALIZE_LAYERS: usize = 3;
const FINALIZE_FLAGS: usize = 4;
const FINALIZE_WINDOW: usize = 5;
const FINALIZE_PALETTE: usize = 6;
const FINALIZE_BACKDROP: usize = 7;

const MODE0_UNIFORMS: &[(&str, usize)] = &[
    ("loc", VS_LOC),
    ("maxPos", VS_MAXPOS),
    ("vram", BG_VRAM),
    ("palette", BG_PALETTE),
    ("screenBase", BG_SCREENBASE),
    ("charBase", BG_CHARBASE),
    ("size", BG_SIZE),
    ("offset", BG_OFFSET),
    ("mosaic", BG_MOSAIC),
];

const MODE2_UNIFORMS: &[(&str, usize)] = &[
    ("loc", VS_LOC),
    ("maxPos", VS_MAXPOS),
    ("vram", BG_VRAM),
    ("palette", BG_PALETTE),
    ("screenBase", BG_SCREENBASE),
    ("oldCharBase", BG_OLDCHARBASE),
    ("charBase", BG_CHARBASE),
    ("size", BG_SIZE),
    ("offset", BG_OFFSET),
    ("transform", BG_TRANSFORM),
    ("range", BG_RANGE),
    ("mosaic", BG_MOSAIC),
];

const MODE35_UNIFORMS: &[(&str, usize)] = &[
    ("loc", VS_LOC),
    ("maxPos", VS_MAXPOS),
    ("vram", BG_VRAM),
    ("charBase", BG_CHARBASE),
    ("size", BG_SIZE),
    ("offset", BG_OFFSET),
    ("transform", BG_TRANSFORM),
    ("range", BG_RANGE),
    ("mosaic", BG_MOSAIC),
];

const MODE4_UNIFORMS: &[(&str, usize)] = &[
    ("loc", VS_LOC),
    ("maxPos", VS_MAXPOS),
    ("vram", BG_VRAM),
    ("palette", BG_PALETTE),
    ("charBase", BG_CHARBASE),
    ("size", BG_SIZE),
    ("offset", BG_OFFSET),
    ("transform", BG_TRANSFORM),
    ("range", BG_RANGE),
    ("mosaic", BG_MOSAIC),
];

const OBJ_UNIFORMS: &[(&str, usize)] = &[
    ("loc", VS_LOC),
    ("maxPos", VS_MAXPOS),
    ("vram", OBJ_VRAM),
    ("palette", OBJ_PALETTE),
    ("charBase", OBJ_CHARBASE),
    ("stride", OBJ_STRIDE),
    ("localPalette", OBJ_LOCALPALETTE),
    ("inflags", OBJ_INFLAGS),
    ("transform", OBJ_TRANSFORM),
    ("dims", OBJ_DIMS),
    ("objwin", OBJ_OBJWIN),
    ("mosaic", OBJ_MOSAIC),
    ("cyclesRemaining", OBJ_CYCLES),
    ("tile", OBJ_TILE),
];

const OBJ_PRIORITY_UNIFORMS: &[(&str, usize)] = &[
    ("loc", VS_LOC),
    ("maxPos", VS_MAXPOS),
    ("inflags", OBJ_INFLAGS),
];

const WINDOW_UNIFORMS: &[(&str, usize)] = &[
    ("loc", VS_LOC),
    ("maxPos", VS_MAXPOS),
    ("dispcnt", WIN_DISPCNT),
    ("blend", WIN_BLEND),
    ("flags", WIN_FLAGS),
    ("win0", WIN_WIN0),
    ("win1", WIN_WIN1),
    ("circle0", WIN_CIRCLE0),
    ("circle1", WIN_CIRCLE1),
    ("disableInterp", WIN_DISABLE_INTERP),
];

const FINALIZE_UNIFORMS: &[(&str, usize)] = &[
    ("loc", VS_LOC),
    ("maxPos", VS_MAXPOS),
    ("scale", FINALIZE_SCALE),
    ("layers", FINALIZE_LAYERS),
    ("objFlags", FINALIZE_FLAGS),
    ("window", FINALIZE_WINDOW),
    ("palette", FINALIZE_PALETTE),
    ("backdropFlags", FINALIZE_BACKDROP),
];

/// `GBAVideoObjSizes`, from `src/gba/video.c`.
pub const GBA_VIDEO_OBJ_SIZES: [[i32; 2]; 16] = [
    [8, 8],
    [16, 16],
    [32, 32],
    [64, 64],
    [16, 8],
    [32, 8],
    [32, 16],
    [64, 32],
    [8, 16],
    [8, 32],
    [16, 32],
    [32, 64],
    [0, 0],
    [0, 0],
    [0, 0],
    [0, 0],
];

/// Memory the renderer reads through `struct GBAVideoRenderer`.
pub trait Host {
    /// Byte-addressed VRAM (`0x18000` bytes).
    fn vram(&self) -> &[u8];
    /// Palette RAM, 512 halfwords.
    fn palette(&self) -> &[u16];
    /// OAM, 512 halfwords (the raw view of `union GBAOAM`).
    fn oam(&self) -> &[u16];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Obj {
    a: u16,
    b: u16,
    c: u16,
    #[allow(dead_code)]
    d: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sprite {
    obj: Obj,
    y: i16,
    end_y: i16,
    cycles: i16,
}

#[derive(Clone, Copy, Debug)]
struct Affine {
    dx: i16,
    dmx: i16,
    dy: i16,
    dmy: i16,
    sx: i32,
    sy: i32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Region {
    start: u8,
    end: u8,
}

#[derive(Clone, Copy, Debug, Default)]
struct WindowN {
    h: Region,
    v: Region,
    control: u8,
    offset_x: i16,
    offset_y: i16,
}

#[derive(Debug)]
struct Background {
    fbo: glow::Framebuffer,
    tex: glow::Texture,
    enabled_at_y: i32,
    priority: u32,
    char_base: u32,
    old_char_base: u32,
    mosaic: bool,
    multipalette: bool,
    screen_base: u32,
    overflow: bool,
    size: u32,
    target1: bool,
    target2: bool,
    x: u16,
    y: u16,
    refx: i32,
    refy: i32,
    offset_x: i32,
    offset_y: i32,
    affine: Affine,
    scanline_affine: [i32; (GBA_VIDEO_VERTICAL_PIXELS as usize) * 4],
    scanline_offset: [i32; GBA_VIDEO_VERTICAL_PIXELS as usize],
}

impl Background {
    fn new(fbo: glow::Framebuffer, tex: glow::Texture) -> Self {
        Self {
            fbo,
            tex,
            enabled_at_y: i32::MAX,
            priority: 0,
            char_base: 0,
            old_char_base: 0,
            mosaic: false,
            multipalette: false,
            screen_base: 0,
            overflow: false,
            size: 0,
            target1: false,
            target2: false,
            x: 0,
            y: 0,
            refx: 0,
            refy: 0,
            offset_x: 0,
            offset_y: 0,
            affine: Affine {
                dx: 256,
                dmx: 0,
                dy: 0,
                dmy: 256,
                sx: 0,
                sy: 0,
            },
            scanline_affine: [0; (GBA_VIDEO_VERTICAL_PIXELS as usize) * 4],
            scanline_offset: [0; GBA_VIDEO_VERTICAL_PIXELS as usize],
        }
    }
}

struct GbaShader {
    program: glow::Program,
    vao: glow::VertexArray,
    uniforms: [Option<glow::UniformLocation>; GBA_GL_UNIFORM_MAX],
}

impl GbaShader {
    fn deinit(&self, ctx: &Ctx<'_>) {
        ctx.delete_program(self.program);
        ctx.delete_vertex_array(self.vao);
    }
}

/// `struct GBAVideoGLRenderer`.
pub struct Renderer<'a> {
    ctx: Ctx<'a>,
    info: GlInfo,

    temporary_buffer: Vec<u8>,

    bg: [Background; 4],

    oam_max: usize,
    oam_dirty: bool,
    sprites: [Sprite; 128],
    oam_matrices: [[i16; 4]; 32],
    obj_offset_x: i16,
    obj_offset_y: i16,

    fbo: [glow::Framebuffer; GBA_GL_FBO_MAX],
    layers: [glow::Texture; GBA_GL_TEX_MAX],
    vbo: glow::Buffer,

    output_tex: glow::Texture,
    output_tex_dirty: bool,

    palette_tex: glow::Texture,
    shadow_palette: Box<[u16]>,
    next_palette: usize,
    palette_dirty_scanlines: i32,
    palette_dirty: bool,

    vram_tex: glow::Texture,
    vram_dirty: u32,

    shadow_regs: [u16; 0x30],
    regs_dirty: u64,

    bg_shader: [GbaShader; 6],
    obj_shader: [GbaShader; 3],
    window_shader: GbaShader,
    finalize_shader: GbaShader,

    dispcnt: u16,

    target1_obj: bool,
    target1_bd: bool,
    target2_obj: bool,
    target2_bd: bool,
    blend_effect: u16,
    blda: u16,
    bldb: u16,
    bldy: u16,

    mosaic: u16,

    win_n: [WindowN; 2],
    win_n_history: [[i32; (GBA_VIDEO_VERTICAL_PIXELS as usize) * 4]; 2],
    sprite_cycles: [i32; GBA_VIDEO_VERTICAL_PIXELS as usize],

    winout: u8,
    objwin: u8,

    first_affine: i32,
    first_y: i32,
    last_y: i32,

    scale: i32,
    is_es: bool,

    disable_bg: [bool; 4],
    disable_obj: bool,
    deinitialized: bool,
}

impl<'a> Renderer<'a> {
    /// `GBAVideoGLRendererCreate` + `GBAVideoGLRendererInit`.
    pub fn new<H: Host + ?Sized>(gl: &'a glow::Context, host: &H) -> Result<Self, GlError> {
        let ctx = Ctx::new(gl);
        let info = GlInfo::load(&ctx);

        let mut framebuffers = Vec::with_capacity(GBA_GL_FBO_MAX);
        for _ in 0..GBA_GL_FBO_MAX {
            framebuffers.push(ctx.gen_framebuffer("GBA framebuffer")?);
        }
        let mut layer_textures = Vec::with_capacity(GBA_GL_TEX_MAX);
        for _ in 0..GBA_GL_TEX_MAX {
            layer_textures.push(ctx.gen_texture("GBA attachment")?);
        }

        let vram_tex = ctx.gen_texture("GBA VRAM texture")?;
        ctx.bind_texture(Some(vram_tex));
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
        ctx.tex_image_2d(
            256,
            192,
            TexFormat {
                internal: glow::R16UI as i32,
                format: glow::RED_INTEGER,
                ty: glow::UNSIGNED_SHORT,
            },
            None,
        );

        let palette_tex = ctx.gen_texture("GBA palette texture")?;
        ctx.bind_texture(Some(palette_tex));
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
        ctx.tex_image_2d(
            512,
            GBA_VIDEO_VERTICAL_PIXELS,
            TexFormat {
                internal: glow::RGB as i32,
                format: glow::RGB,
                ty: glow::UNSIGNED_SHORT_5_6_5,
            },
            None,
        );

        let vbo = ctx.gen_buffer("GBA vertex buffer")?;
        ctx.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        ctx.buffer_data_i32(
            glow::ARRAY_BUFFER,
            &[0, 0, 0, 1, 1, 1, 1, 0],
            glow::STATIC_DRAW,
        );

        let mut backgrounds = Vec::with_capacity(4);
        for index in 0..4 {
            let fbo = ctx.gen_framebuffer("GBA background framebuffer")?;
            let tex = ctx.gen_texture("GBA background texture")?;
            let _ = index;
            backgrounds.push(Background::new(fbo, tex));
        }
        let bg = backgrounds.try_into().expect("four backgrounds");
        let [fbo_0, fbo_1, fbo_2, fbo_3]: [glow::Framebuffer; 4] =
            framebuffers.try_into().expect("four framebuffers");
        let [layer_0, layer_1, layer_2, layer_3, layer_4]: [glow::Texture; 5] =
            layer_textures.try_into().expect("five layer textures");

        let compile = |sources: &[String], uniforms: &[(&str, usize)]| {
            compile_gba_shader(&ctx, &info, vbo, sources, uniforms)
        };
        let bg_shader = [
            compile(
                &[shaders::render_mode0(), shaders::RENDER_TILE16.to_owned()],
                MODE0_UNIFORMS,
            )?,
            compile(
                &[shaders::render_mode0(), shaders::RENDER_TILE256.to_owned()],
                MODE0_UNIFORMS,
            )?,
            compile(
                &[
                    shaders::render_mode2(),
                    shaders::INTERPOLATE.to_owned(),
                    shaders::FETCH_TILE_OVERFLOW.to_owned(),
                ],
                MODE2_UNIFORMS,
            )?,
            compile(
                &[
                    shaders::render_mode2(),
                    shaders::INTERPOLATE.to_owned(),
                    shaders::FETCH_TILE_NO_OVERFLOW.to_owned(),
                ],
                MODE2_UNIFORMS,
            )?,
            compile(
                &[shaders::render_mode4(), shaders::INTERPOLATE.to_owned()],
                MODE4_UNIFORMS,
            )?,
            compile(
                &[shaders::render_mode35(), shaders::INTERPOLATE.to_owned()],
                MODE35_UNIFORMS,
            )?,
        ];
        let obj_shader = [
            compile(
                &[shaders::render_obj(), shaders::RENDER_TILE16.to_owned()],
                OBJ_UNIFORMS,
            )?,
            compile(
                &[shaders::render_obj(), shaders::RENDER_TILE256.to_owned()],
                OBJ_UNIFORMS,
            )?,
            compile(
                &[shaders::RENDER_OBJ_PRIORITY.to_owned()],
                OBJ_PRIORITY_UNIFORMS,
            )?,
        ];
        let window_shader = compile(&[shaders::RENDER_WINDOW.to_owned()], WINDOW_UNIFORMS)?;
        let finalize_shader = compile(&[shaders::FINALIZE.to_owned()], FINALIZE_UNIFORMS)?;
        ctx.bind_vertex_array(None);

        let output_tex = ctx.gen_texture("GBA output texture")?;
        let is_es = info.is_es;
        let mut renderer = Self {
            ctx,
            info,
            temporary_buffer: Vec::new(),
            bg,
            oam_max: 0,
            oam_dirty: true,
            sprites: [Sprite::default(); 128],
            oam_matrices: [[0; 4]; 32],
            obj_offset_x: 0,
            obj_offset_y: 0,
            fbo: [fbo_0, fbo_1, fbo_2, fbo_3],
            layers: [layer_0, layer_1, layer_2, layer_3, layer_4],
            vbo,
            output_tex,
            output_tex_dirty: true,
            palette_tex,
            shadow_palette: vec![0; 512 * GBA_VIDEO_VERTICAL_PIXELS as usize].into_boxed_slice(),
            next_palette: 0,
            palette_dirty_scanlines: GBA_VIDEO_VERTICAL_PIXELS,
            palette_dirty: true,
            vram_tex,
            vram_dirty: 0x00FF_FFFF,
            shadow_regs: [0; 0x30],
            regs_dirty: 0,
            bg_shader,
            obj_shader,
            window_shader,
            finalize_shader,
            dispcnt: 0,
            target1_obj: false,
            target1_bd: false,
            target2_obj: false,
            target2_bd: false,
            blend_effect: 0,
            blda: 0,
            bldb: 0,
            bldy: 0,
            mosaic: 0,
            win_n: [WindowN::default(); 2],
            win_n_history: [[0; (GBA_VIDEO_VERTICAL_PIXELS as usize) * 4]; 2],
            sprite_cycles: [0; GBA_VIDEO_VERTICAL_PIXELS as usize],
            winout: 0,
            objwin: 0,
            first_affine: -1,
            first_y: -1,
            last_y: -1,
            scale: 1,
            is_es,
            disable_bg: [false; 4],
            disable_obj: false,
            deinitialized: false,
        };
        renderer.init_framebuffers();
        renderer.reset(host);
        Ok(renderer)
    }

    /// `GBAVideoGLRendererReset`.
    pub fn reset<H: Host + ?Sized>(&mut self, host: &H) {
        self.oam_dirty = true;
        self.oam_max = 0;
        self.palette_dirty = true;
        self.vram_dirty = 0x00FF_FFFF;
        self.first_affine = -1;
        self.first_y = -1;
        self.last_y = -1;
        self.dispcnt = 0x0080;
        self.mosaic = 0;
        self.next_palette = 0;
        self.palette_dirty_scanlines = GBA_VIDEO_VERTICAL_PIXELS;
        self.shadow_regs = [0; 0x30];
        self.shadow_regs[0x000 >> 1] = self.dispcnt;
        self.regs_dirty = 0xFFFF_FFFF_FFFE;
        self.obj_offset_x = 0;
        self.obj_offset_y = 0;
        for background in &mut self.bg {
            *background = Background::new(background.fbo, background.tex);
        }
        self.win_n[0].offset_x = 0;
        self.win_n[0].offset_y = 0;
        self.win_n[1].offset_x = 0;
        self.win_n[1].offset_y = 0;
        let palette = host.palette();
        for i in 0..512 {
            let value = palette.get(i).copied().unwrap_or(0);
            self.shadow_palette[i] = shadow_palette_entry(value);
        }
        for entry in self.shadow_palette.iter_mut().skip(512) {
            *entry = 0;
        }
    }

    /// `_GBACoreAdjustVideoLayer`: offsets one layer.
    ///
    /// `id` is the `GBA_LAYER_*` index (`0..=3` backgrounds, `4` objects, `5..=6` the two
    /// hardware windows); an out-of-range id is ignored exactly like the C switch's `default`.
    pub fn set_layer_offset(&mut self, id: usize, x: i32, y: i32) {
        match id {
            0..=3 => {
                self.bg[id].offset_x = x;
                self.bg[id].offset_y = y;
            }
            4 => {
                self.obj_offset_x = x as i16;
                self.obj_offset_y = y as i16;
                self.oam_dirty = true;
            }
            5 | 6 => {
                self.win_n[id - 5].offset_x = x as i16;
                self.win_n[id - 5].offset_y = y as i16;
            }
            _ => {}
        }
    }

    /// `GBA_LAYER_OBJ`: moves every sprite by `(x, y)`.
    pub fn set_obj_offset(&mut self, x: i32, y: i32) {
        self.set_layer_offset(4, x, y);
    }

    /// `GBA_LAYER_WIN0 + index`: moves one hardware window by `(x, y)`.
    pub fn set_window_offset(&mut self, index: usize, x: i32, y: i32) {
        if index < self.win_n.len() {
            self.set_layer_offset(5 + index, x, y);
        }
    }

    /// `GBA_LAYER_BG0 + index`: moves one background by `(x, y)`.
    pub fn set_bg_offset(&mut self, index: usize, x: i32, y: i32) {
        if index < self.bg.len() {
            self.set_layer_offset(index, x, y);
        }
    }

    /// `GBAVideoGLRendererDeinit`.
    pub fn deinit(&mut self) {
        if self.deinitialized {
            return;
        }
        self.deinitialized = true;
        for shader in &self.bg_shader {
            shader.deinit(&self.ctx);
        }
        for shader in &self.obj_shader {
            shader.deinit(&self.ctx);
        }
        self.window_shader.deinit(&self.ctx);
        self.finalize_shader.deinit(&self.ctx);
        for fbo in self.fbo {
            self.ctx.delete_framebuffer(fbo);
        }
        for tex in self.layers {
            self.ctx.delete_texture(tex);
        }
        self.ctx.delete_texture(self.vram_tex);
        self.ctx.delete_texture(self.palette_tex);
        self.ctx.delete_texture(self.output_tex);
        self.ctx.delete_buffer(self.vbo);
        for background in &self.bg {
            self.ctx.delete_framebuffer(background.fbo);
            self.ctx.delete_texture(background.tex);
        }
    }

    /// `GBAVideoGLRendererId`.
    #[must_use]
    pub fn renderer_id(&self) -> u32 {
        OPENGL_MAGIC
    }

    /// `GBAVideoGLRendererLoadState` (unimplemented in the original).
    pub fn load_state(&mut self, _state: &[u8]) -> bool {
        false
    }

    /// `GBAVideoGLRendererSaveState` (unimplemented in the original).
    #[must_use]
    pub fn save_state(&self) -> Option<Vec<u8>> {
        None
    }

    /// `GBAVideoGLRendererWriteVRAM`.
    pub fn write_vram(&mut self, address: u32) {
        self.vram_dirty |= 1 << (address >> 12);
    }

    /// `GBAVideoGLRendererWriteOAM`.
    pub fn write_oam(&mut self, _oam: u32) {
        self.oam_dirty = true;
    }

    /// `GBAVideoGLRendererWritePalette`.
    pub fn write_palette(&mut self, address: u32, value: u16) {
        self.palette_dirty = true;
        self.palette_dirty_scanlines = GBA_VIDEO_VERTICAL_PIXELS;
        let index = (address >> 1) as usize;
        if index < 512 {
            let row = self.next_palette * 512;
            self.shadow_palette[row + index] = shadow_palette_entry(value);
        }
    }

    /// `GBAVideoGLRendererWriteVideoRegister`.
    pub fn write_video_register(&mut self, address: u32, value: u16) -> u16 {
        let mut value = value;
        let mut dirty = false;
        match address {
            reg::DISPCNT => {
                value &= 0xFFF7;
                dirty = true;
            }
            reg::BG0CNT | reg::BG1CNT => {
                value &= 0xDFFF;
                dirty = true;
            }
            reg::BG0HOFS => {
                value &= 0x01FF;
                self.bg[0].x = value;
            }
            reg::BG0VOFS => {
                value &= 0x01FF;
                self.bg[0].y = value;
            }
            reg::BG1HOFS => {
                value &= 0x01FF;
                self.bg[1].x = value;
            }
            reg::BG1VOFS => {
                value &= 0x01FF;
                self.bg[1].y = value;
            }
            reg::BG2HOFS => {
                value &= 0x01FF;
                self.bg[2].x = value;
            }
            reg::BG2VOFS => {
                value &= 0x01FF;
                self.bg[2].y = value;
            }
            reg::BG3HOFS => {
                value &= 0x01FF;
                self.bg[3].x = value;
            }
            reg::BG3VOFS => {
                value &= 0x01FF;
                self.bg[3].y = value;
            }
            reg::BG2PA => self.bg[2].affine.dx = value as i16,
            reg::BG2PB => self.bg[2].affine.dmx = value as i16,
            reg::BG2PC => self.bg[2].affine.dy = value as i16,
            reg::BG2PD => self.bg[2].affine.dmy = value as i16,
            reg::BG2X_LO => write_bgx_lo(&mut self.bg[2], value),
            reg::BG2X_HI => write_bgx_hi(&mut self.bg[2], value),
            reg::BG2Y_LO => write_bgy_lo(&mut self.bg[2], value),
            reg::BG2Y_HI => write_bgy_hi(&mut self.bg[2], value),
            reg::BG3PA => self.bg[3].affine.dx = value as i16,
            reg::BG3PB => self.bg[3].affine.dmx = value as i16,
            reg::BG3PC => self.bg[3].affine.dy = value as i16,
            reg::BG3PD => self.bg[3].affine.dmy = value as i16,
            reg::BG3X_LO => write_bgx_lo(&mut self.bg[3], value),
            reg::BG3X_HI => write_bgx_hi(&mut self.bg[3], value),
            reg::BG3Y_LO => write_bgy_lo(&mut self.bg[3], value),
            reg::BG3Y_HI => write_bgy_hi(&mut self.bg[3], value),
            reg::BLDALPHA => {
                value &= 0x1F1F;
                dirty = true;
            }
            reg::BLDY => {
                value &= 0x1F;
                if value > 0x10 {
                    value = 0x10;
                }
                dirty = true;
            }
            reg::WIN0H => {
                self.win_n[0].h.end = value as u8;
                self.win_n[0].h.start = (value >> 8) as u8;
                if i32::from(self.win_n[0].h.start) > GBA_VIDEO_HORIZONTAL_PIXELS
                    && self.win_n[0].h.start > self.win_n[0].h.end
                {
                    self.win_n[0].h.start = 0;
                }
                if i32::from(self.win_n[0].h.end) > GBA_VIDEO_HORIZONTAL_PIXELS {
                    self.win_n[0].h.end = GBA_VIDEO_HORIZONTAL_PIXELS as u8;
                    if i32::from(self.win_n[0].h.start) > GBA_VIDEO_HORIZONTAL_PIXELS {
                        self.win_n[0].h.start = GBA_VIDEO_HORIZONTAL_PIXELS as u8;
                    }
                }
            }
            reg::WIN1H => {
                self.win_n[1].h.end = value as u8;
                self.win_n[1].h.start = (value >> 8) as u8;
                if i32::from(self.win_n[1].h.start) > GBA_VIDEO_HORIZONTAL_PIXELS
                    && self.win_n[1].h.start > self.win_n[1].h.end
                {
                    self.win_n[1].h.start = 0;
                }
                if i32::from(self.win_n[1].h.end) > GBA_VIDEO_HORIZONTAL_PIXELS {
                    self.win_n[1].h.end = GBA_VIDEO_HORIZONTAL_PIXELS as u8;
                    if i32::from(self.win_n[1].h.start) > GBA_VIDEO_HORIZONTAL_PIXELS {
                        self.win_n[1].h.start = GBA_VIDEO_HORIZONTAL_PIXELS as u8;
                    }
                }
            }
            reg::WIN0V => {
                self.win_n[0].v.end = value as u8;
                self.win_n[0].v.start = (value >> 8) as u8;
                if i32::from(self.win_n[0].v.start) > GBA_VIDEO_VERTICAL_PIXELS
                    && self.win_n[0].v.start > self.win_n[0].v.end
                {
                    self.win_n[0].v.start = 0;
                }
                if i32::from(self.win_n[0].v.end) > GBA_VIDEO_VERTICAL_PIXELS {
                    self.win_n[0].v.end = GBA_VIDEO_VERTICAL_PIXELS as u8;
                    if i32::from(self.win_n[0].v.start) > GBA_VIDEO_VERTICAL_PIXELS {
                        self.win_n[0].v.start = GBA_VIDEO_VERTICAL_PIXELS as u8;
                    }
                }
            }
            reg::WIN1V => {
                self.win_n[1].v.end = value as u8;
                self.win_n[1].v.start = (value >> 8) as u8;
                if i32::from(self.win_n[1].v.start) > GBA_VIDEO_VERTICAL_PIXELS
                    && self.win_n[1].v.start > self.win_n[1].v.end
                {
                    self.win_n[1].v.start = 0;
                }
                if i32::from(self.win_n[1].v.end) > GBA_VIDEO_VERTICAL_PIXELS {
                    self.win_n[1].v.end = GBA_VIDEO_VERTICAL_PIXELS as u8;
                    if i32::from(self.win_n[1].v.start) > GBA_VIDEO_VERTICAL_PIXELS {
                        self.win_n[1].v.start = GBA_VIDEO_VERTICAL_PIXELS as u8;
                    }
                }
            }
            reg::WININ | reg::WINOUT => {
                value &= 0x3F3F;
                dirty = true;
            }
            _ => dirty = true,
        }
        let index = (address >> 1) as usize;
        if index < self.shadow_regs.len() {
            if self.shadow_regs[index] == value {
                dirty = false;
            } else {
                self.shadow_regs[index] = value;
            }
        }
        if dirty {
            self.regs_dirty |= 1u64 << (index.min(63));
        }
        value
    }

    /// `GBAVideoGLRendererDrawScanline`.
    pub fn draw_scanline<H: Host + ?Sized>(&mut self, host: &H, y: i32) {
        if !(0..GBA_VIDEO_VERTICAL_PIXELS).contains(&y) {
            return;
        }
        if dispcnt_mode(self.dispcnt) != 0 {
            if self.first_affine < 0 {
                self.first_affine = y;
            }
        } else {
            self.first_affine = -1;
        }

        if (self.needs_vram_upload(y) || self.oam_dirty || self.regs_dirty != 0)
            && self.first_y >= 0
        {
            self.draw_scanlines(y - 1);
            self.first_y = y;
            self.ctx.bind_vertex_array(None);
        }
        if self.first_y < 0 {
            self.first_y = y;
        }
        self.last_y = y;

        for i in 0..0x30 {
            if self.regs_dirty & (1u64 << i) == 0 {
                continue;
            }
            let value = self.shadow_regs[i];
            self.clean_register((i as u32) << 1, value);
        }
        self.regs_dirty = 0;

        let y_index = y as usize;
        for window in 0..2 {
            let win = self.win_n[window];
            let base = y_index * 4;
            self.win_n_history[window][base] = i32::from(win.h.start) + i32::from(win.offset_x);
            self.win_n_history[window][base + 1] = i32::from(win.h.end) + i32::from(win.offset_x);
            self.win_n_history[window][base + 2] = i32::from(win.v.start) + i32::from(win.offset_y);
            self.win_n_history[window][base + 3] = i32::from(win.v.end) + i32::from(win.offset_y);
        }

        for (index, bg) in self.bg.iter_mut().enumerate() {
            bg.scanline_offset[y_index] = ((i32::from(bg.x) - bg.offset_x) & 0x1FF)
                | (((i32::from(bg.y) - bg.offset_y) & 0x1FF) << 12);
            if index >= 2 {
                bg.scanline_affine[y_index * 4] = i32::from(bg.affine.dx);
                bg.scanline_affine[y_index * 4 + 1] = i32::from(bg.affine.dy);
                bg.scanline_affine[y_index * 4 + 2] = bg.affine.sx;
                bg.scanline_affine[y_index * 4 + 3] = bg.affine.sy;
            }
        }

        let old_palette = self.next_palette;
        self.next_palette = y_index + 1;
        if self.next_palette >= GBA_VIDEO_VERTICAL_PIXELS as usize {
            self.next_palette = 0;
        }
        if self.palette_dirty {
            let (src, dst) = (old_palette * 512, self.next_palette * 512);
            let row = self.shadow_palette[src..src + 512].to_vec();
            self.shadow_palette[dst..dst + 512].copy_from_slice(&row);
            if self.palette_dirty_scanlines > 0 {
                self.palette_dirty_scanlines -= 1;
            }
            if self.palette_dirty_scanlines == 0 {
                self.palette_dirty = false;
                self.upload_palette();
            }
        }

        if self.needs_vram_upload(y) {
            self.upload_vram(host);
        }

        if self.oam_dirty {
            self.clean_oam(host);
        }

        if y == 0 {
            self.ctx.disable(glow::SCISSOR_TEST);
            self.ctx.clear_color(0.0, 0.0, 0.0, 0.0);
            self.ctx.clear_depth_f32(1.0);
            self.ctx.clear_stencil(0);
            self.ctx.depth_mask(true);
            self.ctx.stencil_mask(1);
            self.ctx.bind_framebuffer(Some(self.fbo[GBA_GL_FBO_OBJ]));
            self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
            self.ctx
                .clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
            for background in &self.bg {
                self.ctx.bind_framebuffer(Some(background.fbo));
                self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
                self.ctx.clear(glow::COLOR_BUFFER_BIT);
            }
            let sprite_cycles = if dispcnt_hblank_interval_free(self.dispcnt) {
                OBJ_HBLANK_FREE_LENGTH
            } else {
                OBJ_LENGTH
            };
            self.sprite_cycles.fill(sprite_cycles);
        }

        if dispcnt_mode(self.dispcnt) != 0 {
            if self.bg[2].enabled_at_y <= y {
                self.bg[2].affine.sx += i32::from(self.bg[2].affine.dmx);
                self.bg[2].affine.sy += i32::from(self.bg[2].affine.dmy);
            }
            if self.bg[3].enabled_at_y <= y {
                self.bg[3].affine.sx += i32::from(self.bg[3].affine.dmx);
                self.bg[3].affine.sy += i32::from(self.bg[3].affine.dmy);
            }
        }
    }

    /// `GBAVideoGLRendererFinishFrame`.
    pub fn finish_frame(&mut self) {
        self.draw_scanlines(GBA_VIDEO_VERTICAL_PIXELS - 1);
        self.finalize_layers();
        self.ctx.disable(glow::SCISSOR_TEST);
        self.ctx.bind_vertex_array(None);
        self.first_affine = -1;
        self.first_y = -1;
        self.last_y = -1;
        for background in &mut self.bg {
            if background.enabled_at_y < i32::MAX {
                background.enabled_at_y = 0;
            }
        }
        self.bg[2].affine.sx = self.bg[2].refx;
        self.bg[2].affine.sy = self.bg[2].refy;
        self.bg[3].affine.sx = self.bg[3].refx;
        self.bg[3].affine.sy = self.bg[3].refy;
    }

    /// `GBAVideoGLRendererGetPixels`, returning tightly packed RGBA rows.
    pub fn get_pixels(&mut self) -> Result<&[u8], GlError> {
        let width = GBA_VIDEO_HORIZONTAL_PIXELS * self.scale;
        let height = GBA_VIDEO_VERTICAL_PIXELS * self.scale;
        self.temporary_buffer
            .resize((width * height * 4) as usize, 0);
        self.ctx.finish();
        self.ctx.bind_framebuffer(Some(self.fbo[GBA_GL_FBO_OUTPUT]));
        self.ctx.pixel_store_i32(
            glow::PACK_ROW_LENGTH,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
        );
        self.ctx.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
        self.ctx.read_pixels(
            crate::backend::Rectangle {
                x: 0,
                y: 0,
                width,
                height,
            },
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            &mut self.temporary_buffer,
        );
        self.ctx.bind_framebuffer(None);
        if let Some(code) = self.ctx.error() {
            return Err(GlError {
                context: "GBA get_pixels".to_owned(),
                details: format!("GL error 0x{code:04X}"),
            });
        }
        Ok(&self.temporary_buffer)
    }

    /// `GBAVideoGLRendererPutPixels` (unimplemented in the original).
    pub fn put_pixels(&mut self, _stride: usize, _pixels: &[u8]) {}

    /// `GBAVideoGLRendererSetScale`.
    pub fn set_scale(&mut self, scale: i32) {
        if scale == self.scale {
            return;
        }
        self.temporary_buffer.clear();
        self.scale = scale;
        self.init_framebuffers();
        self.palette_dirty = true;
    }

    /// Current output scale.
    #[must_use]
    pub fn scale(&self) -> i32 {
        self.scale
    }

    /// The texture holding the final composited frame.
    ///
    /// The renderer normally hands its output to a GL presenter directly (`gl-sdl.c`); this
    /// accessor is that seam. The texture is `RGB8`, `output_dimensions()` wide/high, and its
    /// first texel row is the top scanline (the same orientation [`Self::get_pixels`] reads).
    #[must_use]
    pub fn output_texture(&self) -> glow::Texture {
        self.output_tex
    }

    /// Size of [`Self::output_texture`] in pixels.
    #[must_use]
    pub fn output_dimensions(&self) -> (i32, i32) {
        let scale = if self.scale > 0 { self.scale } else { 1 };
        (
            GBA_VIDEO_HORIZONTAL_PIXELS * scale,
            GBA_VIDEO_VERTICAL_PIXELS * scale,
        )
    }

    /// The GLES flag selected from `glGetString(GL_VERSION)`.
    #[must_use]
    pub fn is_es(&self) -> bool {
        self.is_es
    }

    /// The context info used to select shader headers.
    #[must_use]
    pub fn info(&self) -> &GlInfo {
        &self.info
    }

    /// `d.disableBG`.
    pub fn set_disable_bg(&mut self, index: usize, disable: bool) {
        if let Some(slot) = self.disable_bg.get_mut(index) {
            *slot = disable;
        }
    }

    /// `d.disableOBJ`.
    pub fn set_disable_obj(&mut self, disable: bool) {
        self.disable_obj = disable;
    }

    /// `GBAVideoGLRendererUpdateDISPCNT`.
    fn update_dispcnt(&mut self) {
        for index in 0..4 {
            let active = dispcnt_bg_enable(self.dispcnt, index);
            self.enable_bg(index, active);
        }
    }

    fn enable_bg(&mut self, index: usize, active: bool) {
        let was_active = self.bg[index].enabled_at_y;
        if !active {
            self.bg[index].enabled_at_y = i32::MAX;
        } else if was_active == i32::MAX && active {
            if self.last_y < 0 {
                self.bg[index].enabled_at_y = 0;
            } else if dispcnt_mode(self.dispcnt) > 2 {
                self.bg[index].enabled_at_y = self.last_y + 2;
            } else {
                self.bg[index].enabled_at_y = self.last_y + 3;
            }
        }
    }

    /// `_cleanRegister`.
    fn clean_register(&mut self, address: u32, value: u16) {
        match address {
            reg::DISPCNT => {
                self.dispcnt = value;
                self.update_dispcnt();
            }
            reg::BG0CNT => write_bgcnt(&mut self.bg[0], value),
            reg::BG1CNT => write_bgcnt(&mut self.bg[1], value),
            reg::BG2CNT => write_bgcnt(&mut self.bg[2], value),
            reg::BG3CNT => write_bgcnt(&mut self.bg[3], value),
            reg::BLDCNT => self.write_bldcnt(value),
            reg::BLDALPHA => {
                self.blda = value & 0x1F;
                if self.blda > 0x10 {
                    self.blda = 0x10;
                }
                self.bldb = (value >> 8) & 0x1F;
                if self.bldb > 0x10 {
                    self.bldb = 0x10;
                }
            }
            reg::BLDY => self.bldy = value,
            reg::WININ => {
                self.win_n[0].control = value as u8;
                self.win_n[1].control = (value >> 8) as u8;
            }
            reg::WINOUT => {
                self.winout = value as u8;
                self.objwin = (value >> 8) as u8;
            }
            reg::MOSAIC => self.mosaic = value,
            _ => {}
        }
    }

    fn write_bldcnt(&mut self, value: u16) {
        for (index, background) in self.bg.iter_mut().enumerate() {
            background.target1 = bldcnt_target1_bg(value, index);
            background.target2 = bldcnt_target2_bg(value, index);
        }
        self.blend_effect = (value >> 6) & 3;
        self.target1_obj = bldcnt_bit(value, 4);
        self.target1_bd = bldcnt_bit(value, 5);
        self.target2_obj = bldcnt_bit(value, 12);
        self.target2_bd = bldcnt_bit(value, 13);
    }

    fn clean_oam<H: Host + ?Sized>(&mut self, host: &H) {
        let oam = host.oam();
        self.oam_max = clean_oam(oam, &mut self.sprites, 0);
        for (index, matrix) in self.oam_matrices.iter_mut().enumerate() {
            let base = index * 16;
            *matrix = [
                oam.get(base + 3).copied().unwrap_or(0) as i16,
                oam.get(base + 7).copied().unwrap_or(0) as i16,
                oam.get(base + 11).copied().unwrap_or(0) as i16,
                oam.get(base + 15).copied().unwrap_or(0) as i16,
            ];
        }
        self.oam_dirty = false;
    }

    fn upload_palette(&self) {
        self.ctx.active_texture(glow::TEXTURE0);
        self.ctx.bind_texture(Some(self.palette_tex));
        self.ctx.tex_image_2d_u16(
            512,
            GBA_VIDEO_VERTICAL_PIXELS,
            TexFormat {
                internal: glow::RGB as i32,
                format: glow::RGB,
                ty: glow::UNSIGNED_SHORT_5_6_5,
            },
            Some(&self.shadow_palette),
        );
    }

    fn upload_vram<H: Host + ?Sized>(&mut self, host: &H) {
        let vram = host.vram();
        self.ctx.bind_texture(Some(self.vram_tex));
        let mut first: i32 = -1;
        for i in 0..25 {
            if self.vram_dirty & (1 << i) == 0 {
                if first >= 0 {
                    let offset = 4096 * first as usize;
                    let count = 4096 * (i - first) as usize;
                    if let Some(slice) = vram.get(offset..offset + count) {
                        self.ctx.tex_sub_image_2d(
                            crate::backend::Rectangle {
                                x: 0,
                                y: 8 * first,
                                width: 256,
                                height: 8 * (i - first),
                            },
                            glow::RED_INTEGER,
                            glow::UNSIGNED_SHORT,
                            slice,
                        );
                    }
                    first = -1;
                }
            } else if first < 0 {
                first = i;
            }
        }
        if first >= 0 {
            let offset = 4096 * first as usize;
            let count = 4096 * (25 - first) as usize;
            // A write past VRAM sets bit 24, which `_needsVramUpload` only happens to test on
            // `y == 0`; clamp the upload to the 192-row texture so a stray address cannot turn
            // into `GL_INVALID_VALUE`.
            let rows = (8 * (25 - first)).min(192 - 8 * first).max(0);
            if rows > 0
                && let Some(slice) = vram.get(offset..(offset + count).min(vram.len()))
                && !slice.is_empty()
            {
                self.ctx.tex_sub_image_2d(
                    crate::backend::Rectangle {
                        x: 0,
                        y: 8 * first,
                        width: 256,
                        height: rows,
                    },
                    glow::RED_INTEGER,
                    glow::UNSIGNED_SHORT,
                    slice,
                );
            }
        }
        self.vram_dirty = 0;
    }

    fn needs_vram_upload(&self, y: i32) -> bool {
        if self.vram_dirty == 0 {
            return false;
        }
        if y == 0 {
            return true;
        }
        if dispcnt_obj_enable(self.dispcnt) && self.vram_dirty & 0xFF0000 != 0 {
            return true;
        }
        match dispcnt_mode(self.dispcnt) {
            0 => {
                self.dirty_mode0(&self.bg[0], y)
                    || self.dirty_mode0(&self.bg[1], y)
                    || self.dirty_mode0(&self.bg[2], y)
                    || self.dirty_mode0(&self.bg[3], y)
            }
            1 => {
                self.dirty_mode0(&self.bg[0], y)
                    || self.dirty_mode0(&self.bg[1], y)
                    || self.dirty_mode2(&self.bg[2], y)
            }
            2 => self.dirty_mode2(&self.bg[2], y) || self.dirty_mode2(&self.bg[3], y),
            3 => self.dirty_mode3(&self.bg[2], y),
            4 | 5 => self.dirty_mode45(&self.bg[2], y),
            _ => false,
        }
    }

    fn dirty_mode0(&self, background: &Background, y: i32) -> bool {
        if y < background.enabled_at_y {
            return false;
        }
        let screen_base = background.screen_base >> 11;
        let screen_mask = (7u32 << screen_base) & 0xFFFF;
        if self.vram_dirty & screen_mask != 0 {
            return true;
        }
        let char_base = background.char_base >> 11;
        let char_mask = (0xFFFFu32 << char_base) & 0xFFFF;
        self.vram_dirty & char_mask != 0
    }

    fn dirty_mode2(&self, background: &Background, y: i32) -> bool {
        if y < background.enabled_at_y {
            return false;
        }
        let screen_base = background.screen_base >> 11;
        let screen_mask = (0xFu32 << screen_base) & 0xFFFF;
        if self.vram_dirty & screen_mask != 0 {
            return true;
        }
        let char_base = background.char_base >> 11;
        let char_mask = (0x3FFFu32 << char_base) & 0xFFFF;
        self.vram_dirty & char_mask != 0
    }

    fn dirty_mode3(&self, background: &Background, y: i32) -> bool {
        if y < background.enabled_at_y {
            return false;
        }
        self.vram_dirty & 0xFFFFF != 0
    }

    fn dirty_mode45(&self, background: &Background, y: i32) -> bool {
        if y < background.enabled_at_y {
            return false;
        }
        let start = if dispcnt_frame_select(self.dispcnt) {
            5
        } else {
            0
        };
        let mask = 0x3FFu32 << start;
        self.vram_dirty & mask != 0
    }

    fn draw_scanlines(&mut self, y: i32) {
        if self.first_y < 0 || y < self.first_y {
            // `_drawScanlines` is only called with an open range in the C code; keeping the
            // guard avoids negative scissors if a frontend misuses the API.
            self.ctx.bind_vertex_array(None);
            return;
        }
        self.ctx.enable(glow::SCISSOR_TEST);
        self.ctx.viewport(0, 0, 1, GBA_VIDEO_VERTICAL_PIXELS);
        let height = y - self.first_y + 1;
        self.ctx.scissor(0, self.first_y, 1, height);
        self.ctx
            .bind_framebuffer(Some(self.fbo[GBA_GL_FBO_BACKDROP]));
        self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
        self.ctx.clear_buffer_i32(
            glow::COLOR,
            0,
            &[
                32,
                i32::from(self.target1_bd)
                    | (i32::from(self.target2_bd) * 2)
                    | (i32::from(self.blend_effect) * 4),
                i32::from(self.blda),
                0,
            ],
        );
        for (index, background) in self.bg.iter().enumerate() {
            self.ctx
                .scissor((index + 1) as i32, self.first_y, 1, height);
            self.ctx.clear_buffer_i32(
                glow::COLOR,
                0,
                &[
                    background.priority as i32,
                    i32::from(background.target1)
                        | (i32::from(background.target2) << 1)
                        | (i32::from(self.blend_effect) << 2),
                    i32::from(self.blda),
                    0,
                ],
            );
        }

        if self.palette_dirty {
            self.upload_palette();
        }

        self.draw_window(y);

        if dispcnt_obj_enable(self.dispcnt) && !self.disable_obj {
            self.ctx.stencil_op(glow::KEEP, glow::KEEP, glow::REPLACE);
            self.ctx.depth_func(glow::LESS);
            for index in 0..self.oam_max {
                let sprite = self.sprites[index];
                if (y < i32::from(sprite.y)
                    && (i32::from(sprite.end_y) - 256 < 0
                        || self.first_y >= i32::from(sprite.end_y) - 256))
                    || self.first_y >= i32::from(sprite.end_y)
                {
                    continue;
                }
                self.draw_sprite(sprite.obj, y, i32::from(sprite.y));
                let mut start_y = i32::from(sprite.y);
                let mut end_y = i32::from(sprite.end_y);
                if end_y >= 256 {
                    start_y -= 256;
                    end_y -= 256;
                }
                if start_y < self.first_y {
                    start_y = self.first_y;
                }
                if end_y > y {
                    end_y = y;
                }
                for j in start_y..=end_y {
                    if let Some(cycles) = self.sprite_cycles.get_mut(j as usize) {
                        *cycles -= i32::from(sprite.cycles);
                    }
                }
            }
            self.ctx.disable(glow::DEPTH_TEST);
            self.ctx.disable(glow::STENCIL_TEST);
        }

        if self.bg[0].enabled_at_y <= y && dispcnt_mode(self.dispcnt) < 2 {
            self.draw_background_mode0(0, y);
        }
        if self.bg[1].enabled_at_y <= y && dispcnt_mode(self.dispcnt) < 2 {
            self.draw_background_mode0(1, y);
        }
        if self.bg[2].enabled_at_y <= y {
            match dispcnt_mode(self.dispcnt) {
                0 => self.draw_background_mode0(2, y),
                1 | 2 => self.draw_background_mode2(2, y),
                3 => self.draw_background_mode3(2, y),
                4 => self.draw_background_mode4(2, y),
                5 => self.draw_background_mode5(2, y),
                _ => {}
            }
        }
        if self.bg[3].enabled_at_y <= y {
            match dispcnt_mode(self.dispcnt) {
                0 => self.draw_background_mode0(3, y),
                2 => self.draw_background_mode2(3, y),
                _ => {}
            }
        }
    }

    fn draw_window(&self, y: i32) {
        let shader = &self.window_shader;
        self.ctx.bind_framebuffer(Some(self.fbo[GBA_GL_FBO_WINDOW]));
        self.ctx.viewport(
            0,
            0,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            GBA_VIDEO_VERTICAL_PIXELS * self.scale,
        );
        self.ctx.scissor(
            0,
            self.first_y * self.scale,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            self.scale * (y - self.first_y + 1),
        );
        self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
        match self.dispcnt & 0xE000 {
            0x0000 => self.ctx.clear_buffer_i32(
                glow::COLOR,
                0,
                &[
                    i32::from((self.dispcnt >> 8) & 0x1F) | 0x20,
                    i32::from(self.bldb),
                    i32::from(self.bldy),
                    0,
                ],
            ),
            0x8000 => self.ctx.clear_buffer_i32(
                glow::COLOR,
                0,
                &[
                    i32::from(self.winout),
                    i32::from(self.bldb),
                    i32::from(self.bldy),
                    0,
                ],
            ),
            _ => {
                self.ctx.use_program(Some(shader.program));
                self.ctx.bind_vertex_array(Some(shader.vao));
                self.ctx.uniform_2_i32(
                    shader.uniforms[VS_LOC].as_ref(),
                    y - self.first_y + 1,
                    self.first_y,
                );
                self.ctx.uniform_2_i32(
                    shader.uniforms[VS_MAXPOS].as_ref(),
                    GBA_VIDEO_HORIZONTAL_PIXELS,
                    GBA_VIDEO_VERTICAL_PIXELS,
                );
                self.ctx.uniform_1_i32(
                    shader.uniforms[WIN_DISPCNT].as_ref(),
                    i32::from(self.dispcnt >> 8),
                );
                self.ctx.uniform_2_i32(
                    shader.uniforms[WIN_BLEND].as_ref(),
                    i32::from(self.bldb),
                    i32::from(self.bldy),
                );
                self.ctx.uniform_3_i32(
                    shader.uniforms[WIN_FLAGS].as_ref(),
                    i32::from(self.win_n[0].control),
                    i32::from(self.win_n[1].control),
                    i32::from(self.winout),
                );
                self.ctx.uniform_4_i32_slice(
                    shader.uniforms[WIN_WIN0].as_ref(),
                    &self.win_n_history[0],
                );
                self.ctx.uniform_4_i32_slice(
                    shader.uniforms[WIN_WIN1].as_ref(),
                    &self.win_n_history[1],
                );
                self.ctx.uniform_1_i32(
                    shader.uniforms[WIN_DISABLE_INTERP].as_ref(),
                    i32::from(self.scale < 2),
                );
                self.detect_circle(y, 0);
                self.detect_circle(y, 1);
                self.ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
            }
        }
    }

    fn detect_circle(&self, y: i32, window: usize) {
        let mut last_start;
        let mut last_end;
        let mut start_x = 0;
        let mut end_x = 0;
        let mut first_y = -1;
        let mut center_x = -1.0f32;
        let mut center_y = -1.0f32;
        let mut radius = 0.0f32;
        let mut invalid = false;

        for i in self.first_y..=y {
            last_start = start_x;
            last_end = end_x;
            start_x = self.win_n_history[window][i as usize * 4];
            end_x = self.win_n_history[window][i as usize * 4 + 1];
            let start_y = self.win_n_history[window][i as usize * 4 + 2];
            let end_y = self.win_n_history[window][i as usize * 4 + 3];

            if start_x == end_x || i < start_y || i >= end_y {
                if first_y >= 0 {
                    center_y = (first_y + i) as f32 / 2.0;
                    first_y = -1;
                }
                continue;
            }
            if last_end - last_start <= 0 {
                continue;
            }
            if start_x >= GBA_VIDEO_HORIZONTAL_PIXELS {
                invalid = true;
                break;
            }
            let start_diff = last_start - start_x;
            let end_diff = end_x - last_end;
            if !(-1..=1).contains(&(start_diff - end_diff)) {
                invalid = true;
                break;
            }
            if start_x < last_start {
                center_x = (start_x + end_x) as f32 / 2.0;
                if radius > 0.0 {
                    invalid = true;
                    break;
                }
            } else if start_x > last_start && radius <= 0.0 {
                radius = (last_end - last_start) as f32 / 2.0;
            }
            if first_y < 0 && i > start_y && i - 1 < end_y {
                first_y = i - 1;
            }
        }

        if radius <= 0.0 || center_x < 0.0 || center_y < 0.0 {
            invalid = true;
        }

        for i in self.first_y..=y {
            if invalid {
                break;
            }
            let start_x = self.win_n_history[window][i as usize * 4];
            let end_x = self.win_n_history[window][i as usize * 4 + 1];
            let start_y = self.win_n_history[window][i as usize * 4 + 2];
            let end_y = self.win_n_history[window][i as usize * 4 + 3];

            let x_active = start_x < end_x;
            let y_active = i >= start_y && i < end_y;

            if x_active && y_active {
                if center_y - i as f32 > radius {
                    invalid = true;
                    break;
                }
                if i as f32 - center_y > radius {
                    invalid = true;
                    break;
                }
                let cosine = (i as f32 - center_y).abs();
                let mut sine = (radius * radius - cosine * cosine).sqrt();
                if (center_x - sine - start_x as f32).abs() <= 1.0
                    && (center_x + sine - end_x as f32).abs() <= 1.0
                {
                    continue;
                }
                if radius >= cosine + 1.0 {
                    sine = (radius * radius - (cosine + 1.0) * (cosine + 1.0)).sqrt();
                    if (center_x - sine - start_x as f32).abs() <= 1.0
                        && (center_x + sine - end_x as f32).abs() <= 1.0
                    {
                        continue;
                    }
                }
                invalid = true;
            } else if center_y - (i as f32) < radius && (i as f32) - center_y < radius {
                invalid = true;
            }
        }

        let slot = WIN_CIRCLE0 + window;
        if invalid {
            self.ctx
                .uniform_3_f32(self.window_shader.uniforms[slot].as_ref(), 0.0, 0.0, 0.0);
        } else {
            self.ctx.uniform_3_f32(
                self.window_shader.uniforms[slot].as_ref(),
                center_x,
                center_y,
                radius - 0.499,
            );
        }
    }

    fn draw_sprite(&self, sprite: Obj, y: i32, sprite_y: i32) {
        let size_index = (obj_shape(sprite.a) * 4 + obj_size(sprite.b)) as usize;
        let width = GBA_VIDEO_OBJ_SIZES[size_index][0];
        let height = GBA_VIDEO_OBJ_SIZES[size_index][1];
        let mut x = ((u32::from(obj_x(sprite.b)) << 23) as i32) >> 23;
        x += i32::from(self.obj_offset_x);

        if dispcnt_mode(self.dispcnt) >= 3 && obj_tile(sprite.c) < 512 {
            return;
        }

        let align =
            u32::from(obj_256_color(sprite.a) && !dispcnt_obj_character_mapping(self.dispcnt));
        let mut char_base = (BASE_TILE >> 1) + (obj_tile(sprite.c) & !align) * 0x10;
        let mut tile = 0u32;
        if !dispcnt_obj_character_mapping(self.dispcnt) {
            if obj_256_color(sprite.a) {
                tile = (char_base >> 5) & 0xF;
            } else {
                tile = (char_base >> 4) & 0x1F;
            }
            char_base &= !0x1FF;
        }
        let stride = if dispcnt_obj_character_mapping(self.dispcnt) {
            width >> 3
        } else {
            0x20 >> u32::from(obj_256_color(sprite.a))
        };

        let mut total_width = width;
        let mut total_height = height;
        if obj_transformed(sprite.a) && obj_double_size(sprite.a) > 0 {
            total_width <<= 1;
            total_height <<= 1;
        }

        let mut sprite_y = sprite_y + i32::from(self.obj_offset_y);
        if sprite_y + total_height >= 256 {
            sprite_y -= 256;
        }

        if x + total_width <= 0 || x >= GBA_VIDEO_HORIZONTAL_PIXELS {
            return;
        }

        let shader = &self.obj_shader[usize::from(obj_256_color(sprite.a))];
        self.ctx.bind_framebuffer(Some(self.fbo[GBA_GL_FBO_OBJ]));
        self.ctx.viewport(
            x * self.scale,
            sprite_y * self.scale,
            total_width * self.scale,
            total_height * self.scale,
        );
        self.ctx.scissor(
            x * self.scale,
            self.first_y * self.scale,
            total_width * self.scale,
            (y - self.first_y + 1) * self.scale,
        );
        self.ctx.use_program(Some(shader.program));
        self.ctx.bind_vertex_array(Some(shader.vao));
        self.ctx.active_texture(glow::TEXTURE0);
        self.ctx.bind_texture(Some(self.vram_tex));
        self.ctx.active_texture(glow::TEXTURE1);
        self.ctx.bind_texture(Some(self.palette_tex));
        self.ctx
            .uniform_2_i32(shader.uniforms[VS_LOC].as_ref(), total_height, 0);
        self.ctx.uniform_2_i32(
            shader.uniforms[VS_MAXPOS].as_ref(),
            total_width,
            total_height,
        );
        self.ctx
            .uniform_1_i32(shader.uniforms[OBJ_VRAM].as_ref(), 0);
        self.ctx
            .uniform_1_i32(shader.uniforms[OBJ_PALETTE].as_ref(), 1);
        self.ctx
            .uniform_1_i32(shader.uniforms[OBJ_CHARBASE].as_ref(), char_base as i32);
        self.ctx
            .uniform_1_i32(shader.uniforms[OBJ_TILE].as_ref(), tile as i32);
        self.ctx
            .uniform_1_i32(shader.uniforms[OBJ_STRIDE].as_ref(), stride);
        self.ctx.uniform_1_i32(
            shader.uniforms[OBJ_LOCALPALETTE].as_ref(),
            obj_palette(sprite.c) as i32,
        );
        let inflags = [
            i32::from(obj_priority(sprite.c)),
            i32::from(self.target1_obj || obj_mode(sprite.a) == 1)
                | (i32::from(self.target2_obj) * 2)
                | (i32::from(self.blend_effect) * 4),
            i32::from(self.blda),
            i32::from(obj_mode(sprite.a) == 1),
        ];
        self.ctx
            .uniform_4_i32(shader.uniforms[OBJ_INFLAGS].as_ref(), inflags);
        self.ctx
            .uniform_1_i32_slice(shader.uniforms[OBJ_CYCLES].as_ref(), &self.sprite_cycles);
        let matrix = if obj_transformed(sprite.a) {
            let index = obj_mat_index(sprite.b) as usize;
            let mat = self.oam_matrices[index];
            [
                f32::from(mat[0]) / 256.0,
                f32::from(mat[2]) / 256.0,
                f32::from(mat[1]) / 256.0,
                f32::from(mat[3]) / 256.0,
            ]
        } else {
            let flip_x = if obj_hflip(sprite.b) { -1.0 } else { 1.0 };
            let flip_y = if obj_vflip(sprite.b) { -1.0 } else { 1.0 };
            [flip_x, 0.0, 0.0, flip_y]
        };
        self.ctx
            .uniform_matrix_2_f32(shader.uniforms[OBJ_TRANSFORM].as_ref(), &matrix);
        self.ctx.uniform_4_i32(
            shader.uniforms[OBJ_DIMS].as_ref(),
            [width, height, total_width, total_height],
        );
        if obj_mode(sprite.a) == 2 {
            self.ctx.disable(glow::STENCIL_TEST);
            self.ctx.disable(glow::DEPTH_TEST);
            self.ctx.depth_mask(false);
            self.ctx.stencil_mask(0);
            let window = i32::from(self.objwin & 0x3F);
            self.ctx.uniform_3_i32(
                shader.uniforms[OBJ_OBJWIN].as_ref(),
                window,
                i32::from(self.bldb),
                i32::from(self.bldy),
            );
            self.ctx
                .draw_buffers(&[glow::NONE, glow::NONE, glow::COLOR_ATTACHMENT2]);
        } else {
            self.ctx.enable(glow::STENCIL_TEST);
            self.ctx.enable(glow::DEPTH_TEST);
            self.ctx.depth_mask(true);
            self.ctx.stencil_mask(1);
            self.ctx.stencil_func(glow::ALWAYS, 1, 1);
            self.ctx
                .uniform_3_i32(shader.uniforms[OBJ_OBJWIN].as_ref(), 0, 0, 0);
            self.ctx
                .draw_buffers(&[glow::COLOR_ATTACHMENT0, glow::COLOR_ATTACHMENT1]);
        }
        if obj_mosaic(sprite.a) && obj_mode(sprite.a) != 2 {
            let mut mosaic_h = i32::from(mosaic_obj_h(self.mosaic)) + 1;
            if obj_hflip(sprite.b) {
                mosaic_h = -mosaic_h;
            }
            self.ctx.uniform_4_i32(
                shader.uniforms[OBJ_MOSAIC].as_ref(),
                [
                    mosaic_h,
                    i32::from(mosaic_obj_v(self.mosaic)) + 1,
                    x,
                    sprite_y,
                ],
            );
        } else {
            self.ctx
                .uniform_4_i32(shader.uniforms[OBJ_MOSAIC].as_ref(), [0, 0, x, sprite_y]);
        }
        if obj_mode(sprite.a) != 2 || dispcnt_objwin_enable(self.dispcnt) {
            self.ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
        }

        if obj_mode(sprite.a) != 2 {
            let shader = &self.obj_shader[2];
            self.ctx.stencil_func(glow::EQUAL, 1, 1);
            self.ctx.use_program(Some(shader.program));
            self.ctx
                .draw_buffers(&[glow::NONE, glow::COLOR_ATTACHMENT1]);
            self.ctx.bind_vertex_array(Some(shader.vao));
            self.ctx
                .uniform_2_i32(shader.uniforms[VS_LOC].as_ref(), total_height, 0);
            self.ctx.uniform_2_i32(
                shader.uniforms[VS_MAXPOS].as_ref(),
                total_width,
                total_height,
            );
            self.ctx
                .uniform_4_i32(shader.uniforms[OBJ_INFLAGS].as_ref(), inflags);
            self.ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
        }

        self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
    }

    fn prepare_background(&self, background: &Background, shader: &GbaShader) {
        self.ctx.bind_framebuffer(Some(background.fbo));
        self.ctx.viewport(
            0,
            0,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            GBA_VIDEO_VERTICAL_PIXELS * self.scale,
        );
        self.ctx.active_texture(glow::TEXTURE0);
        self.ctx.bind_texture(Some(self.vram_tex));
        self.ctx.active_texture(glow::TEXTURE1);
        self.ctx.bind_texture(Some(self.palette_tex));
        self.ctx.uniform_2_i32(
            shader.uniforms[VS_MAXPOS].as_ref(),
            GBA_VIDEO_HORIZONTAL_PIXELS,
            GBA_VIDEO_VERTICAL_PIXELS,
        );
        self.ctx.uniform_1_i32(shader.uniforms[BG_VRAM].as_ref(), 0);
        self.ctx
            .uniform_1_i32(shader.uniforms[BG_PALETTE].as_ref(), 1);
        if background.mosaic {
            self.ctx.uniform_2_i32(
                shader.uniforms[BG_MOSAIC].as_ref(),
                i32::from(mosaic_bg_h(self.mosaic)) + 1,
                i32::from(mosaic_bg_v(self.mosaic)) + 1,
            );
        } else {
            self.ctx
                .uniform_2_i32(shader.uniforms[BG_MOSAIC].as_ref(), 0, 0);
        }
        self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
    }

    fn prepare_transform(&self, background: &Background, shader: &GbaShader, y: i32) {
        let mut first_y = self.first_y;
        if first_y < background.enabled_at_y {
            first_y = background.enabled_at_y;
        }
        self.ctx.scissor(
            0,
            first_y * self.scale,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            self.scale * (y - first_y + 1),
        );
        self.ctx
            .uniform_2_i32(shader.uniforms[VS_LOC].as_ref(), y - first_y + 1, first_y);
        self.ctx
            .uniform_2_i32(shader.uniforms[BG_RANGE].as_ref(), self.first_affine, y);
        self.ctx.uniform_4_i32_slice(
            shader.uniforms[BG_TRANSFORM].as_ref(),
            &background.scanline_affine,
        );
        self.prepare_background(background, shader);
    }

    fn draw_background_mode0(&self, index: usize, y: i32) {
        let background = &self.bg[index];
        let shader = &self.bg_shader[usize::from(background.multipalette)];
        let mut first_y = self.first_y;
        if first_y < background.enabled_at_y {
            first_y = background.enabled_at_y;
        }
        self.ctx.use_program(Some(shader.program));
        self.ctx.bind_vertex_array(Some(shader.vao));
        self.prepare_background(background, shader);
        self.ctx.uniform_1_i32(
            shader.uniforms[BG_SCREENBASE].as_ref(),
            background.screen_base as i32,
        );
        self.ctx.uniform_1_i32(
            shader.uniforms[BG_CHARBASE].as_ref(),
            background.char_base as i32,
        );
        self.ctx
            .uniform_1_i32(shader.uniforms[BG_SIZE].as_ref(), background.size as i32);
        self.ctx.uniform_1_i32_slice(
            shader.uniforms[BG_OFFSET].as_ref(),
            &background.scanline_offset,
        );
        self.ctx.scissor(
            0,
            first_y * self.scale,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            (y - first_y + 1) * self.scale,
        );
        self.ctx
            .uniform_2_i32(shader.uniforms[VS_LOC].as_ref(), y - first_y + 1, first_y);
        self.ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
        self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
    }

    fn draw_background_mode2(&mut self, index: usize, y: i32) {
        let overflow = self.bg[index].overflow;
        let shader = &self.bg_shader[if overflow { 2 } else { 3 }];
        let background = &self.bg[index];
        self.ctx.use_program(Some(shader.program));
        self.ctx.bind_vertex_array(Some(shader.vao));
        self.prepare_transform(background, shader, y);
        self.ctx.uniform_1_i32(
            shader.uniforms[BG_SCREENBASE].as_ref(),
            background.screen_base as i32,
        );
        let mut first_y = self.first_y;
        if first_y < background.enabled_at_y {
            first_y = background.enabled_at_y;
        }
        self.ctx.uniform_2_i32(
            shader.uniforms[BG_OLDCHARBASE].as_ref(),
            background.old_char_base as i32,
            first_y,
        );
        self.ctx.uniform_1_i32(
            shader.uniforms[BG_CHARBASE].as_ref(),
            background.char_base as i32,
        );
        self.ctx
            .uniform_1_i32(shader.uniforms[BG_SIZE].as_ref(), background.size as i32);
        self.ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
        self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
        self.bg[index].old_char_base = self.bg[index].char_base;
    }

    fn draw_background_mode3(&self, index: usize, y: i32) {
        let shader = &self.bg_shader[5];
        let background = &self.bg[index];
        self.ctx.bind_framebuffer(Some(background.fbo));
        self.ctx.viewport(
            0,
            0,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            GBA_VIDEO_VERTICAL_PIXELS * self.scale,
        );
        self.ctx.use_program(Some(shader.program));
        self.ctx.bind_vertex_array(Some(shader.vao));
        self.prepare_transform(background, shader, y);
        self.ctx
            .uniform_1_i32(shader.uniforms[BG_CHARBASE].as_ref(), 0);
        self.ctx.uniform_2_i32(
            shader.uniforms[BG_SIZE].as_ref(),
            GBA_VIDEO_HORIZONTAL_PIXELS,
            GBA_VIDEO_VERTICAL_PIXELS,
        );
        self.ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
        self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
    }

    fn draw_background_mode4(&self, index: usize, y: i32) {
        let shader = &self.bg_shader[4];
        let background = &self.bg[index];
        self.ctx.bind_framebuffer(Some(background.fbo));
        self.ctx.viewport(
            0,
            0,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            GBA_VIDEO_VERTICAL_PIXELS * self.scale,
        );
        self.ctx.use_program(Some(shader.program));
        self.ctx.bind_vertex_array(Some(shader.vao));
        self.prepare_transform(background, shader, y);
        self.ctx.uniform_1_i32(
            shader.uniforms[BG_CHARBASE].as_ref(),
            if dispcnt_frame_select(self.dispcnt) {
                0xA000
            } else {
                0
            },
        );
        self.ctx.uniform_2_i32(
            shader.uniforms[BG_SIZE].as_ref(),
            GBA_VIDEO_HORIZONTAL_PIXELS,
            GBA_VIDEO_VERTICAL_PIXELS,
        );
        self.ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
        self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
    }

    fn draw_background_mode5(&self, index: usize, y: i32) {
        let shader = &self.bg_shader[5];
        let background = &self.bg[index];
        self.ctx.bind_framebuffer(Some(background.fbo));
        self.ctx.viewport(
            0,
            0,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            GBA_VIDEO_VERTICAL_PIXELS * self.scale,
        );
        self.ctx.use_program(Some(shader.program));
        self.ctx.bind_vertex_array(Some(shader.vao));
        self.prepare_transform(background, shader, y);
        self.ctx.uniform_1_i32(
            shader.uniforms[BG_CHARBASE].as_ref(),
            if dispcnt_frame_select(self.dispcnt) {
                0x5000
            } else {
                0
            },
        );
        self.ctx
            .uniform_2_i32(shader.uniforms[BG_SIZE].as_ref(), 160, 128);
        self.ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
        self.ctx.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
    }

    fn finalize_layers(&self) {
        let shader = &self.finalize_shader;
        self.ctx.bind_framebuffer(Some(self.fbo[GBA_GL_FBO_OUTPUT]));
        if self.output_tex_dirty {
            self.init_framebuffer_texture(self.output_tex, glow::RGB, glow::COLOR_ATTACHMENT0);
        }
        self.ctx.viewport(
            0,
            0,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            GBA_VIDEO_VERTICAL_PIXELS * self.scale,
        );
        self.ctx.scissor(
            0,
            0,
            GBA_VIDEO_HORIZONTAL_PIXELS * self.scale,
            GBA_VIDEO_VERTICAL_PIXELS * self.scale,
        );
        if dispcnt_forced_blank(self.dispcnt) {
            self.ctx.clear_color(1.0, 1.0, 1.0, 1.0);
            self.ctx.clear(glow::COLOR_BUFFER_BIT);
        } else {
            self.ctx.use_program(Some(shader.program));
            self.ctx.bind_vertex_array(Some(shader.vao));
            self.ctx.active_texture(glow::TEXTURE0);
            self.ctx.bind_texture(Some(self.layers[GBA_GL_TEX_WINDOW]));
            self.ctx.active_texture(glow::TEXTURE1);
            self.ctx
                .bind_texture(Some(self.layers[GBA_GL_TEX_OBJ_COLOR]));
            self.ctx.active_texture(glow::TEXTURE2);
            self.ctx
                .bind_texture(Some(self.layers[GBA_GL_TEX_OBJ_FLAGS]));
            self.ctx.active_texture(glow::TEXTURE3);
            self.ctx.bind_texture(Some(self.bg[0].tex));
            self.ctx.active_texture(glow::TEXTURE4);
            self.ctx.bind_texture(Some(self.bg[1].tex));
            self.ctx.active_texture(glow::TEXTURE5);
            self.ctx.bind_texture(Some(self.bg[2].tex));
            self.ctx.active_texture(glow::TEXTURE6);
            self.ctx.bind_texture(Some(self.bg[3].tex));
            self.ctx.active_texture(glow::TEXTURE7);
            self.ctx.bind_texture(Some(self.palette_tex));
            self.ctx.active_texture(glow::TEXTURE8);
            self.ctx
                .bind_texture(Some(self.layers[GBA_GL_TEX_BACKDROP]));

            self.ctx.uniform_2_i32(
                shader.uniforms[VS_LOC].as_ref(),
                GBA_VIDEO_VERTICAL_PIXELS,
                0,
            );
            self.ctx.uniform_2_i32(
                shader.uniforms[VS_MAXPOS].as_ref(),
                GBA_VIDEO_HORIZONTAL_PIXELS,
                GBA_VIDEO_VERTICAL_PIXELS,
            );
            self.ctx
                .uniform_1_i32(shader.uniforms[FINALIZE_SCALE].as_ref(), self.scale);
            self.ctx
                .uniform_1_i32_slice(shader.uniforms[FINALIZE_LAYERS].as_ref(), &[3, 4, 5, 6, 1]);
            self.ctx
                .uniform_1_i32(shader.uniforms[FINALIZE_FLAGS].as_ref(), 2);
            self.ctx
                .uniform_1_i32(shader.uniforms[FINALIZE_WINDOW].as_ref(), 0);
            self.ctx
                .uniform_1_i32(shader.uniforms[FINALIZE_PALETTE].as_ref(), 7);
            self.ctx
                .uniform_1_i32(shader.uniforms[FINALIZE_BACKDROP].as_ref(), 8);
            self.ctx.draw_arrays(glow::TRIANGLE_FAN, 0, 4);
        }
        self.ctx.bind_framebuffer(None);
    }

    fn init_framebuffers(&mut self) {
        self.ctx.bind_framebuffer(Some(self.fbo[GBA_GL_FBO_OBJ]));
        self.init_framebuffer_texture(
            self.layers[GBA_GL_TEX_OBJ_COLOR],
            glow::RGBA,
            glow::COLOR_ATTACHMENT0,
        );
        self.init_framebuffer_texture_ex(
            self.layers[GBA_GL_TEX_OBJ_FLAGS],
            glow::RGBA8I as i32,
            glow::RGBA_INTEGER,
            glow::BYTE,
            glow::COLOR_ATTACHMENT1,
        );
        self.init_framebuffer_texture_ex(
            self.layers[GBA_GL_TEX_WINDOW],
            glow::RGBA8I as i32,
            glow::RGBA_INTEGER,
            glow::BYTE,
            glow::COLOR_ATTACHMENT2,
        );
        self.init_framebuffer_texture_ex(
            self.layers[GBA_GL_TEX_OBJ_DEPTH],
            glow::DEPTH24_STENCIL8 as i32,
            glow::DEPTH_STENCIL,
            glow::UNSIGNED_INT_24_8,
            glow::DEPTH_STENCIL_ATTACHMENT,
        );

        self.ctx
            .bind_framebuffer(Some(self.fbo[GBA_GL_FBO_BACKDROP]));
        self.init_framebuffer_texture_ex_scaled(
            self.layers[GBA_GL_TEX_BACKDROP],
            glow::RGBA8I as i32,
            glow::RGBA_INTEGER,
            glow::BYTE,
            glow::COLOR_ATTACHMENT0,
            0,
        );

        self.ctx.bind_framebuffer(Some(self.fbo[GBA_GL_FBO_WINDOW]));
        self.ctx
            .framebuffer_texture_2d(glow::COLOR_ATTACHMENT0, self.layers[GBA_GL_TEX_WINDOW]);

        self.ctx.bind_framebuffer(Some(self.fbo[GBA_GL_FBO_OUTPUT]));
        self.init_framebuffer_texture(self.output_tex, glow::RGB, glow::COLOR_ATTACHMENT0);
        self.output_tex_dirty = false;

        for index in 0..4 {
            let background = &self.bg[index];
            self.ctx.bind_framebuffer(Some(background.fbo));
            self.init_framebuffer_texture(background.tex, glow::RGBA, glow::COLOR_ATTACHMENT0);
        }
        self.ctx.bind_framebuffer(None);
    }

    fn init_framebuffer_texture(&self, tex: glow::Texture, format: u32, attachment: u32) {
        self.init_framebuffer_texture_ex_scaled(
            tex,
            format as i32,
            format,
            glow::UNSIGNED_BYTE,
            attachment,
            self.scale,
        );
    }

    fn init_framebuffer_texture_ex(
        &self,
        tex: glow::Texture,
        internal: i32,
        format: u32,
        ty: u32,
        attachment: u32,
    ) {
        self.init_framebuffer_texture_ex_scaled(tex, internal, format, ty, attachment, self.scale);
    }

    fn init_framebuffer_texture_ex_scaled(
        &self,
        tex: glow::Texture,
        internal: i32,
        format: u32,
        ty: u32,
        attachment: u32,
        scale: i32,
    ) {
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
        let width = if scale > 0 {
            GBA_VIDEO_HORIZONTAL_PIXELS * scale
        } else {
            8
        };
        let height = GBA_VIDEO_VERTICAL_PIXELS * if scale > 0 { scale } else { 1 };
        self.ctx.tex_image_2d(
            width,
            height,
            TexFormat {
                internal,
                format,
                ty,
            },
            None,
        );
        self.ctx.framebuffer_texture_2d(attachment, tex);
    }
}

impl Drop for Renderer<'_> {
    fn drop(&mut self) {
        self.deinit();
    }
}

fn shadow_palette_entry(value: u16) -> u16 {
    let r = u32::from(value & 0x1F);
    let mut g = (u32::from(value >> 5) & 0x1F) << 1;
    g |= g >> 5;
    let b = u32::from(value >> 10) & 0x1F;
    ((r << 11) | (g << 5) | b) as u16
}

fn clean_oam(oam: &[u16], sprites: &mut [Sprite; 128], offset_y: i32) -> usize {
    let mut oam_max = 0;
    for i in 0..128 {
        let base = i * 4;
        let obj = Obj {
            a: oam.get(base).copied().unwrap_or(0),
            b: oam.get(base + 1).copied().unwrap_or(0),
            c: oam.get(base + 2).copied().unwrap_or(0),
            d: oam.get(base + 3).copied().unwrap_or(0),
        };
        if !obj_transformed(obj.a) && obj_disabled(obj.a) {
            continue;
        }
        let size_index = (obj_shape(obj.a) * 4 + obj_size(obj.b)) as usize;
        let mut width = GBA_VIDEO_OBJ_SIZES[size_index][0];
        let mut height = GBA_VIDEO_OBJ_SIZES[size_index][1];
        let x = ((u32::from(obj_x(obj.b)) << 23) as i32) >> 23;
        let cycles = if obj_transformed(obj.a) {
            height <<= obj_double_size(obj.a);
            width <<= obj_double_size(obj.a);
            let mut cycles = 8 + width * 2;
            if x < 0 {
                cycles += x;
            }
            cycles
        } else {
            let mut cycles = width - 2;
            if x < 0 {
                if x + width < 0 {
                    continue;
                }
                cycles += x >> 1;
            }
            cycles
        };
        let attr_y = obj_y(obj.a) as i32;
        if attr_y >= GBA_VIDEO_VERTICAL_PIXELS && attr_y + height < 228 {
            continue;
        }
        let attr_x = obj_x(obj.b) as i32;
        if attr_x >= GBA_VIDEO_HORIZONTAL_PIXELS && attr_x + width < 512 {
            continue;
        }
        let mut y = attr_y + offset_y;
        if y + height > 256 {
            y -= 256;
        }
        sprites[oam_max] = Sprite {
            obj,
            y: y as i16,
            end_y: (y + height) as i16,
            cycles: cycles as i16,
        };
        oam_max += 1;
    }
    oam_max
}

fn compile_gba_shader(
    ctx: &Ctx<'_>,
    info: &GlInfo,
    vbo: glow::Buffer,
    sources: &[String],
    uniforms: &[(&str, usize)],
) -> Result<GbaShader, GlError> {
    let body = sources.concat();
    let header = info.renderer_header();
    let program = ctx.compile_program(
        header,
        header,
        shaders::RENDERER_VERTEX,
        &body,
        "GBA shader",
    )?;
    let mut locations = [None; GBA_GL_UNIFORM_MAX];
    for (name, slot) in uniforms {
        if *slot < GBA_GL_UNIFORM_MAX {
            locations[*slot] = ctx.get_uniform_location(program, name);
        }
    }
    let vao = ctx.gen_vertex_array("GBA shader vertex array")?;
    ctx.bind_vertex_array(Some(vao));
    ctx.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
    if let Some(location) = ctx.get_attrib_location(program, "position") {
        ctx.enable_vertex_attrib_array(location);
        ctx.vertex_attrib_pointer_f32(location, 2, glow::INT, false, 0, 0);
    }
    Ok(GbaShader {
        program,
        vao,
        uniforms: locations,
    })
}

fn write_bgcnt(background: &mut Background, value: u16) {
    background.priority = u32::from(value & 3);
    background.old_char_base = background.char_base;
    background.char_base = u32::from((value >> 2) & 3) << 13;
    background.mosaic = value & 0x40 != 0;
    background.multipalette = value & 0x80 != 0;
    background.screen_base = u32::from((value >> 8) & 0x1F) << 10;
    background.overflow = value & 0x2000 != 0;
    background.size = u32::from((value >> 14) & 3);
}

fn write_bgx_lo(background: &mut Background, value: u16) {
    background.refx = (background.refx & -0x1_0000) | i32::from(value);
    background.affine.sx = background.refx;
}

fn write_bgx_hi(background: &mut Background, value: u16) {
    background.refx = (background.refx & 0xFFFF) | (i32::from(value) << 16);
    background.refx = (background.refx << 4) >> 4;
    background.affine.sx = background.refx;
}

fn write_bgy_lo(background: &mut Background, value: u16) {
    background.refy = (background.refy & -0x1_0000) | i32::from(value);
    background.affine.sy = background.refy;
}

fn write_bgy_hi(background: &mut Background, value: u16) {
    background.refy = (background.refy & 0xFFFF) | (i32::from(value) << 16);
    background.refy = (background.refy << 4) >> 4;
    background.affine.sy = background.refy;
}

fn bldcnt_bit(value: u16, bit: u32) -> bool {
    value & (1 << bit) != 0
}

fn bldcnt_target1_bg(value: u16, index: usize) -> bool {
    bldcnt_bit(value, index as u32)
}

fn bldcnt_target2_bg(value: u16, index: usize) -> bool {
    bldcnt_bit(value, 8 + index as u32)
}

fn dispcnt_mode(value: u16) -> u8 {
    (value & 7) as u8
}

fn dispcnt_frame_select(value: u16) -> bool {
    value & 0x10 != 0
}

fn dispcnt_hblank_interval_free(value: u16) -> bool {
    value & 0x20 != 0
}

fn dispcnt_obj_character_mapping(value: u16) -> bool {
    value & 0x40 != 0
}

fn dispcnt_forced_blank(value: u16) -> bool {
    value & 0x80 != 0
}

fn dispcnt_bg_enable(value: u16, index: usize) -> bool {
    value & (0x100 << index) != 0
}

fn dispcnt_obj_enable(value: u16) -> bool {
    value & 0x1000 != 0
}

fn dispcnt_objwin_enable(value: u16) -> bool {
    value & 0x8000 != 0
}

fn mosaic_bg_h(value: u16) -> u16 {
    value & 0xF
}

fn mosaic_bg_v(value: u16) -> u16 {
    (value >> 4) & 0xF
}

fn mosaic_obj_h(value: u16) -> u16 {
    (value >> 8) & 0xF
}

fn mosaic_obj_v(value: u16) -> u16 {
    (value >> 12) & 0xF
}

fn obj_y(value: u16) -> u16 {
    value & 0xFF
}

fn obj_transformed(value: u16) -> bool {
    value & 0x100 != 0
}

fn obj_disabled(value: u16) -> bool {
    value & 0x200 != 0
}

fn obj_double_size(value: u16) -> i32 {
    i32::from((value >> 9) & 1)
}

fn obj_mode(value: u16) -> u16 {
    (value >> 10) & 3
}

fn obj_mosaic(value: u16) -> bool {
    value & 0x1000 != 0
}

fn obj_256_color(value: u16) -> bool {
    value & 0x2000 != 0
}

fn obj_shape(value: u16) -> u16 {
    (value >> 14) & 3
}

fn obj_x(value: u16) -> u16 {
    value & 0x1FF
}

fn obj_mat_index(value: u16) -> u16 {
    (value >> 9) & 0x1F
}

fn obj_hflip(value: u16) -> bool {
    value & 0x1000 != 0
}

fn obj_vflip(value: u16) -> bool {
    value & 0x2000 != 0
}

fn obj_size(value: u16) -> u16 {
    (value >> 14) & 3
}

fn obj_tile(value: u16) -> u32 {
    u32::from(value & 0x3FF)
}

fn obj_priority(value: u16) -> u16 {
    (value >> 10) & 3
}

fn obj_palette(value: u16) -> u16 {
    (value >> 12) & 0xF
}

pub mod reg {
    //! Register addresses from `mgba/internal/gba/io.h`.

    pub const DISPCNT: u32 = 0x000;
    pub const BG0CNT: u32 = 0x008;
    pub const BG1CNT: u32 = 0x00A;
    pub const BG2CNT: u32 = 0x00C;
    pub const BG3CNT: u32 = 0x00E;
    pub const BG0HOFS: u32 = 0x010;
    pub const BG0VOFS: u32 = 0x012;
    pub const BG1HOFS: u32 = 0x014;
    pub const BG1VOFS: u32 = 0x016;
    pub const BG2HOFS: u32 = 0x018;
    pub const BG2VOFS: u32 = 0x01A;
    pub const BG3HOFS: u32 = 0x01C;
    pub const BG3VOFS: u32 = 0x01E;
    pub const BG2PA: u32 = 0x020;
    pub const BG2PB: u32 = 0x022;
    pub const BG2PC: u32 = 0x024;
    pub const BG2PD: u32 = 0x026;
    pub const BG2X_LO: u32 = 0x028;
    pub const BG2X_HI: u32 = 0x02A;
    pub const BG2Y_LO: u32 = 0x02C;
    pub const BG2Y_HI: u32 = 0x02E;
    pub const BG3PA: u32 = 0x030;
    pub const BG3PB: u32 = 0x032;
    pub const BG3PC: u32 = 0x034;
    pub const BG3PD: u32 = 0x036;
    pub const BG3X_LO: u32 = 0x038;
    pub const BG3X_HI: u32 = 0x03A;
    pub const BG3Y_LO: u32 = 0x03C;
    pub const BG3Y_HI: u32 = 0x03E;
    pub const WIN0H: u32 = 0x040;
    pub const WIN1H: u32 = 0x042;
    pub const WIN0V: u32 = 0x044;
    pub const WIN1V: u32 = 0x046;
    pub const WININ: u32 = 0x048;
    pub const WINOUT: u32 = 0x04A;
    pub const MOSAIC: u32 = 0x04C;
    pub const BLDCNT: u32 = 0x050;
    pub const BLDALPHA: u32 = 0x052;
    pub const BLDY: u32 = 0x054;
}
