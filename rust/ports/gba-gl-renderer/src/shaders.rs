//! GLSL sources, ported from `src/gba/renderers/gl.c` and `src/platform/opengl/gles2.c`.
//!
//! The shader text is kept in the same pieces the C renderer concatenates: headers, reusable
//! functions (`renderTile`, `interpolate`, `fetchTile`), and the per-mode fragment programs.
//! Only whitespace and the token joining of adjacent C string literals differ.

/// `PALETTE_ENTRY` from the C renderer.
pub const PALETTE_ENTRY: &str = "#define PALETTE_ENTRY(x) \
(vec3((ivec3(0x1F, 0x3E0, 0x7C00) & (x)) >> ivec3(0, 5, 10)) / 31.)\n";

/// `_gl3Header` from `src/gba/renderers/gl.c`.
pub const GL3_HEADER: &str = "#version 330 core\n\
#define OUT(n) layout(location = n)\n\
#define PALETTE_ENTRY(x) (vec3((ivec3(0x1F, 0x3E0, 0x7C00) & (x)) >> ivec3(0, 5, 10)) / 31.)\n\
precision highp float;\n";

/// `_gles3Header` from `src/gba/renderers/gl.c`.
pub const GLES3_HEADER: &str = "#version 300 es\n\
#define OUT(n) layout(location = n)\n\
#define PALETTE_ENTRY(x) (vec3((ivec3(0x1F, 0x3E0, 0x7C00) & (x)) >> ivec3(0, 5, 10)) / 31.)\n\
precision highp float;\n\
precision highp int;\n\
precision highp sampler2D;\n\
precision highp isampler2D;\n";

/// `_gles2Header` from `src/platform/opengl/gles2.c`.
pub const GLES2_HEADER: &str = "#version 100\nprecision mediump float;\n";
/// `_gl2Header` from `src/platform/opengl/gles2.c`.
pub const GL2_HEADER: &str = "#version 120\n";
/// `_gl32VHeader` from `src/platform/opengl/gles2.c`.
pub const GL32_VERTEX_HEADER: &str =
    "#version 150 core\n#define attribute in\n#define varying out\n";
/// `_gl32FHeader` from `src/platform/opengl/gles2.c`.
pub const GL32_FRAGMENT_HEADER: &str = "#version 150 core\n\
#define varying in\n\
#define texture2D texture\n\
out vec4 compat_FragColor;\n\
#define gl_FragColor compat_FragColor\n";

/// `_vertexShader` from `src/gba/renderers/gl.c`.
pub const RENDERER_VERTEX: &str = "\
in vec2 position;
uniform ivec2 loc;
uniform ivec2 maxPos;
out vec2 texCoord;

void main() {
\tvec2 local = vec2(position.x, float(position.y * float(loc.x) + float(loc.y)) / float(maxPos.y));
\tgl_Position = vec4((local * 2. - 1.) * vec2(sign(maxPos)), 0., 1.);
\ttexCoord = local * vec2(abs(maxPos));
}
";

/// `MOSAIC` from `src/gba/renderers/gl.c`.
pub const MOSAIC: &str = "\
#define MOSAIC(LHS, RHS) (((int(LHS) * mosaicTable[RHS]) >> 12) * RHS)
const int mosaicTable[17] = int[17](0, 4096, 2048, 1366, 1024, 820, 683, 586, 512, 456, 410, 373, 342, 316, 293, 274, 256);
";

/// `_renderTile16`.
pub const RENDER_TILE16: &str = "\
#ifndef VRAM_MASK
#define VRAM_MASK
#endif
int renderTile(int tile, int paletteId, ivec2 localCoord) {
\tint address = charBase + tile * 16 + (localCoord.x >> 2) + (localCoord.y << 1);
\tint halfrow = texelFetch(vram, ivec2(address & 255, (address >> 8) VRAM_MASK), 0).r;
\tint entry = (halfrow >> (4 * (localCoord.x & 3))) & 15;
\tif (entry == 0) {
\t\tdiscard;
\t}
\treturn paletteId * 16 + entry;
}
int mask(int tile) {
\treturn tile & 31;
}
";

/// `_renderTile256`.
pub const RENDER_TILE256: &str = "\
#ifndef VRAM_MASK
#define VRAM_MASK
#endif
int renderTile(int tile, int paletteId, ivec2 localCoord) {
\tint address = charBase + tile * 32 + (localCoord.x >> 1) + (localCoord.y << 2);
\tint halfrow = texelFetch(vram, ivec2(address & 255, (address >> 8) VRAM_MASK), 0).r;
\tint entry = (halfrow >> (8 * (localCoord.x & 1))) & 255;
\tif (entry == 0) {
\t\tdiscard;
\t}
\treturn entry;
}
int mask(int tile) {
\treturn tile & 15;
}
";

/// `_renderMode0`.
#[must_use]
pub fn render_mode0() -> String {
    format!(
        "{MOSAIC}\
in vec2 texCoord;
uniform isampler2D vram;
uniform sampler2D palette;
uniform int screenBase;
uniform int charBase;
uniform int size;
uniform int offset[160];
uniform ivec2 mosaic;
OUT(0) out vec4 color;

int renderTile(int tile, int paletteId, ivec2 localCoord);

void main() {{
\tivec2 coord = ivec2(texCoord);
\tif (mosaic.x > 1) {{
\t\tcoord.x = MOSAIC(coord.x, mosaic.x);
\t}}
\tif (mosaic.y > 1) {{
\t\tcoord.y = MOSAIC(coord.y, mosaic.y);
\t}}
\tcoord += (ivec2(0x1FF, 0x1FF000) & offset[int(texCoord.y)]) >> ivec2(0, 12);
\tivec2 wrap = ivec2(255, 255);
\tint doty = 0;
\tif ((size & 1) == 1) {{
\t\twrap.x = 511;
\t\t++doty;
\t}}
\tif ((size & 2) == 2) {{
\t\twrap.y = 511;
\t\t++doty;
\t}}
\tcoord &= wrap;
\twrap = coord & 256;
\tcoord &= 255;
\tcoord.y += wrap.x + wrap.y * doty;
\tint mapAddress = screenBase + (coord.x >> 3) + (coord.y >> 3) * 32;
\tint map = texelFetch(vram, ivec2(mapAddress & 255, mapAddress >> 8), 0).r;
\tif ((map & 1024) == 1024) {{
\t\tcoord.x ^= 7;
\t}}
\tif ((map & 2048) == 2048) {{
\t\tcoord.y ^= 7;
\t}}
\tint tile = map & 1023;
\tint paletteEntry = renderTile(tile, (map >> 12) & 15, coord & 7);
\tcolor = texelFetch(palette, ivec2(paletteEntry, int(texCoord.y)), 0);
}}
"
    )
}

/// `_interpolate`.
pub const INTERPOLATE: &str = "\
vec2 interpolate(ivec2 arr[4], float x) {
\tfloat x1m = 1. - x;
\treturn x1m * x1m * x1m * vec2(arr[0]) + 3. * x1m * x1m * x   * vec2(arr[1]) + 3. * x1m * x   * x   * vec2(arr[2]) +      x   * x   * x   * vec2(arr[3]);
}

void loadAffine(int y, out ivec2 mat[4], out ivec2 aff[4]) {
\tint start = max(range.x, y - 3);
\tmat[0] = transform[start + 0].xy;
\taff[0] = transform[start + 0].zw;
\tmat[1] = transform[start + 1].xy;
\taff[1] = transform[start + 1].zw;
\tmat[2] = transform[start + 2].xy;
\taff[2] = transform[start + 2].zw;
\tmat[3] = transform[start + 3].xy;
\taff[3] = transform[start + 3].zw;
}

ivec2 affineInterpolate() {
\tivec2 mat[4];
\tivec2 offset[4];
\tvec2 incoord = texCoord;
\tif (mosaic.x > 1) {
\t\tincoord.x = float(MOSAIC(incoord.x, mosaic.x));
\t}
\tif (mosaic.y > 1) {
\t\tincoord.y = float(MOSAIC(incoord.y, mosaic.y));
\t}
\tloadAffine(int(incoord.y), mat, offset);
\tfloat y = fract(incoord.y);
\tfloat start = 2. / 3.;
\tif (int(incoord.y) - range.x < 4) {
\t\ty = incoord.y - float(range.x);
\t\tstart -= 1.;
\t}
\tfloat lin = start + y / 3.;
\tvec2 mixedTransform = interpolate(mat, lin);
\tvec2 mixedOffset = interpolate(offset, lin);
\treturn ivec2(mixedTransform * incoord.x + mixedOffset);
}
";

/// `_fetchTileOverflow`.
pub const FETCH_TILE_OVERFLOW: &str = "\
int fetchTile(ivec2 coord) {
\tint sizeAdjusted = (0x8000 << size) - 1;
\tcoord &= sizeAdjusted;
\treturn renderTile(coord);
}
";

/// `_fetchTileNoOverflow`.
pub const FETCH_TILE_NO_OVERFLOW: &str = "\
int fetchTile(ivec2 coord) {
\tint sizeAdjusted = (0x8000 << size) - 1;
\tivec2 outerCoord = coord & ~sizeAdjusted;
\tif ((outerCoord.x | outerCoord.y) != 0) {
\t\tdiscard;
\t}
\treturn renderTile(coord);
}
";

/// `_renderMode2`.
#[must_use]
pub fn render_mode2() -> String {
    format!(
        "{MOSAIC}\
in vec2 texCoord;
uniform isampler2D vram;
uniform sampler2D palette;
uniform int screenBase;
uniform ivec2 oldCharBase;
uniform int charBase;
uniform int size;
uniform ivec4 transform[160];
uniform ivec2 range;
uniform ivec2 mosaic;
OUT(0) out vec4 color;

int fetchTile(ivec2 coord);
ivec2 affineInterpolate();

int renderTile(ivec2 coord) {{
\tint map = (coord.x >> 11) + (((coord.y >> 7) & 0x7F0) << size);
\tint mapAddress = screenBase + (map >> 1);
\tint twomaps = texelFetch(vram, ivec2(mapAddress & 255, mapAddress >> 8), 0).r;
\tint tile = (twomaps >> (8 * (map & 1))) & 255;
\tint newCharBase = charBase;
\tif (newCharBase != oldCharBase.x) {{
\t\tint y = int(texCoord.y);
\t\tif (y == oldCharBase.y && transform[y - 1].w >> 11 == coord.y >> 11) {{
\t\t\tnewCharBase = oldCharBase.x;
\t\t}}
\t}}
\tint address = newCharBase + tile * 32 + ((coord.x >> 9) & 3) + ((coord.y >> 6) & 0x1C);
\tint halfrow = texelFetch(vram, ivec2(address & 255, address >> 8), 0).r;
\tint entry = (halfrow >> (8 * ((coord.x >> 8) & 1))) & 255;
\tif (entry == 0) {{
\t\tdiscard;
\t}}
\treturn entry;
}}

void main() {{
\tint paletteEntry = fetchTile(affineInterpolate());
\tcolor = texelFetch(palette, ivec2(paletteEntry, int(texCoord.y)), 0);
}}
"
    )
}

/// `_renderMode35`.
#[must_use]
pub fn render_mode35() -> String {
    format!(
        "{MOSAIC}\
in vec2 texCoord;
uniform isampler2D vram;
uniform int charBase;
uniform ivec2 size;
uniform ivec4 transform[160];
uniform ivec2 range;
uniform ivec2 mosaic;
OUT(0) out vec4 color;

ivec2 affineInterpolate();

void main() {{
\tivec2 coord = affineInterpolate();
\tif (coord.x < 0 || coord.x >= (size.x << 8)) {{
\t\tdiscard;
\t}}
\tif (coord.y < 0 || coord.y >= (size.y << 8)) {{
\t\tdiscard;
\t}}
\tint address = charBase + (coord.x >> 8) + (coord.y >> 8) * size.x;
\tint entry = texelFetch(vram, ivec2(address & 255, address >> 8), 0).r;
\tcolor = vec4(float(entry & 0x1F) / 31., float((entry >> 5) & 0x1F) / 31., float((entry >> 10) & 0x1F) / 31., 1.);
}}
"
    )
}

/// `_renderMode4`.
#[must_use]
pub fn render_mode4() -> String {
    format!(
        "{MOSAIC}\
in vec2 texCoord;
uniform isampler2D vram;
uniform sampler2D palette;
uniform int charBase;
uniform ivec2 size;
uniform ivec4 transform[160];
uniform ivec2 range;
uniform ivec2 mosaic;
OUT(0) out vec4 color;

ivec2 affineInterpolate();

void main() {{
\tivec2 coord = affineInterpolate();
\tif (coord.x < 0 || coord.x >= (size.x << 8)) {{
\t\tdiscard;
\t}}
\tif (coord.y < 0 || coord.y >= (size.y << 8)) {{
\t\tdiscard;
\t}}
\tint address = charBase + (coord.x >> 8) + (coord.y >> 8) * size.x;
\tint twoEntries = texelFetch(vram, ivec2((address >> 1) & 255, address >> 9), 0).r;
\tint entry = (twoEntries >> (8 * (address & 1))) & 255;
\tif (entry == 0) {{
\t\tdiscard;
\t}}
\tcolor = texelFetch(palette, ivec2(entry, int(texCoord.y)), 0);
}}
"
    )
}

/// `_renderObj`.
#[must_use]
pub fn render_obj() -> String {
    format!(
        "{MOSAIC}\
in vec2 texCoord;
uniform isampler2D vram;
uniform sampler2D palette;
uniform int charBase;
uniform int tile;
uniform int stride;
uniform int localPalette;
uniform ivec4 inflags;
uniform mat2x2 transform;
uniform ivec4 dims;
uniform ivec3 objwin;
uniform ivec4 mosaic;
uniform int cyclesRemaining[160];
OUT(0) out vec4 color;
OUT(1) out ivec4 flags;
OUT(2) out ivec4 window;

int renderTile(int tile, int paletteId, ivec2 localCoord);
int mask(int);
#define VRAM_MASK & 191

void main() {{
\tvec2 incoord = texCoord;
\tif (mosaic.x > 1) {{
\t\tint x = int(incoord.x);
\t\tx = MOSAIC(mosaic.z + x, mosaic.x) - mosaic.z;
\t\tincoord.x = float(clamp(x, 0, dims.z - 1));
\t}} else if (mosaic.x < -1) {{
\t\tint x = dims.z - int(incoord.x) - 1;
\t\tx = dims.z - MOSAIC(mosaic.z + x, -mosaic.x) + mosaic.z - 1;
\t\tincoord.x = float(clamp(x, 0, dims.z - 1));
\t}}
\tif (cyclesRemaining[int(incoord.y) + mosaic.w] <= 0) {{
\t\tdiscard;
\t}}
\tif (mosaic.y > 1) {{
\t\tint y = int(incoord.y);
\t\ty = MOSAIC(mosaic.w + y, mosaic.y) - mosaic.w;
\t\tincoord.y = float(clamp(y, 0, dims.w - 1));
\t}}
\tivec2 coord = ivec2(transform * (incoord - vec2(dims.zw) / 2.) + vec2(dims.xy) / 2.);
\tif ((coord & ~(dims.xy - 1)) != ivec2(0, 0)) {{
\t\tdiscard;
\t}}
\tint paletteEntry = renderTile(mask((coord.x >> 3) + tile) + (coord.y >> 3) * stride, localPalette, coord & 7);
\tcolor = texelFetch(palette, ivec2(paletteEntry + 256, int(texCoord.y) + mosaic.w), 0);
\tflags = inflags;
\tgl_FragDepth = float(flags.x) / 16.;
\twindow = ivec4(objwin, 0);
}}
"
    )
}

/// `_renderObjPriority`.
pub const RENDER_OBJ_PRIORITY: &str = "\
in vec2 texCoord;
uniform ivec4 inflags;
OUT(0) out vec4 color;
OUT(1) out ivec4 flags;

void main() {
\tflags = inflags;
\tgl_FragDepth = float(flags.x) / 16.;
\tcolor = vec4(0., 0., 0., 0.);
}
";

/// `_renderWindow`.
pub const RENDER_WINDOW: &str = "\
in vec2 texCoord;
uniform int dispcnt;
uniform ivec2 blend;
uniform ivec3 flags;
uniform ivec4 win0[160];
uniform ivec4 win1[160];
uniform vec3 circle0;
uniform vec3 circle1;
uniform bool disableInterp;
OUT(0) out ivec4 window;

bool crop(vec4 windowParams) {
\tbvec4 compare = lessThan(texCoord.xxyy, windowParams);
\tcompare = equal(compare, bvec4(true, false, true, false));
\tif (any(compare)) {
\t\tvec2 h = windowParams.xy;
\t\tvec2 v = windowParams.zw;
\t\tif (v.x > v.y) {
\t\t\tif (compare.z && compare.w) {
\t\t\t\treturn false;
\t\t\t}
\t\t} else if (compare.z || compare.w) {
\t\t\treturn false;
\t\t}
\t\tif (h.x > h.y) {
\t\t\tif (compare.x && compare.y) {
\t\t\t\treturn false;
\t\t\t}
\t\t} else if (compare.x || compare.y) {
\t\t\treturn false;
\t\t}
\t}
\treturn true;
}

vec4 interpolate(vec4 top, vec4 bottom) {
\tif (disableInterp || distance(top, bottom) > 40.) {
\t\treturn top;
\t}
\treturn vec4(mix(bottom.xy, top.xy, fract(texCoord.y)), top.zw);
}

bool test(vec3 circle, vec4 top, vec4 bottom) {
\tif (circle.z > 0.) {
\t\treturn distance(circle.xy, texCoord.xy) <= circle.z;
\t}
\treturn crop(interpolate(top, bottom));
}

void main() {
\tivec4 windowFlags = ivec4(flags.z, blend, 0);
\tint top = int(texCoord.y);
\tint bottom = max(top - 1, 0);
\tif ((dispcnt & 0x20) != 0 && test(circle0, vec4(win0[top]), vec4(win0[bottom]))) {
\t\twindowFlags.x = flags.x;
\t} else if ((dispcnt & 0x40) != 0 && test(circle1, vec4(win1[top]), vec4(win1[bottom]))) {
\t\twindowFlags.x = flags.y;
\t}
\twindow = windowFlags;
}
";

/// `_finalize`.
pub const FINALIZE: &str = "\
in vec2 texCoord;
uniform int scale;
uniform sampler2D layers[5];
uniform isampler2D objFlags;
uniform isampler2D window;
uniform sampler2D palette;
uniform isampler2D backdropFlags;
out vec4 color;

void composite(vec4 pixel, ivec4 flags, inout vec4 topPixel, inout ivec4 topFlags, inout vec4 bottomPixel, inout ivec4 bottomFlags) {
\tif (flags.x >= topFlags.x) {
\t\tif (flags.x >= bottomFlags.x) {
\t\t\treturn;
\t\t}
\t\tbottomFlags = flags;
\t\tbottomPixel = pixel;
\t} else {
\t\tbottomFlags = topFlags;
\t\ttopFlags = flags;
\t\tbottomPixel = topPixel;
\t\ttopPixel = pixel;
\t}
}

void main() {
\tvec4 topPixel = texelFetch(palette, ivec2(0, texCoord.y), 0);
\tvec4 bottomPixel = topPixel;
\tivec4 topFlags = ivec4(texelFetch(backdropFlags, ivec2(0, texCoord.y), 0));
\tivec4 bottomFlags = topFlags;
\tivec2 coord = ivec2(texCoord * float(scale));
\tivec4 windowFlags = texelFetch(window, coord, 0);
\tint layerWindow = windowFlags.x;
\tif ((layerWindow & 16) != 0) {
\t\tvec4 pix = texelFetch(layers[4], coord, 0);
\t\tif (pix.a != 0.) {
\t\t\tivec4 inflags = ivec4(texelFetch(objFlags, coord, 0));
\t\t\tcomposite(pix, inflags, topPixel, topFlags, bottomPixel, bottomFlags);
\t\t}
\t}
\tif ((layerWindow & 1) != 0) {
\t\tvec4 pix = texelFetch(layers[0], coord, 0);
\t\tif (pix.a != 0.) {
\t\t\tivec4 inflags = ivec4(texelFetch(backdropFlags, ivec2(1, texCoord.y), 0));
\t\t\tcomposite(pix, inflags, topPixel, topFlags, bottomPixel, bottomFlags);
\t\t}
\t}
\tif ((layerWindow & 2) != 0) {
\t\tvec4 pix = texelFetch(layers[1], coord, 0);
\t\tif (pix.a != 0.) {
\t\t\tivec4 inflags = ivec4(texelFetch(backdropFlags, ivec2(2, texCoord.y), 0));
\t\t\tcomposite(pix, inflags, topPixel, topFlags, bottomPixel, bottomFlags);
\t\t}
\t}
\tif ((layerWindow & 4) != 0) {
\t\tvec4 pix = texelFetch(layers[2], coord, 0);
\t\tif (pix.a != 0.) {
\t\t\tivec4 inflags = ivec4(texelFetch(backdropFlags, ivec2(3, texCoord.y), 0));
\t\t\tcomposite(pix, inflags, topPixel, topFlags, bottomPixel, bottomFlags);
\t\t}
\t}
\tif ((layerWindow & 8) != 0) {
\t\tvec4 pix = texelFetch(layers[3], coord, 0);
\t\tif (pix.a != 0.) {
\t\t\tivec4 inflags = ivec4(texelFetch(backdropFlags, ivec2(4, texCoord.y), 0));
\t\t\tcomposite(pix, inflags, topPixel, topFlags, bottomPixel, bottomFlags);
\t\t}
\t}
\tif ((layerWindow & 32) == 0) {
\t\ttopFlags.y &= ~1;
\t}
\tif (((topFlags.y & 13) == 5 || topFlags.w > 0) && (bottomFlags.y & 2) == 2) {
\t\ttopPixel.rgb *= float(topFlags.z) / 16.;
\t\ttopPixel.rgb += bottomPixel.rgb * float(windowFlags.y) / 16.;
\t} else if (topFlags.w == 0) {
\t\tif ((topFlags.y & 13) == 9) {
\t\t\ttopPixel.rgb += (1. - topPixel.rgb) * float(windowFlags.z) / 16.;
\t\t} else if ((topFlags.y & 13) == 13) {
\t\t\ttopPixel.rgb -= topPixel.rgb * float(windowFlags.z) / 16.;
\t\t}
\t}
\tcolor = topPixel;
}
";

/// `_vertexShader` from `src/platform/opengl/gles2.c`.
pub const OVERLAY_VERTEX: &str = "\
attribute vec4 position;
varying vec2 texCoord;

void main() {
\tgl_Position = position;
\ttexCoord = (position.st + vec2(1.0, -1.0)) * vec2(0.5, -0.5);
}
";

/// `_nullVertexShader` from `src/platform/opengl/gles2.c`.
pub const NULL_VERTEX: &str = "\
attribute vec4 position;
varying vec2 texCoord;

void main() {
\tgl_Position = position;
\ttexCoord = (position.st + vec2(1.0, 1.0)) * vec2(0.5, 0.5);
}
";

/// `_fragmentShader` (initial pass) from `src/platform/opengl/gles2.c`.
pub const INITIAL_FRAGMENT: &str = "\
varying vec2 texCoord;
uniform sampler2D tex;
uniform float gamma;
uniform vec3 desaturation;
uniform vec3 scale;
uniform vec3 bias;

void main() {
\tvec4 color = texture2D(tex, texCoord);
\tcolor.a = 1.;
\tfloat average = dot(color.rgb, vec3(1.)) / 3.;
\tcolor.rgb = mix(color.rgb, vec3(average), desaturation);
\tcolor.rgb = scale * pow(color.rgb, vec3(gamma, gamma, gamma)) + bias;
\tgl_FragColor = color;
}
";

/// `_nullFragmentShader` from `src/platform/opengl/gles2.c`.
pub const NULL_FRAGMENT: &str = "\
varying vec2 texCoord;
uniform sampler2D tex;

void main() {
\tvec4 color = texture2D(tex, texCoord);
\tcolor.a = 1.;
\tgl_FragColor = color;
}
";

/// `_thruFragmentShader` from `src/platform/opengl/gles2.c`.
pub const THRU_FRAGMENT: &str = "\
varying vec2 texCoord;
uniform sampler2D tex;

void main() {
\tvec4 color = texture2D(tex, texCoord);
\tgl_FragColor = color;
}
";

/// `_interframeFragmentShader` from `src/platform/opengl/gles2.c`.
pub const INTERFRAME_FRAGMENT: &str = "\
varying vec2 texCoord;
uniform sampler2D tex;

void main() {
\tvec4 color = texture2D(tex, texCoord);
\tcolor.a = 0.5;
\tgl_FragColor = color;
}
";
