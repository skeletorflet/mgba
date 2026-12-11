/* Test oracle for the GB override database port.
 *
 * The real `src/gb/overrides.c` and the configuration stack are compiled unmodified. This file
 * supplies the GB core side effects `overrides.c` calls into (`GBNameToModel`,
 * `GBModelToName`, `GBMBCInit`, `GBVideoSetPalette` and the renderer reinit) over the real
 * `struct GB`, plus a small FFI surface that lets the Rust differential tests drive the original
 * and inspect every resulting field.
 *
 * The name conversion and palette setter mirror `src/gb/gb.c` and `src/gb/video.c`; the MBC
 * reinitialization is only observable as a call, because the MBC itself is not part of this unit.
 */

#include <mgba/internal/gb/gb.h>
#include <mgba/internal/gb/mbc.h>
#include <mgba/internal/gb/overrides.h>
#include <mgba/internal/gb/video.h>
#include <mgba-util/configuration.h>
#include <mgba-util/crc32.h>
#include <mgba-util/image.h>
#include <mgba-util/vfs.h>

#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct OracleOverride {
	uint32_t header_crc32;
	int32_t model;
	int32_t mbc;
	uint32_t colors[12];
};

struct OracleGbInit {
	int32_t model;
	int32_t mbc_type;
	int32_t sgb_borders;
	int32_t dmg_palette[12];
};

struct OracleGbState {
	int32_t model;
	int32_t mbc_type;
	uint16_t dmg_palette[12];
	int32_t sgb_borders;
	int32_t renderer_inits;
	int32_t renderer_deinits;
	int32_t last_init_model;
	int32_t last_init_borders;
	int32_t mbc_inits;
};

struct OracleGb {
	struct GBVideoRenderer renderer;
	struct GB gb;
	uint8_t* rom;
	uint32_t renderer_inits;
	uint32_t renderer_deinits;
	int32_t last_init_model;
	int32_t last_init_borders;
	uint32_t mbc_inits;
};

/* --- GB core side effects (mirrors gb.c / video.c / the MBC entry point) --- */

enum GBModel GBNameToModel(const char* model) {
	if (strcasecmp(model, "DMG") == 0 || strcasecmp(model, "GB") == 0) {
		return GB_MODEL_DMG;
	} else if (strcasecmp(model, "CGB") == 0 || strcasecmp(model, "GBC") == 0) {
		return GB_MODEL_CGB;
	} else if (strcasecmp(model, "AGB") == 0 || strcasecmp(model, "GBA") == 0) {
		return GB_MODEL_AGB;
	} else if (strcasecmp(model, "SGB") == 0) {
		return GB_MODEL_SGB;
	} else if (strcasecmp(model, "MGB") == 0) {
		return GB_MODEL_MGB;
	} else if (strcasecmp(model, "SGB2") == 0) {
		return GB_MODEL_SGB2;
	} else if (strcasecmp(model, "SCGB") == 0 || strcasecmp(model, "SGBC") == 0) {
		return GB_MODEL_SCGB;
	}
	return GB_MODEL_AUTODETECT;
}

const char* GBModelToName(enum GBModel model) {
	switch (model) {
	case GB_MODEL_DMG:
		return "DMG";
	case GB_MODEL_SGB:
		return "SGB";
	case GB_MODEL_MGB:
		return "MGB";
	case GB_MODEL_SGB2:
		return "SGB2";
	case GB_MODEL_CGB:
		return "CGB";
	case GB_MODEL_AGB:
		return "AGB";
	case GB_MODEL_SCGB:
		return "SCGB";
	default:
	case GB_MODEL_AUTODETECT:
		return NULL;
	}
}

void GBVideoSetPalette(struct GBVideo* video, unsigned index, uint32_t color) {
	if (index >= 12) {
		return;
	}
	video->dmgPalette[index] = M_RGB8_TO_RGB5(color);
}

void GBMBCInit(struct GB* gb) {
	struct OracleGb* wrapper = (struct OracleGb*) ((uint8_t*) gb - offsetof(struct OracleGb, gb));
	++wrapper->mbc_inits;
}

static void oracleRendererInit(struct GBVideoRenderer* renderer, enum GBModel model, bool borders) {
	struct OracleGb* wrapper = (struct OracleGb*) renderer;
	++wrapper->renderer_inits;
	wrapper->last_init_model = (int32_t) model;
	wrapper->last_init_borders = borders;
}

static void oracleRendererDeinit(struct GBVideoRenderer* renderer) {
	struct OracleGb* wrapper = (struct OracleGb*) renderer;
	++wrapper->renderer_deinits;
}

/* --- Override FFI --- */

static void oracle_read_override(const struct OracleOverride* in, struct GBCartridgeOverride* out) {
	out->headerCrc32 = (int) in->header_crc32;
	out->model = (enum GBModel) in->model;
	out->mbc = (enum GBMemoryBankControllerType) in->mbc;
	memcpy(out->gbColors, in->colors, sizeof(out->gbColors));
}

static void oracle_write_override(const struct GBCartridgeOverride* in, struct OracleOverride* out) {
	out->header_crc32 = (uint32_t) in->headerCrc32;
	out->model = (int32_t) in->model;
	out->mbc = (int32_t) in->mbc;
	memcpy(out->colors, in->gbColors, sizeof(out->colors));
}

int oracle_find(const void* config, const struct OracleOverride* in, struct OracleOverride* out) {
	struct GBCartridgeOverride override_;
	oracle_read_override(in, &override_);
	bool found = GBOverrideFind((const struct Configuration*) config, &override_);
	oracle_write_override(&override_, out);
	return found;
}

int oracle_color_find(const struct OracleOverride* in, int order, struct OracleOverride* out) {
	struct GBCartridgeOverride override_;
	oracle_read_override(in, &override_);
	bool found = GBOverrideColorFind(&override_, (enum GBColorLookup) order);
	oracle_write_override(&override_, out);
	return found;
}

void oracle_save(void* config, const struct OracleOverride* in) {
	struct GBCartridgeOverride override_;
	oracle_read_override(in, &override_);
	GBOverrideSave((struct Configuration*) config, &override_);
}

size_t oracle_color_presets(const struct GBColorPreset** presets) {
	return GBColorPresetList(presets);
}

uint32_t oracle_crc32(const uint8_t* data, size_t len) {
	return doCrc32(data, len);
}

size_t oracle_gb_cartridge_size(void) {
	return sizeof(struct GBCartridge);
}

/* --- Configuration FFI --- */

void* oracle_config_new(void) {
	struct Configuration* config = calloc(1, sizeof(*config));
	ConfigurationInit(config);
	return config;
}

void oracle_config_free(void* config) {
	ConfigurationDeinit((struct Configuration*) config);
	free(config);
}

void oracle_config_clear(void* config) {
	struct Configuration* c = config;
	ConfigurationDeinit(c);
	ConfigurationInit(c);
}

int oracle_config_parse(void* config, const char* text, size_t len) {
	struct Configuration* c = config;
	if (!len) {
		oracle_config_clear(c);
		return 1;
	}
	struct VFile* vf = VFileFromMemory((void*) text, len);
	if (!vf) {
		return 0;
	}
	bool res = ConfigurationReadVFile(c, vf);
	vf->close(vf);
	return res;
}

void oracle_config_set(void* config, const char* section, const char* key, const char* value) {
	ConfigurationSetValue((struct Configuration*) config, (section && section[0]) ? section : NULL, key, value);
}

const char* oracle_config_get(void* config, const char* section, const char* key) {
	return ConfigurationGetValue((const struct Configuration*) config, (section && section[0]) ? section : NULL, key);
}

/* --- GB FFI --- */

void* oracle_gb_new(void) {
	struct OracleGb* wrapper = calloc(1, sizeof(*wrapper));
	wrapper->renderer.init = oracleRendererInit;
	wrapper->renderer.deinit = oracleRendererDeinit;
	wrapper->gb.video.renderer = &wrapper->renderer;
	wrapper->gb.memory.rom = NULL;
	return wrapper;
}

void oracle_gb_free(void* p) {
	struct OracleGb* wrapper = p;
	free(wrapper->rom);
	free(wrapper);
}

void oracle_gb_init(void* p, const struct OracleGbInit* init) {
	struct OracleGb* wrapper = p;
	struct GB* gb = &wrapper->gb;
	gb->model = (enum GBModel) init->model;
	gb->memory.mbcType = (enum GBMemoryBankControllerType) init->mbc_type;
	gb->video.sgbBorders = init->sgb_borders != 0;
	for (int i = 0; i < 12; ++i) {
		gb->video.dmgPalette[i] = (uint16_t) init->dmg_palette[i];
	}
	wrapper->renderer_inits = 0;
	wrapper->renderer_deinits = 0;
	wrapper->last_init_model = 0;
	wrapper->last_init_borders = 0;
	wrapper->mbc_inits = 0;
}

void oracle_gb_set_rom(void* p, const uint8_t* rom, size_t size) {
	struct OracleGb* wrapper = p;
	free(wrapper->rom);
	wrapper->rom = NULL;
	if (rom && size) {
		wrapper->rom = malloc(size);
		memcpy(wrapper->rom, rom, size);
		wrapper->gb.memory.rom = wrapper->rom;
		wrapper->gb.memory.romSize = size;
	} else {
		wrapper->gb.memory.rom = NULL;
		wrapper->gb.memory.romSize = 0;
	}
}

void oracle_apply(void* p, const struct OracleOverride* in) {
	struct OracleGb* wrapper = p;
	struct GBCartridgeOverride override_;
	oracle_read_override(in, &override_);
	GBOverrideApply(&wrapper->gb, &override_);
}

void oracle_apply_defaults(void* p) {
	struct OracleGb* wrapper = p;
	GBOverrideApplyDefaults(&wrapper->gb);
}

void oracle_gb_get_state(void* p, struct OracleGbState* out) {
	struct OracleGb* wrapper = p;
	struct GB* gb = &wrapper->gb;
	out->model = (int32_t) gb->model;
	out->mbc_type = (int32_t) gb->memory.mbcType;
	memcpy(out->dmg_palette, gb->video.dmgPalette, sizeof(out->dmg_palette));
	out->sgb_borders = gb->video.sgbBorders;
	out->renderer_inits = (int32_t) wrapper->renderer_inits;
	out->renderer_deinits = (int32_t) wrapper->renderer_deinits;
	out->last_init_model = wrapper->last_init_model;
	out->last_init_borders = wrapper->last_init_borders;
	out->mbc_inits = (int32_t) wrapper->mbc_inits;
}
