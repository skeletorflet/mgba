/* Test oracle for the GB software renderer port.
 *
 * `src/gb/renderers/software.c` is the real implementation. This file supplies the pieces of the
 * machine it only reads: the `struct GBVideoRenderer` memory pointers (VRAM, OAM and the four SGB
 * RAMs), the `mCacheSet` forwarding hook (left NULL, so it is never called) and the
 * `mappedMemoryFree` used by `finishFrame` for a buffer that is never allocated. The wrapper
 * embeds the renderer so each handle is one independent renderer.
 */

#include <mgba/internal/gb/renderers/software.h>
#include <mgba/internal/gb/io.h>
#include <mgba/core/cache-set.h>
#include <mgba-util/memory.h>

#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_STRIDE 256
#define ORACLE_WIDTH 256
#define ORACLE_HEIGHT 224
#define ORACLE_PIXELS (ORACLE_WIDTH * ORACLE_HEIGHT)
#define ORACLE_VRAM_SIZE 0x4000
#define ORACLE_OAM_SIZE 0xA0
#define ORACLE_SGB_CHAR_SIZE 0x2000
#define ORACLE_SGB_MAP_SIZE 0x1000
#define ORACLE_SGB_PAL_SIZE 0x1000
#define ORACLE_SGB_ATTR_SIZE (90 * 45)
#define ORACLE_SGB_ATF_SIZE 0x1000

void GBVideoCacheWriteVideoRegister(struct mCacheSet* cache, uint16_t address, uint8_t value) {
	(void) cache;
	(void) address;
	(void) value;
}

void gb_oracle_mappedMemoryFree(void* memory, size_t size) {
	(void) size;
	free(memory);
}

struct OracleRenderer {
	struct GBVideoSoftwareRenderer renderer;
	uint8_t vram[ORACLE_VRAM_SIZE];
	union GBOAM oam;
	uint8_t sgbCharRam[ORACLE_SGB_CHAR_SIZE];
	uint8_t sgbMapRam[ORACLE_SGB_MAP_SIZE];
	uint8_t sgbPalRam[ORACLE_SGB_PAL_SIZE];
	uint8_t sgbAttributes[ORACLE_SGB_ATTR_SIZE];
	uint8_t sgbAttributeFiles[ORACLE_SGB_ATF_SIZE];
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
	GBVideoSoftwareRendererCreate(&oracle->renderer);
	oracle->renderer.d.vram = oracle->vram;
	oracle->renderer.d.oam = &oracle->oam;
	oracle->renderer.d.sgbCharRam = oracle->sgbCharRam;
	oracle->renderer.d.sgbMapRam = oracle->sgbMapRam;
	oracle->renderer.d.sgbPalRam = oracle->sgbPalRam;
	oracle->renderer.d.sgbAttributes = oracle->sgbAttributes;
	oracle->renderer.d.sgbAttributeFiles = oracle->sgbAttributeFiles;
	oracle->renderer.outputBuffer = oracle->pixels;
	oracle->renderer.outputBufferStride = ORACLE_STRIDE;
	return oracle;
}

void oracle_renderer_free(void* handle) {
	free(handle);
}

void oracle_init(void* handle, int model, bool borders) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.init(&oracle->renderer.d, (enum GBModel) model, borders);
}

uint8_t oracle_write_register(void* handle, uint16_t address, uint8_t value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	return oracle->renderer.d.writeVideoRegister(&oracle->renderer.d, address, value);
}

void oracle_write_palette(void* handle, int index, uint16_t value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.writePalette(&oracle->renderer.d, index, value);
}

void oracle_write_vram(void* handle, uint16_t address) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.writeVRAM(&oracle->renderer.d, address);
}

void oracle_write_oam(void* handle, uint16_t oam) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.writeOAM(&oracle->renderer.d, oam);
}

void oracle_write_sgb_packet(void* handle, const uint8_t* data) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.writeSGBPacket(&oracle->renderer.d, (uint8_t*) data);
}

void oracle_draw_range(void* handle, int startX, int endX, int y) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.drawRange(&oracle->renderer.d, startX, endX, y);
}

void oracle_finish_scanline(void* handle, int y) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.finishScanline(&oracle->renderer.d, y);
}

void oracle_finish_frame(void* handle) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.finishFrame(&oracle->renderer.d);
}

void oracle_enable_sgb_border(void* handle, bool enable) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.enableSGBBorder(&oracle->renderer.d, enable);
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

void oracle_put_pixels(void* handle, size_t stride, const uint32_t* pixels) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.putPixels(&oracle->renderer.d, stride, pixels);
}

void oracle_set_vram(void* handle, const uint8_t* data, size_t size) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	if (size > ORACLE_VRAM_SIZE) {
		size = ORACLE_VRAM_SIZE;
	}
	memcpy(oracle->vram, data, size);
}

void oracle_set_oam(void* handle, const uint8_t* data, size_t size) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	if (size > ORACLE_OAM_SIZE) {
		size = ORACLE_OAM_SIZE;
	}
	memcpy(oracle->oam.raw, data, size);
}

void oracle_set_sgb_memory(void* handle, const uint8_t* charRam, size_t charSize,
                           const uint8_t* mapRam, size_t mapSize, const uint8_t* palRam,
                           size_t palSize, const uint8_t* attributes, size_t attributeSize,
                           const uint8_t* attributeFiles, size_t attributeFileSize) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	memcpy(oracle->sgbCharRam, charRam, charSize > ORACLE_SGB_CHAR_SIZE ? ORACLE_SGB_CHAR_SIZE : charSize);
	memcpy(oracle->sgbMapRam, mapRam, mapSize > ORACLE_SGB_MAP_SIZE ? ORACLE_SGB_MAP_SIZE : mapSize);
	memcpy(oracle->sgbPalRam, palRam, palSize > ORACLE_SGB_PAL_SIZE ? ORACLE_SGB_PAL_SIZE : palSize);
	memcpy(oracle->sgbAttributes, attributes,
	       attributeSize > ORACLE_SGB_ATTR_SIZE ? ORACLE_SGB_ATTR_SIZE : attributeSize);
	memcpy(oracle->sgbAttributeFiles, attributeFiles,
	       attributeFileSize > ORACLE_SGB_ATF_SIZE ? ORACLE_SGB_ATF_SIZE : attributeFileSize);
}

void oracle_get_sgb_memory(void* handle, uint8_t* charRam, uint8_t* mapRam, uint8_t* palRam,
                           uint8_t* attributes, uint8_t* attributeFiles) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	if (charRam) {
		memcpy(charRam, oracle->sgbCharRam, ORACLE_SGB_CHAR_SIZE);
	}
	if (mapRam) {
		memcpy(mapRam, oracle->sgbMapRam, ORACLE_SGB_MAP_SIZE);
	}
	if (palRam) {
		memcpy(palRam, oracle->sgbPalRam, ORACLE_SGB_PAL_SIZE);
	}
	if (attributes) {
		memcpy(attributes, oracle->sgbAttributes, ORACLE_SGB_ATTR_SIZE);
	}
	if (attributeFiles) {
		memcpy(attributeFiles, oracle->sgbAttributeFiles, ORACLE_SGB_ATF_SIZE);
	}
}

void oracle_set_disable_bg(void* handle, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.disableBG = value;
}

void oracle_set_disable_obj(void* handle, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.disableOBJ = value;
}

void oracle_set_disable_win(void* handle, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.disableWIN = value;
}

void oracle_set_highlight_bg(void* handle, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.highlightBG = value;
}

void oracle_set_highlight_win(void* handle, bool value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.highlightWIN = value;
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

void oracle_set_sgb_render_mode(void* handle, int mode) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->renderer.d.sgbRenderMode = mode;
}

uint32_t oracle_renderer_field(void* handle, int field) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	switch (field) {
	case 0:
		return oracle->renderer.lastHighlightAmount;
	case 1:
		return oracle->renderer.objMax;
	case 2:
		return oracle->renderer.currentWy;
	case 3:
		return oracle->renderer.currentWx;
	default:
		return 0;
	}
}

void oracle_set_vram_byte(void* handle, uint32_t address, uint8_t value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->vram[address & (ORACLE_VRAM_SIZE - 1)] = value;
}

void oracle_set_oam_byte(void* handle, uint32_t index, uint8_t value) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	oracle->oam.raw[index % ORACLE_OAM_SIZE] = value;
}

uint8_t oracle_get_vram_byte(void* handle, uint32_t address) {
	struct OracleRenderer* oracle = _fromHandle(handle);
	return oracle->vram[address & (ORACLE_VRAM_SIZE - 1)];
}
