/* Test oracle for the GBA software renderer port.
 *
 * The five C files under src/gba/renderers are the real implementation. This file supplies the
 * pieces of the machine the renderer only reads: the `struct GBAVideoRenderer` memory pointers
 * (VRAM, palette RAM, OAM), the object size table normally defined in src/gba/video.c, and the
 * cache-set / log / memory helpers. `renderer->d.cache` stays NULL, so the cache hooks are
 * never called; they exist only to satisfy the linker. `mappedMemoryFree` would release the
 * (never allocated) temporary buffer.
 *
 * The wrapper embeds the renderer so a test drives exactly one independent renderer per handle.
 */

#include <mgba/internal/gba/renderers/common.h>
#include <mgba/internal/gba/renderers/video-software.h>
#include <mgba/internal/gba/renderers/cache-set.h>
#include <mgba/core/cache-set.h>
#include <mgba/core/log.h>
#include <mgba-util/memory.h>

#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_VRAM_SIZE 0x18000
#define ORACLE_PIXELS (240 * 160)

int _mLOG_CAT_GBA_VIDEO = 0;

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

const int GBAVideoObjSizes[16][2] = {
	{ 8, 8 },
	{ 16, 16 },
	{ 32, 32 },
	{ 64, 64 },
	{ 16, 8 },
	{ 32, 8 },
	{ 32, 16 },
	{ 64, 32 },
	{ 8, 16 },
	{ 8, 32 },
	{ 16, 32 },
	{ 32, 64 },
	{ 0, 0 },
	{ 0, 0 },
	{ 0, 0 },
	{ 0, 0 },
};

void GBAVideoCacheWriteVideoRegister(struct mCacheSet* cache, uint32_t address, uint16_t value) {
	(void) cache;
	(void) address;
	(void) value;
}

void mCacheSetWriteVRAM(struct mCacheSet* cache, uint32_t address) {
	(void) cache;
	(void) address;
}

void mCacheSetWritePalette(struct mCacheSet* cache, uint32_t entry, mColor color) {
	(void) cache;
	(void) entry;
	(void) color;
}

void mappedMemoryFree(void* memory, size_t size) {
	(void) size;
	free(memory);
}

struct OracleRenderer {
	struct GBAVideoSoftwareRenderer renderer;
	uint16_t vram[ORACLE_VRAM_SIZE / 2];
	uint16_t palette[512];
	union GBAOAM oam;
	uint32_t pixels[ORACLE_PIXELS];
};

static struct OracleRenderer* _fromHandle(void* handle) {
	return (struct OracleRenderer*) handle;
}

void* oracle_renderer_new(void) {
	struct OracleRenderer* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	GBAVideoSoftwareRendererCreate(&oracle->renderer);
	oracle->renderer.d.vram = oracle->vram;
	oracle->renderer.d.palette = oracle->palette;
	oracle->renderer.d.oam = &oracle->oam;
	oracle->renderer.outputBuffer = oracle->pixels;
	oracle->renderer.outputBufferStride = 240;
	return oracle;
}

void oracle_renderer_free(void* handle) {
	free(handle);
}

void oracle_renderer_init(void* handle) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.init(&oracle->renderer.d);
}

void oracle_renderer_reset(void* handle) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.reset(&oracle->renderer.d);
}

void oracle_renderer_deinit(void* handle) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.deinit(&oracle->renderer.d);
}

uint32_t oracle_renderer_id(void* handle) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	return oracle->renderer.d.rendererId(&oracle->renderer.d);
}

bool oracle_load_state(void* handle, const void* state, size_t size) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	return oracle->renderer.d.loadState(&oracle->renderer.d, state, size);
}

void oracle_save_state(void* handle, void** state, size_t* size) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.saveState(&oracle->renderer.d, state, size);
}

uint16_t oracle_write_register(void* handle, uint32_t address, uint16_t value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	return oracle->renderer.d.writeVideoRegister(&oracle->renderer.d, address, value);
}

void oracle_write_vram(void* handle, uint32_t address) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.writeVRAM(&oracle->renderer.d, address);
}

void oracle_write_palette(void* handle, uint32_t address, uint16_t value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.writePalette(&oracle->renderer.d, address, value);
}

void oracle_write_oam(void* handle, uint32_t oam) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.writeOAM(&oracle->renderer.d, oam);
}

void oracle_draw_scanline(void* handle, int y) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.drawScanline(&oracle->renderer.d, y);
}

void oracle_finish_frame(void* handle) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.finishFrame(&oracle->renderer.d);
}

size_t oracle_pixel_stride(void* handle) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	size_t stride = 0;
	const void* pixels = NULL;
	oracle->renderer.d.getPixels(&oracle->renderer.d, &stride, &pixels);
	return stride;
}

void oracle_get_pixels(void* handle, uint32_t* out) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	size_t stride = 0;
	const void* pixels = NULL;
	oracle->renderer.d.getPixels(&oracle->renderer.d, &stride, &pixels);
	(void) stride;
	memcpy(out, pixels, ORACLE_PIXELS * sizeof(uint32_t));
}

void oracle_get_output_row(void* handle, int y, uint32_t* out) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	memcpy(out, &oracle->pixels[240 * y], 240 * sizeof(uint32_t));
}

void oracle_put_pixels(void* handle, size_t stride, const uint32_t* pixels) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.putPixels(&oracle->renderer.d, stride, pixels);
}

void oracle_set_memory(void* handle, const uint8_t* vram, size_t vram_size, const uint16_t* palette,
                       size_t palette_size, const uint16_t* oam, size_t oam_size) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	memcpy(oracle->vram, vram, vram_size);
	memcpy(oracle->palette, palette, palette_size * sizeof(uint16_t));
	memcpy(oracle->oam.raw, oam, oam_size * sizeof(uint16_t));
}

void oracle_set_vram_byte(void* handle, uint32_t address, uint8_t value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	((uint8_t*) oracle->vram)[address] = value;
}

void oracle_set_palette_word(void* handle, uint32_t index, uint16_t value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->palette[index] = value;
}

void oracle_set_oam_word(void* handle, uint32_t index, uint16_t value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->oam.raw[index] = value;
}

void oracle_set_disable_bg(void* handle, int index, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.disableBG[index] = value;
}

void oracle_set_disable_obj(void* handle, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.disableOBJ = value;
}

void oracle_set_disable_win(void* handle, int index, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.disableWIN[index] = value;
}

void oracle_set_disable_objwin(void* handle, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.disableOBJWIN = value;
}

void oracle_set_highlight_bg(void* handle, int index, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.highlightBG[index] = value;
}

void oracle_set_highlight_obj(void* handle, int index, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.highlightOBJ[index] = value;
}

void oracle_set_highlight_color(void* handle, uint32_t color) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.highlightColor = color;
}

void oracle_set_highlight_amount(void* handle, uint8_t amount) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.highlightAmount = amount;
}
