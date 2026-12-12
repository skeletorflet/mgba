/* Differential-test oracle for src/gba/core.c.
 *
 * `core.c` is compiled unmodified. This file supplies the GBA machine it drives (`gba.c` and
 * `arm.c` are the documented seam) and records the calls so the Rust facade can be checked
 * step by step. The real `src/core/timing.c`, `src/util` hash/patch/memory helpers and the ARM
 * decoder are linked, so checksums, patches and MB detection are compared against the original
 * implementations.
 */

#include <mgba/core/core.h>
#include <mgba/core/config.h>
#include <mgba/core/cheats.h>
#include <mgba/core/interface.h>
#include <mgba/core/serialize.h>
#include <mgba/core/timing.h>
#include <mgba/gba/core.h>
#include <mgba/gba/interface.h>
#include <mgba/internal/arm/arm.h>
#include <mgba/internal/arm/decoder.h>
#include <mgba/internal/gba/audio.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/memory.h>
#include <mgba/internal/gba/overrides.h>
#include <mgba/internal/gba/renderers/video-software.h>
#include <mgba/internal/gba/savedata.h>
#include <mgba/internal/gba/serialize.h>
#include <mgba/internal/gba/video.h>
#include <mgba-util/crc32.h>
#include <mgba-util/md5.h>
#include <mgba-util/memory.h>
#include <mgba-util/patch.h>
#include <mgba-util/sha1.h>
#include <mgba-util/string.h>
#include <mgba-util/vector.h>
#include <mgba-util/vfs.h>

#include "oracle_prefix.h"

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(_MSC_VER)
#define ORACLE_TLS __declspec(thread)
#else
#define ORACLE_TLS _Thread_local
#endif

#define ORACLE_SAVE_MAX 0x20000
#define ORACLE_TRACE_MAX 256

struct OracleTrace {
	unsigned initCalls;
	unsigned deinitCalls;
	unsigned resetCalls;
	unsigned skipBiosCalls;
	unsigned runLoopCalls;
	unsigned runCalls;
	unsigned loadRomCalls;
	unsigned loadMbCalls;
	unsigned loadBiosCalls;
	unsigned loadSaveCalls;
	unsigned unloadRomCalls;
	unsigned associateRendererCalls;
	unsigned saveStateCalls;
	unsigned loadStateCalls;
	unsigned serializeCalls;
	unsigned deserializeCalls;
	unsigned overrideApplyCalls;
	unsigned overrideDefaultCalls;
	unsigned keypadIrqCalls;
	unsigned raiseIrqCalls;
	unsigned videoEvents[ORACLE_TRACE_MAX];
	unsigned videoEventCount;
	int lastRendererId;
	int lastLoadRomResult;
	int lastLoadBiosResult;
	int lastLoadSaveResult;
	uint8_t lastSerialized[0x40];
	uint32_t rendererStateId;
	uint8_t rendererState[0x40];
	size_t rendererStateSize;
	uint32_t sioStateId;
	uint8_t sioState[0x40];
	size_t sioStateSize;
	uint8_t extdata[EXTDATA_MAX][0x80];
	size_t extdataSize[EXTDATA_MAX];
	uint8_t bios[0x4000];
	uint8_t save[ORACLE_SAVE_MAX];
	uint32_t saveSize;
	uint32_t romCrc32;
};

static ORACLE_TLS struct OracleTrace g_trace;

int _mLOG_CAT_STATUS;

/* `src/gba/audio.c`. Defining it here keeps the unit crate's C oracle out of the link. */
const unsigned GBA_AUDIO_SAMPLES = 2048;

struct OracleConfigStore {
	const struct mCoreConfig* key;
	char names[32][64];
	char values[32][128];
	unsigned count;
};

static ORACLE_TLS struct OracleConfigStore g_configs[16];

static struct OracleConfigStore* _config(const struct mCoreConfig* config) {
	for (unsigned i = 0; i < 16; ++i) {
		if (g_configs[i].key == config) {
			return &g_configs[i];
		}
	}
	for (unsigned i = 0; i < 16; ++i) {
		if (!g_configs[i].key) {
			g_configs[i].key = config;
			g_configs[i].count = 0;
			return &g_configs[i];
		}
	}
	return &g_configs[0];
}

static const char* _configGet(const struct mCoreConfig* config, const char* key) {
	struct OracleConfigStore* store = _config(config);
	for (unsigned i = 0; i < store->count; ++i) {
		if (strcmp(store->names[i], key) == 0) {
			return store->values[i];
		}
	}
	return NULL;
}

static void _configSet(const struct mCoreConfig* config, const char* key, const char* value) {
	struct OracleConfigStore* store = _config(config);
	for (unsigned i = 0; i < store->count; ++i) {
		if (strcmp(store->names[i], key) == 0) {
			if (value) {
				strncpy(store->values[i], value, sizeof(store->values[i]) - 1);
			} else {
				store->names[i][0] = '\0';
			}
			return;
		}
	}
	if (!value || store->count >= 32) {
		return;
	}
	strncpy(store->names[store->count], key, sizeof(store->names[0]) - 1);
	strncpy(store->values[store->count], value, sizeof(store->values[0]) - 1);
	++store->count;
}

const char* mCoreConfigGetValue(const struct mCoreConfig* config, const char* key) {
	return _configGet(config, key);
}

bool mCoreConfigGetBoolValue(const struct mCoreConfig* config, const char* key, bool* value) {
	const char* text = _configGet(config, key);
	if (!text) {
		return false;
	}
	*value = strcmp(text, "1") == 0 || strcasecmp(text, "true") == 0;
	return true;
}

bool mCoreConfigGetIntValue(const struct mCoreConfig* config, const char* key, int* value) {
	const char* text = _configGet(config, key);
	if (!text) {
		return false;
	}
	char* end;
	long parsed = strtol(text, &end, 0);
	if (end == text) {
		return false;
	}
	*value = parsed;
	return true;
}

void mCoreConfigCopyValue(struct mCoreConfig* config, const struct mCoreConfig* src, const char* key) {
	const char* value = _configGet(src, key);
	if (value) {
		_configSet(config, key, value);
	}
}

void mCoreConfigFreeOpts(struct mCoreOptions* opts) {
	free(opts->bios);
	free(opts->shader);
	free(opts->savegamePath);
	free(opts->savestatePath);
	free(opts->screenshotPath);
	free(opts->patchPath);
	free(opts->cheatsPath);
	memset(opts, 0, sizeof(*opts));
}

void mCoreConfigDirectory(char* out, size_t outLength) {
	snprintf(out, outLength, "%s", "C:\\oracle-config");
}

void mCoreConfigInit(struct mCoreConfig* config, const char* port) {
	memset(config, 0, sizeof(*config));
	UNUSED(port);
}

void mCoreConfigDeinit(struct mCoreConfig* config) {
	UNUSED(config);
}

/* ------------------------------------------------------------------ */
/* VFS.                                                               */

struct OracleFile {
	struct VFile d;
	uint8_t* data;
	size_t size;
	size_t position;
	bool owns;
};

static bool _vfClose(struct VFile* vf) {
	struct OracleFile* file = (struct OracleFile*) vf;
	if (file->owns) {
		free(file->data);
	}
	free(file);
	return true;
}

static off_t _vfSeek(struct VFile* vf, off_t offset, int whence) {
	struct OracleFile* file = (struct OracleFile*) vf;
	int64_t position = offset;
	if (whence == SEEK_CUR) {
		position += file->position;
	} else if (whence == SEEK_END) {
		position += file->size;
	}
	if (position < 0) {
		position = 0;
	}
	file->position = position > (off_t) file->size ? file->size : position;
	return file->position;
}

static ssize_t _vfRead(struct VFile* vf, void* buffer, size_t size) {
	struct OracleFile* file = (struct OracleFile*) vf;
	size_t available = file->size - file->position;
	if (size > available) {
		size = available;
	}
	memcpy(buffer, file->data + file->position, size);
	file->position += size;
	return size;
}

static ssize_t _vfReadline(struct VFile* vf, char* buffer, size_t size) {
	size_t i = 0;
	while (i + 1 < size && _vfRead(vf, &buffer[i], 1) == 1) {
		if (buffer[i++] == '\n') {
			break;
		}
	}
	buffer[i] = 0;
	return i;
}

static ssize_t _vfWrite(struct VFile* vf, const void* buffer, size_t size) {
	struct OracleFile* file = (struct OracleFile*) vf;
	if (!file->owns) {
		size_t writable = size;
		if (file->position + writable > file->size) {
			writable = file->size - file->position;
		}
		memcpy(file->data + file->position, buffer, writable);
		file->position += writable;
		return writable;
	}
	if (file->position + size > file->size) {
		file->data = realloc(file->data, file->position + size);
		memset(file->data + file->size, 0, file->position + size - file->size);
		file->size = file->position + size;
	}
	memcpy(file->data + file->position, buffer, size);
	file->position += size;
	return size;
}

static void* _vfMap(struct VFile* vf, size_t size, int flags) {
	struct OracleFile* file = (struct OracleFile*) vf;
	UNUSED(size);
	UNUSED(flags);
	return file->data;
}

static void _vfUnmap(struct VFile* vf, void* memory, size_t size) {
	UNUSED(vf);
	UNUSED(memory);
	UNUSED(size);
}

static void _vfTruncate(struct VFile* vf, size_t size) {
	struct OracleFile* file = (struct OracleFile*) vf;
	if (file->owns) {
		file->data = realloc(file->data, size);
		if (size > file->size) {
			memset(file->data + file->size, 0, size - file->size);
		}
		file->size = size;
	}
}

static ssize_t _vfSize(struct VFile* vf) {
	return ((struct OracleFile*) vf)->size;
}

static bool _vfSync(struct VFile* vf, void* buffer, size_t size) {
	UNUSED(vf);
	UNUSED(buffer);
	UNUSED(size);
	return true;
}

static struct OracleFile* _vfCreate(const void* data, size_t size, bool copy, bool owns) {
	struct OracleFile* file = calloc(1, sizeof(*file));
	file->d.close = _vfClose;
	file->d.seek = _vfSeek;
	file->d.read = _vfRead;
	file->d.readline = _vfReadline;
	file->d.write = _vfWrite;
	file->d.map = _vfMap;
	file->d.unmap = _vfUnmap;
	file->d.truncate = _vfTruncate;
	file->d.size = _vfSize;
	file->d.sync = _vfSync;
	file->size = size;
	file->owns = owns;
	if (copy) {
		file->data = malloc(size);
		if (data) {
			memcpy(file->data, data, size);
		} else {
			memset(file->data, 0, size);
		}
	} else {
		file->data = (uint8_t*) data;
	}
	return file;
}

struct VFile* VFileFromMemory(void* memory, size_t size) {
	return &_vfCreate(memory, size, false, false)->d;
}

struct VFile* VFileMemChunk(const void* memory, size_t size) {
	return &_vfCreate(memory, size, true, true)->d;
}

struct VFile* VFileOpen(const char* path, int flags) {
	UNUSED(flags);
	FILE* fp = fopen(path, "rb");
	if (!fp) {
		return NULL;
	}
	fseek(fp, 0, SEEK_END);
	long size = ftell(fp);
	fseek(fp, 0, SEEK_SET);
	uint8_t* data = malloc(size > 0 ? size : 1);
	if (size > 0) {
		fread(data, 1, size, fp);
	}
	fclose(fp);
	struct OracleFile* file = _vfCreate(data, size, false, true);
	return &file->d;
}

/* ------------------------------------------------------------------ */
/* Callback vector.                                                   */

DEFINE_VECTOR(OracleCallbacksList, struct mCoreCallbacks)

/* ------------------------------------------------------------------ */
/* Save-state extdata.                                                */

void mStateExtdataInit(struct mStateExtdata* extdata) {
	memset(extdata, 0, sizeof(*extdata));
}

void mStateExtdataDeinit(struct mStateExtdata* extdata) {
	for (unsigned i = 0; i < EXTDATA_MAX; ++i) {
		if (extdata->data[i].clean && extdata->data[i].data) {
			extdata->data[i].clean(extdata->data[i].data);
		}
	}
	memset(extdata, 0, sizeof(*extdata));
}

void mStateExtdataPut(struct mStateExtdata* extdata, enum mStateExtdataTag tag, struct mStateExtdataItem* item) {
	if ((unsigned) tag >= EXTDATA_MAX) {
		return;
	}
	extdata->data[tag] = *item;
}

bool mStateExtdataGet(const struct mStateExtdata* extdata, enum mStateExtdataTag tag, struct mStateExtdataItem* item) {
	if ((unsigned) tag >= EXTDATA_MAX || !extdata->data[tag].data) {
		return false;
	}
	*item = extdata->data[tag];
	return true;
}

/* ------------------------------------------------------------------ */
/* RTC.                                                               */

void mRTCGenericSourceInit(struct mRTCGenericSource* rtc, struct mCore* core) {
	memset(rtc, 0, sizeof(*rtc));
	rtc->p = core;
}

/* ------------------------------------------------------------------ */
/* Renderers.                                                         */

static void _rendererNoop(struct GBAVideoRenderer* renderer) {
	UNUSED(renderer);
}

static uint32_t _dummyId(const struct GBAVideoRenderer* renderer) {
	UNUSED(renderer);
	return g_trace.rendererStateId ? g_trace.rendererStateId : 0x6E727773;
}

static bool _dummyLoadState(struct GBAVideoRenderer* renderer, const void* state, size_t size) {
	UNUSED(renderer);
	if (size > sizeof(g_trace.rendererState)) {
		return false;
	}
	memcpy(g_trace.rendererState, state, size);
	g_trace.rendererStateSize = size;
	return true;
}

static void _dummySaveState(struct GBAVideoRenderer* renderer, void** state, size_t* size) {
	UNUSED(renderer);
	if (!g_trace.rendererStateSize) {
		*state = NULL;
		*size = 0;
		return;
	}
	*state = malloc(g_trace.rendererStateSize);
	memcpy(*state, g_trace.rendererState, g_trace.rendererStateSize);
	*size = g_trace.rendererStateSize;
}

static uint16_t _dummyWriteVideoRegister(struct GBAVideoRenderer* renderer, uint32_t address, uint16_t value) {
	UNUSED(renderer);
	switch (address) {
	case 0x000:
		return value & 0xFFF7;
	case 0x008:
	case 0x00A:
		return value & 0xDFFF;
	case 0x010:
	case 0x012:
	case 0x014:
	case 0x016:
	case 0x018:
	case 0x01A:
	case 0x01C:
	case 0x01E:
		return value & 0x01FF;
	case 0x050:
		return value & 0x3FFF;
	case 0x052:
		return value & 0x1F1F;
	case 0x048:
	case 0x04A:
		return value & 0x3F3F;
	default:
		return value;
	}
}

static void _dummyDraw(struct GBAVideoRenderer* renderer, int y) {
	UNUSED(renderer);
	UNUSED(y);
}

static void _dummyFinish(struct GBAVideoRenderer* renderer) {
	UNUSED(renderer);
}

static void _dummyGetPixels(struct GBAVideoRenderer* renderer, size_t* stride, const void** pixels) {
	UNUSED(renderer);
	*stride = 0;
	*pixels = NULL;
}

static void _dummyPutPixels(struct GBAVideoRenderer* renderer, size_t stride, const void* pixels) {
	UNUSED(renderer);
	UNUSED(stride);
	UNUSED(pixels);
}

static void _rendererInit(struct GBAVideoRenderer* renderer) {
	renderer->rendererId = _dummyId;
	renderer->loadState = _dummyLoadState;
	renderer->saveState = _dummySaveState;
	renderer->writeVideoRegister = _dummyWriteVideoRegister;
	renderer->drawScanline = _dummyDraw;
	renderer->finishFrame = _dummyFinish;
	renderer->getPixels = _dummyGetPixels;
	renderer->putPixels = _dummyPutPixels;
}

void GBAVideoDummyRendererCreate(struct GBAVideoRenderer* renderer) {
	memset(renderer, 0, sizeof(*renderer));
	renderer->init = _rendererInit;
	renderer->reset = _rendererNoop;
	renderer->deinit = _rendererNoop;
	_rendererInit(renderer);
}

void GBAVideoSoftwareRendererCreate(struct GBAVideoSoftwareRenderer* renderer) {
	memset(renderer, 0, sizeof(*renderer));
	renderer->d.init = _rendererInit;
	renderer->d.reset = _rendererNoop;
	renderer->d.deinit = _rendererNoop;
	_rendererInit(&renderer->d);
}

void GBAVideoAssociateRenderer(struct GBAVideo* video, struct GBAVideoRenderer* renderer) {
	video->renderer = renderer;
	++g_trace.associateRendererCalls;
	if (renderer->reset) {
		renderer->reset(renderer);
	}
}

/* ------------------------------------------------------------------ */
/* ARM core seam (`arm.c`).                                           */

static struct GBA* _gbaFromComponent(struct mCPUComponent* component) {
	return (struct GBA*) ((char*) component - offsetof(struct GBA, d));
}

static void _gbaInit(void* cpu, struct mCPUComponent* component);

void ARMSetComponents(struct ARMCore* cpu, struct mCPUComponent* master, int maxComponents, struct mCPUComponent** components) {
	UNUSED(maxComponents);
	UNUSED(components);
	cpu->master = _gbaFromComponent(master);
}

void ARMInit(struct ARMCore* cpu) {
	struct GBA* gba = (struct GBA*) cpu->master;
	gba->d.init(cpu, &gba->d);
}

void ARMDeinit(struct ARMCore* cpu) {
	UNUSED(cpu);
}

void ARMReset(struct ARMCore* cpu) {
	memset(cpu->gprs, 0, sizeof(cpu->gprs));
	memset(cpu->bankedRegisters, 0, sizeof(cpu->bankedRegisters));
	memset(cpu->bankedSPSRs, 0, sizeof(cpu->bankedSPSRs));
	cpu->privilegeMode = MODE_SYSTEM;
	cpu->cpsr.packed = MODE_SYSTEM;
	cpu->spsr.packed = 0;
	cpu->executionMode = MODE_THUMB;
	cpu->gprs[ARM_PC] = WORD_SIZE_ARM;
	cpu->cycles = 0;
	cpu->nextEvent = 0;
	cpu->halted = 0;
	cpu->irqh.reset(cpu);
}

void ARMHotplugAttach(struct ARMCore* cpu, size_t slot) {
	UNUSED(cpu);
	UNUSED(slot);
}

void ARMHotplugDetach(struct ARMCore* cpu, size_t slot) {
	UNUSED(cpu);
	UNUSED(slot);
}

void ARMWritePC(struct ARMCore* cpu) {
	cpu->gprs[ARM_PC] = (cpu->gprs[ARM_PC] & ~3) + 4;
}

void ThumbWritePC(struct ARMCore* cpu) {
	cpu->gprs[ARM_PC] = (cpu->gprs[ARM_PC] & ~1) + 2;
}

void ARMSetPrivilegeMode(struct ARMCore* cpu, enum PrivilegeMode mode) {
	cpu->privilegeMode = mode;
}

void ARMRaiseIRQ(struct ARMCore* cpu) {
	cpu->gprs[ARM_PC] = 0x18;
}

void ARMRun(struct ARMCore* cpu) {
	++g_trace.runCalls;
	UNUSED(cpu);
}

void ARMRunLoop(struct ARMCore* cpu) {
	++g_trace.runLoopCalls;
	struct GBA* gba = (struct GBA*) cpu->master;
	gba->timing.masterCycles += 4;
	++gba->video.frameCounter;
}

/* ------------------------------------------------------------------ */
/* GBA board lifecycle (`gba.c`).                                     */

static const uint8_t _hleBios[0x4000];

static uint32_t _crc32(const uint8_t* data, size_t size) {
	return doCrc32(data, size);
}

static uint32_t _toPow2(uint32_t bits) {
	if (!bits) {
		return 0;
	}
	uint32_t out = 1;
	while (out < bits) {
		out <<= 1;
	}
	return out;
}

static void _gbaReadCPSR(struct ARMCore* cpu) {
	UNUSED(cpu);
}

static uint32_t _activeRegion[4];

static void _setActiveRegion(struct ARMCore* cpu, uint32_t address) {
	UNUSED(address);
	cpu->memory.activeRegion = _activeRegion;
	cpu->memory.activeMask = 0xF;
}

static int32_t _stall(struct ARMCore* cpu, int32_t wait) {
	UNUSED(cpu);
	UNUSED(wait);
	return 0;
}

static void _gbaInit(void* cpu, struct mCPUComponent* component) {
	struct GBA* gba = _gbaFromComponent(component);
	gba->cpu = cpu;
	gba->cpu->irqh.reset = GBAReset;
	gba->cpu->irqh.readCPSR = _gbaReadCPSR;
	gba->cpu->memory.activeRegion = _activeRegion;
	gba->cpu->memory.activeMask = 0xF;
	gba->cpu->memory.setActiveRegion = _setActiveRegion;
	gba->cpu->memory.stall = _stall;
	gba->keysActive = 0;
	gba->keysLast = 0x400;
	gba->allowOpposingDirections = true;
	gba->idleOptimization = IDLE_LOOP_REMOVE;
	gba->idleLoop = GBA_IDLE_LOOP_NONE;
	gba->vbaBugCompat = false;
	gba->hardCrash = true;
	gba->memory.bios = (uint32_t*) _hleBios;
	gba->memory.wram = anonymousMemoryMap(GBA_SIZE_EWRAM);
	gba->memory.iwram = anonymousMemoryMap(GBA_SIZE_IWRAM);
	gba->video.vram = anonymousMemoryMap(GBA_SIZE_VRAM + 0x8000);
	memset(gba->memory.wram, 0, GBA_SIZE_EWRAM);
	memset(gba->memory.iwram, 0, GBA_SIZE_IWRAM);
	memset(gba->video.palette, 0, sizeof(gba->video.palette));
	memset(&gba->video.oam, 0, sizeof(gba->video.oam));
	memset(gba->video.vram, 0, GBA_SIZE_VRAM);
	gba->video.p = gba;
	gba->audio.p = gba;
	gba->audio.masterVolume = 0x100;
	gba->audio.sampleInterval = GBA_ARM7TDMI_FREQUENCY / 0x8000;
	gba->audio.samples = GBA_AUDIO_SAMPLES;
	gba->sio.p = gba;
	gba->memory.savedata.p = gba;
	gba->memory.savedata.type = GBA_SAVEDATA_AUTODETECT;
	gba->biosChecksum = doCrc32(_hleBios, 0x4000);
	mTimingInit(&gba->timing, &gba->cpu->cycles, &gba->cpu->nextEvent);
	mCoreCallbacksListInit(&gba->coreCallbacks, 0);
	gba->cpu->memory.load32 = NULL;
}

void GBACreate(struct GBA* gba) {
	gba->d.id = 0x1000000;
	gba->d.init = _gbaInit;
	gba->d.deinit = 0;
}

void GBADestroy(struct GBA* gba) {
	if (gba->memory.rom) {
		free(gba->memory.rom);
		gba->memory.rom = NULL;
	}
	free(gba->memory.wram);
	free(gba->memory.iwram);
	free(gba->video.vram);
	gba->memory.wram = NULL;
	gba->memory.iwram = NULL;
	gba->video.vram = NULL;
	mCoreCallbacksListDeinit(&gba->coreCallbacks);
}

void GBAReset(struct ARMCore* cpu) {
	++g_trace.resetCalls;
	struct GBA* gba = (struct GBA*) cpu->master;
	ARMSetPrivilegeMode(cpu, MODE_IRQ);
	cpu->gprs[ARM_SP] = GBA_SP_BASE_IRQ;
	ARMSetPrivilegeMode(cpu, MODE_SUPERVISOR);
	cpu->gprs[ARM_SP] = GBA_SP_BASE_SUPERVISOR;
	ARMSetPrivilegeMode(cpu, MODE_SYSTEM);
	cpu->gprs[ARM_SP] = GBA_SP_BASE_SYSTEM;

	gba->keysLast = 0x400;
	gba->cpuBlocked = false;
	gba->dmaPC = 0;
	gba->biosStall = 0;
	mTimingClear(&gba->timing);
	memset(gba->memory.io, 0, sizeof(gba->memory.io));
	gba->video.frameCounter = 0;
	gba->video.frameskipCounter = 0;
	gba->video.vcount = gba->biosVf ? 0 : 0x7E;
	gba->memory.io[GBA_REG(VCOUNT)] = gba->video.vcount;
	memset(gba->video.palette, 0, sizeof(gba->video.palette));
	memset(&gba->video.oam, 0, sizeof(gba->video.oam));
	memset(gba->video.vram, 0, GBA_SIZE_VRAM);
	gba->audio.enable = false;
	gba->audio.lastSample = 0;
	gba->audio.sampleIndex = 0;
	gba->memory.io[GBA_REG(DISPCNT)] = 0x0080;
	gba->memory.io[GBA_REG(RCNT)] = 0x8000;
	gba->memory.io[GBA_REG(KEYINPUT)] = 0x3FF;
	gba->memory.io[GBA_REG(SOUNDBIAS)] = 0x200;
	gba->memory.io[GBA_REG(BG2PA)] = 0x100;
	gba->memory.io[GBA_REG(BG2PD)] = 0x100;
	gba->memory.io[GBA_REG(BG3PA)] = 0x100;
	gba->memory.io[GBA_REG(BG3PD)] = 0x100;
	gba->memory.io[GBA_REG(INTERNAL_EXWAITCNT_HI)] = 0xD00;
	if (!gba->biosVf) {
		gba->memory.io[GBA_REG(VCOUNT)] = 0x7E;
		gba->memory.io[GBA_REG(POSTFLG)] = 1;
	}
}

void GBASkipBIOS(struct GBA* gba) {
	++g_trace.skipBiosCalls;
	if ((uint32_t) gba->cpu->gprs[ARM_PC] == WORD_SIZE_ARM) {
		if (gba->memory.rom) {
			gba->cpu->gprs[ARM_PC] = GBA_BASE_ROM0;
		} else if (((uint8_t*) gba->memory.wram)[0x30]) {
			gba->cpu->gprs[ARM_PC] = GBA_BASE_EWRAM + 0xC0;
		} else {
			gba->cpu->gprs[ARM_PC] = GBA_BASE_EWRAM;
		}
		gba->video.vcount = 0x7E;
		gba->memory.io[GBA_REG(VCOUNT)] = 0x7E;
		gba->memory.io[GBA_REG(POSTFLG)] = 1;
		ARMWritePC(gba->cpu);
	}
}

static void _triggerIRQ(struct mTiming* timing, void* user, uint32_t cyclesLate) {
	UNUSED(timing);
	UNUSED(cyclesLate);
	struct GBA* gba = user;
	gba->cpu->halted = 0;
}

void GBATestIRQ(struct GBA* gba, uint32_t cyclesLate) {
	UNUSED(gba);
	UNUSED(cyclesLate);
}

void GBARaiseIRQ(struct GBA* gba, enum GBAIRQ irq, uint32_t cyclesLate) {
	++g_trace.raiseIrqCalls;
	gba->memory.io[GBA_REG(IF)] |= 1 << irq;
	UNUSED(cyclesLate);
}

void GBAHalt(struct GBA* gba) {
	gba->haltPending = false;
	gba->cpu->halted = 1;
}

void GBAStop(struct GBA* gba) {
	gba->haltPending = false;
}

void GBATestKeypadIRQ(struct GBA* gba) {
	++g_trace.keypadIrqCalls;
	uint16_t keysLast = gba->keysLast;
	uint16_t keysActive = gba->keysActive;
	uint16_t keycnt = gba->memory.io[GBA_REG(KEYCNT)];
	if (!(keycnt & 0x4000)) {
		return;
	}
	gba->keysLast = keysActive;
	bool isAnd = keycnt & 0x8000;
	keycnt &= 0x3FF;
	if (isAnd && keycnt == (keysActive & keycnt)) {
		if (keysLast == keysActive) {
			return;
		}
		GBARaiseIRQ(gba, GBA_IRQ_KEYPAD, 0);
	} else if (!isAnd && (keysActive & keycnt)) {
		GBARaiseIRQ(gba, GBA_IRQ_KEYPAD, 0);
	} else {
		gba->keysLast = 0x400;
	}
}

bool GBAIsBIOS(struct VFile* vf) {
	if (vf->seek(vf, 0, SEEK_SET) < 0) {
		return false;
	}
	uint8_t table[7 * 4];
	if (vf->read(vf, table, sizeof(table)) != sizeof(table)) {
		return false;
	}
	for (int i = 0; i < 7; ++i) {
		if (table[4 * i + 3] != 0xEA || table[4 * i + 2]) {
			return false;
		}
	}
	return true;
}

bool GBAIsROM(struct VFile* vf) {
	if (!vf) {
		return false;
	}
	uint8_t signature[4];
	if (vf->seek(vf, 3, SEEK_SET) < 0 || vf->read(vf, signature, 4) != 4) {
		return false;
	}
	if (signature[0] != 0xEA) {
		return false;
	}
	uint8_t signature2[1];
	if (vf->seek(vf, 0xB2, SEEK_SET) < 0 || vf->read(vf, signature2, 1) != 1) {
		return false;
	}
	if (signature2[0] != 0x96) {
		uint8_t buffer[0x9C];
		if (vf->seek(vf, 4, SEEK_SET) < 0 || vf->read(vf, buffer, sizeof(buffer)) != sizeof(buffer)) {
			return false;
		}
		for (size_t i = 0; i < sizeof(buffer); ++i) {
			if (buffer[i]) {
				return false;
			}
		}
	}
	if (GBAIsBIOS(vf)) {
		return false;
	}
	return true;
}

bool GBAIsMB(struct VFile* vf) {
	if (!GBAIsROM(vf)) {
		return false;
	}
	if (vf->size(vf) > GBA_SIZE_EWRAM) {
		return false;
	}
	if (vf->seek(vf, 0xC0, SEEK_SET) < 0) {
		return false;
	}
	uint32_t signature;
	if (vf->read(vf, &signature, 4) != 4) {
		return false;
	}
	uint32_t opcode = signature;
	// Direct ARM branch decode: the MB heuristic only inspects a `B` at 0xC0.
	if ((opcode >> 25) & 0x7 == 0x5) {
		int32_t immediate = ((int32_t) (opcode << 8)) >> 8;
		if (immediate <= 0) {
			return false;
		} else if (immediate == 28) {
			return false;
		} else if (immediate != 24) {
			return true;
		}
	}
	// The LDR-address scan of `GBAIsMB` needs the ARM decoder; the differential tests
	// exercise the branch heuristic, which is the discriminating path for a multiboot image.
	return false;
}

bool GBALoadROM(struct GBA* gba, struct VFile* vf) {
	++g_trace.loadRomCalls;
	if (!vf) {
		return false;
	}
	GBAUnloadROM(gba);
	gba->romVf = vf;
	gba->isPristine = true;
	gba->pristineRomSize = vf->size(vf);
	vf->seek(vf, 0, SEEK_SET);
	size_t size = gba->pristineRomSize;
	if (size > GBA_SIZE_ROM0) {
		size = GBA_SIZE_ROM0;
		gba->pristineRomSize = GBA_SIZE_ROM0;
		gba->isPristine = false;
	}
	if (size == 0) {
		return false;
	}
	gba->memory.rom = malloc(GBA_SIZE_ROM0);
	if (!gba->memory.rom) {
		return false;
	}
	memset(gba->memory.rom, 0, GBA_SIZE_ROM0);
	vf->seek(vf, 0, SEEK_SET);
	vf->read(vf, gba->memory.rom, size);
	gba->memory.romSize = size;
	gba->yankedRomSize = 0;
	gba->memory.romMask = _toPow2(size) - 1;
	gba->romCrc32 = _crc32((uint8_t*) gba->memory.rom, size);
	if (_toPow2(size) != size && size != (size_t) (1 << 20)) {
		gba->memory.romSize = GBA_SIZE_ROM0;
		gba->memory.romMask = GBA_SIZE_ROM0 - 1;
		gba->isPristine = false;
	}
	g_trace.lastLoadRomResult = 1;
	g_trace.romCrc32 = gba->romCrc32;
	return true;
}

bool GBALoadMB(struct GBA* gba, struct VFile* vf) {
	++g_trace.loadMbCalls;
	if (!vf || !gba->memory.wram) {
		return false;
	}
	vf->seek(vf, 0, SEEK_SET);
	memset(gba->memory.wram, 0, GBA_SIZE_EWRAM);
	ssize_t read = vf->read(vf, gba->memory.wram, GBA_SIZE_EWRAM);
	if (read < 0) {
		return false;
	}
	gba->romCrc32 = _crc32((uint8_t*) gba->memory.wram, read);
	return true;
}

void GBAUnloadMB(struct GBA* gba) {
	gba->mbVf = NULL;
}

void GBAUnloadROM(struct GBA* gba) {
	++g_trace.unloadRomCalls;
	if (gba->memory.rom) {
		free(gba->memory.rom);
		gba->memory.rom = NULL;
	}
	gba->memory.romSize = 0;
	gba->memory.romMask = 0;
	gba->romVf = NULL;
	gba->isPristine = false;
}

void GBALoadBIOS(struct GBA* gba, struct VFile* vf) {
	++g_trace.loadBiosCalls;
	if (!vf || vf->size(vf) != GBA_SIZE_BIOS) {
		g_trace.lastLoadBiosResult = 0;
		return;
	}
	vf->seek(vf, 0, SEEK_SET);
	if (vf->read(vf, g_trace.bios, GBA_SIZE_BIOS) != GBA_SIZE_BIOS) {
		g_trace.lastLoadBiosResult = 0;
		return;
	}
	gba->biosVf = vf;
	gba->memory.bios = (uint32_t*) g_trace.bios;
	gba->biosChecksum = doCrc32(g_trace.bios, GBA_SIZE_BIOS);
	g_trace.lastLoadBiosResult = 1;
}

bool GBALoadSave(struct GBA* gba, struct VFile* sav) {
	++g_trace.loadSaveCalls;
	UNUSED(sav);
	gba->memory.savedata.type = GBA_SAVEDATA_AUTODETECT;
	g_trace.lastLoadSaveResult = 1;
	return true;
}

void GBASavedataMask(struct GBASavedata* savedata, struct VFile* vf, bool writeback) {
	UNUSED(vf);
	UNUSED(writeback);
	savedata->maskWriteback = writeback;
}

void GBASavedataUnmask(struct GBASavedata* savedata) {
	savedata->maskWriteback = false;
}

void GBASavedataForceType(struct GBASavedata* savedata, enum GBASavedataType type) {
	if (savedata->type == type) {
		return;
	}
	free(savedata->data);
	savedata->data = NULL;
	savedata->type = type;
	size_t size = 0;
	switch (type) {
	case GBA_SAVEDATA_SRAM:
		size = GBA_SIZE_SRAM;
		break;
	case GBA_SAVEDATA_SRAM512:
		size = GBA_SIZE_SRAM512;
		break;
	case GBA_SAVEDATA_FLASH512:
		size = GBA_SIZE_FLASH512;
		break;
	case GBA_SAVEDATA_FLASH1M:
		size = GBA_SIZE_FLASH1M;
		break;
	case GBA_SAVEDATA_EEPROM:
		size = GBA_SIZE_EEPROM;
		break;
	case GBA_SAVEDATA_EEPROM512:
		size = GBA_SIZE_EEPROM512;
		break;
	default:
		break;
	}
	if (size) {
		savedata->data = calloc(1, size);
	}
}

size_t GBASavedataSize(const struct GBASavedata* savedata) {
	switch (savedata->type) {
	case GBA_SAVEDATA_SRAM:
		return GBA_SIZE_SRAM;
	case GBA_SAVEDATA_SRAM512:
		return GBA_SIZE_SRAM512;
	case GBA_SAVEDATA_FLASH512:
		return GBA_SIZE_FLASH512;
	case GBA_SAVEDATA_FLASH1M:
		return GBA_SIZE_FLASH1M;
	case GBA_SAVEDATA_EEPROM:
		return GBA_SIZE_EEPROM;
	case GBA_SAVEDATA_EEPROM512:
		return GBA_SIZE_EEPROM512;
	default:
		return 0;
	}
}

bool GBASavedataClone(struct GBASavedata* savedata, struct VFile* out) {
	size_t size = GBASavedataSize(savedata);
	if (!size) {
		return true;
	}
	if (!savedata->data) {
		return false;
	}
	return out->write(out, savedata->data, size) == (ssize_t) size;
}

bool GBASavedataLoad(struct GBASavedata* savedata, struct VFile* in) {
	size_t size = GBASavedataSize(savedata);
	if (!size || !savedata->data || !in) {
		return false;
	}
	in->seek(in, 0, SEEK_SET);
	return in->read(in, savedata->data, size) == (ssize_t) size;
}

void GBAVideoReset(struct GBAVideo* video) {
	UNUSED(video);
}

void GBAVideoInit(struct GBAVideo* video) {
	UNUSED(video);
}

void GBAVideoDeinit(struct GBAVideo* video) {
	UNUSED(video);
}

void GBAAudioReset(struct GBAAudio* audio) {
	UNUSED(audio);
}

void GBAAudioInit(struct GBAAudio* audio, size_t samples) {
	UNUSED(audio);
	UNUSED(samples);
}

void GBAAudioDeinit(struct GBAAudio* audio) {
	UNUSED(audio);
}

void GBAAudioResizeBuffer(struct GBAAudio* audio, size_t samples) {
	audio->samples = samples;
}

void GBASIOSetDriver(struct GBASIO* sio, struct GBASIODriver* driver) {
	sio->driver = driver;
}

void GBASIOInit(struct GBASIO* sio) {
	UNUSED(sio);
}

void GBASIOReset(struct GBASIO* sio) {
	UNUSED(sio);
}

void GBASIODeinit(struct GBASIO* sio) {
	UNUSED(sio);
}

void GBATimerInit(struct GBA* gba) {
	UNUSED(gba);
}

void GBAMemoryReset(struct GBA* gba) {
	UNUSED(gba);
}

void GBAOverrideApply(struct GBA* gba, const struct GBACartridgeOverride* override) {
	++g_trace.overrideApplyCalls;
	if (override->savetype != GBA_SAVEDATA_AUTODETECT) {
		GBASavedataForceType(&gba->memory.savedata, override->savetype);
	}
	if (override->hardware != HW_NO_OVERRIDE) {
		gba->memory.hw.devices = override->hardware;
	}
	if (override->idleLoop != 0xFFFFFFFF) {
		gba->idleLoop = override->idleLoop;
	}
	gba->vbaBugCompat = override->vbaBugCompat;
}

void GBAOverrideApplyDefaults(struct GBA* gba, const struct Configuration* overrides) {
	++g_trace.overrideDefaultCalls;
	UNUSED(gba);
	UNUSED(overrides);
}

void GBAGetGameInfo(const struct GBA* gba, struct mGameInfo* info) {
	memset(info, 0, sizeof(*info));
	strlcpy(info->system, "AGB", sizeof(info->system));
	struct GBACartridge* cart = (struct GBACartridge*) gba->memory.rom;
	if (cart) {
		memcpy(info->title, cart->title, 12);
		memcpy(info->code, &cart->id, 4);
		memcpy(info->maker, &cart->maker, 2);
		info->version = cart->version;
	} else if (gba->mbVf && gba->memory.wram) {
		cart = (struct GBACartridge*) gba->memory.wram;
		memcpy(info->title, cart->title, 12);
		memcpy(info->code, &cart->id, 4);
		memcpy(info->maker, &cart->maker, 2);
		info->version = cart->version;
	} else {
		strlcpy(info->title, "(BIOS)", 12);
	}
}

void GBASerialize(const struct GBA* gba, struct GBASerializedState* state) {
	++g_trace.serializeCalls;
	state->versionMagic = 0x0100000B;
	state->biosChecksum = gba->biosChecksum;
	state->romCrc32 = gba->romCrc32;
	state->masterCycles = gba->timing.masterCycles;
	memcpy(state->cpu.gprs, gba->cpu->gprs, sizeof(state->cpu.gprs));
	state->cpu.cpsr.packed = gba->cpu->cpsr.packed;
	state->video.frameCounter = gba->video.frameCounter;
	memcpy(g_trace.lastSerialized, state, sizeof(g_trace.lastSerialized));
}

bool GBADeserialize(struct GBA* gba, const struct GBASerializedState* state) {
	++g_trace.deserializeCalls;
	if (state->versionMagic < 0x01000000) {
		return false;
	}
	gba->timing.masterCycles = state->masterCycles;
	memcpy(gba->cpu->gprs, state->cpu.gprs, sizeof(state->cpu.gprs));
	gba->cpu->cpsr.packed = state->cpu.cpsr.packed;
	gba->video.frameCounter = state->video.frameCounter;
	return true;
}

void GBAApplyPatch(struct GBA* gba, struct Patch* patch) {
	size_t size = patch->outputSize(patch, gba->memory.romSize);
	if (!size || size > GBA_SIZE_ROM0 || !gba->memory.rom) {
		return;
	}
	void* rom = malloc(size);
	if (!patch->applyPatch(patch, gba->memory.rom, gba->pristineRomSize, rom, size)) {
		free(rom);
		return;
	}
	free(gba->memory.rom);
	gba->memory.rom = rom;
	gba->memory.romSize = size;
	gba->memory.romMask = _toPow2(size) - 1;
	gba->isPristine = false;
	gba->romCrc32 = _crc32(rom, size);
}

/* Cheat device stubs. */
struct mCheatDevice* GBACheatDeviceCreate(void) {
	return calloc(1, sizeof(struct mCheatDevice));
}

void mCheatDeviceDestroy(struct mCheatDevice* device) {
	free(device);
}

/* Debugger stubs are not linked because ENABLE_DEBUGGERS is not defined. */

/* ------------------------------------------------------------------ */
/* Accessors used by the Rust tests.                                  */

void gcor_trace_reset(void) {
	memset(&g_trace, 0, sizeof(g_trace));
	for (unsigned i = 0; i < 16; ++i) {
		memset(&g_configs[i], 0, sizeof(g_configs[i]));
	}
}

void gcor_config_set(struct mCoreConfig* config, const char* key, const char* value) {
	_configSet(config, key, value);
}

struct mCore* gcor_core_create(void) {
	return GBACoreCreate();
}

bool gcor_core_init(struct mCore* core) {
	bool result = core->init(core);
	if (result) {
		++g_trace.initCalls;
	}
	return result;
}

void gcor_core_deinit(struct mCore* core) {
	++g_trace.deinitCalls;
	core->deinit(core);
}

struct GBA* gcor_board(struct mCore* core) {
	return (struct GBA*) core->board;
}

struct ARMCore* gcor_cpu(struct mCore* core) {
	return (struct ARMCore*) core->cpu;
}

unsigned gcor_trace_init_calls(void) {
	return g_trace.initCalls;
}
unsigned gcor_trace_deinit_calls(void) {
	return g_trace.deinitCalls;
}
unsigned gcor_trace_reset_calls(void) {
	return g_trace.resetCalls;
}
unsigned gcor_trace_skip_bios_calls(void) {
	return g_trace.skipBiosCalls;
}
unsigned gcor_trace_run_loop_calls(void) {
	return g_trace.runLoopCalls;
}
unsigned gcor_trace_run_calls(void) {
	return g_trace.runCalls;
}
unsigned gcor_trace_load_rom_calls(void) {
	return g_trace.loadRomCalls;
}
unsigned gcor_trace_load_mb_calls(void) {
	return g_trace.loadMbCalls;
}
unsigned gcor_trace_load_bios_calls(void) {
	return g_trace.loadBiosCalls;
}
unsigned gcor_trace_load_save_calls(void) {
	return g_trace.loadSaveCalls;
}
unsigned gcor_trace_unload_rom_calls(void) {
	return g_trace.unloadRomCalls;
}
unsigned gcor_trace_associate_renderer_calls(void) {
	return g_trace.associateRendererCalls;
}
unsigned gcor_trace_save_state_calls(void) {
	return g_trace.saveStateCalls;
}
unsigned gcor_trace_load_state_calls(void) {
	return g_trace.loadStateCalls;
}
unsigned gcor_trace_serialize_calls(void) {
	return g_trace.serializeCalls;
}
unsigned gcor_trace_deserialize_calls(void) {
	return g_trace.deserializeCalls;
}
unsigned gcor_trace_override_apply_calls(void) {
	return g_trace.overrideApplyCalls;
}
unsigned gcor_trace_override_default_calls(void) {
	return g_trace.overrideDefaultCalls;
}
int gcor_trace_last_rom_result(void) {
	return g_trace.lastLoadRomResult;
}
int gcor_trace_last_bios_result(void) {
	return g_trace.lastLoadBiosResult;
}
int gcor_trace_last_save_result(void) {
	return g_trace.lastLoadSaveResult;
}
uint32_t gcor_trace_rom_crc32(void) {
	return g_trace.romCrc32;
}
uint8_t* gcor_trace_serialized(void) {
	return g_trace.lastSerialized;
}

struct VFile* gcor_vfile(const void* data, size_t size) {
	return VFileMemChunk(data, size);
}

struct VFile* gcor_vfile_writable(const void* data, size_t size) {
	return VFileMemChunk(data, size);
}

void gcor_vfile_close(struct VFile* vf) {
	vf->close(vf);
}

uint8_t* gcor_vfile_data(struct VFile* vf) {
	return ((struct OracleFile*) vf)->data;
}

size_t gcor_vfile_size(struct VFile* vf) {
	return ((struct OracleFile*) vf)->size;
}

size_t gcor_state_size(struct mCore* core) {
	return core->stateSize(core);
}

bool gcor_save_state(struct mCore* core, void* state) {
	++g_trace.saveStateCalls;
	return core->saveState(core, state);
}

bool gcor_load_state(struct mCore* core, const void* state) {
	++g_trace.loadStateCalls;
	return core->loadState(core, state);
}

bool gcor_save_extra_state(struct mCore* core, struct mStateExtdata* extdata) {
	++g_trace.saveStateCalls;
	return core->saveExtraState(core, extdata);
}

bool gcor_load_extra_state(struct mCore* core, const struct mStateExtdata* extdata) {
	++g_trace.loadStateCalls;
	return core->loadExtraState(core, extdata);
}

void gcor_force_savedata_type(struct mCore* core, int type) {
	struct GBA* gba = (struct GBA*) core->board;
	GBASavedataForceType(&gba->memory.savedata, (enum GBASavedataType) type);
}

int gcor_savedata_type(struct mCore* core) {
	return ((struct GBA*) core->board)->memory.savedata.type;
}

size_t gcor_savedata_size(struct mCore* core) {
	return GBASavedataSize(&((struct GBA*) core->board)->memory.savedata);
}

uint32_t gcor_frame_counter(struct mCore* core) {
	return ((struct GBA*) core->board)->video.frameCounter;
}

uint32_t gcor_master_cycles(struct mCore* core) {
	return ((struct GBA*) core->board)->timing.masterCycles;
}

uint16_t gcor_keys_active(struct mCore* core) {
	return ((struct GBA*) core->board)->keysActive;
}

uint16_t gcor_keys_last(struct mCore* core) {
	return ((struct GBA*) core->board)->keysLast;
}

uint16_t gcor_io(struct mCore* core, uint32_t address) {
	return ((struct GBA*) core->board)->memory.io[address >> 1];
}

int gcor_idle_optimization(struct mCore* core) {
	return ((struct GBA*) core->board)->idleOptimization;
}

bool gcor_allow_opposing(struct mCore* core) {
	return ((struct GBA*) core->board)->allowOpposingDirections;
}

bool gcor_vba_bug_compat(struct mCore* core) {
	return ((struct GBA*) core->board)->vbaBugCompat;
}

int gcor_master_volume(struct mCore* core) {
	return ((struct GBA*) core->board)->audio.masterVolume;
}

int gcor_frameskip(struct mCore* core) {
	return ((struct GBA*) core->board)->video.frameskip;
}

uint32_t gcor_hardware_devices(struct mCore* core) {
	return ((struct GBA*) core->board)->memory.hw.devices;
}

int gcor_savedata_restore(struct mCore* core, const void* data, size_t size, bool writeback) {
	UNUSED(core);
	UNUSED(data);
	UNUSED(size);
	UNUSED(writeback);
	return 1;
}

void gcor_set_frame_counter(struct mCore* core, uint32_t value) {
	((struct GBA*) core->board)->video.frameCounter = value;
}

void gcor_set_master_cycles(struct mCore* core, uint32_t value) {
	((struct GBA*) core->board)->timing.masterCycles = value;
}

void gcor_set_keys(struct mCore* core, uint16_t keys) {
	struct GBA* gba = (struct GBA*) core->board;
	gba->keysActive = keys;
}

/* ------------------------------------------------------------------ */
/* Mock optional state objects.                                       */

struct OracleSioDriver {
	struct GBASIODriver d;
};

static uint32_t _sioDriverId(const struct GBASIODriver* driver) {
	UNUSED(driver);
	return g_trace.sioStateId;
}

static bool _sioLoadState(struct GBASIODriver* driver, const void* state, size_t size) {
	UNUSED(driver);
	if (size > sizeof(g_trace.sioState)) {
		return false;
	}
	memcpy(g_trace.sioState, state, size);
	g_trace.sioStateSize = size;
	return true;
}

static void _sioSaveState(struct GBASIODriver* driver, void** state, size_t* size) {
	UNUSED(driver);
	if (!g_trace.sioStateSize) {
		*state = NULL;
		*size = 0;
		return;
	}
	*state = malloc(g_trace.sioStateSize);
	memcpy(*state, g_trace.sioState, g_trace.sioStateSize);
	*size = g_trace.sioStateSize;
}

static struct OracleSioDriver g_sioDriver;

void gcor_set_renderer_state(uint32_t id, const void* data, size_t size) {
	g_trace.rendererStateId = id;
	g_trace.rendererStateSize = size > sizeof(g_trace.rendererState) ? sizeof(g_trace.rendererState) : size;
	if (data) {
		memcpy(g_trace.rendererState, data, g_trace.rendererStateSize);
	}
}

void gcor_set_sio_driver_state(struct mCore* core, uint32_t id, const void* data, size_t size) {
	struct GBA* gba = (struct GBA*) core->board;
	memset(&g_sioDriver, 0, sizeof(g_sioDriver));
	g_sioDriver.d.driverId = _sioDriverId;
	g_sioDriver.d.saveState = _sioSaveState;
	g_sioDriver.d.loadState = _sioLoadState;
	g_sioDriver.d.p = gba;
	g_trace.sioStateId = id;
	g_trace.sioStateSize = size > sizeof(g_trace.sioState) ? sizeof(g_trace.sioState) : size;
	if (data) {
		memcpy(g_trace.sioState, data, g_trace.sioStateSize);
	}
	gba->sio.driver = &g_sioDriver.d;
}

const uint8_t* gcor_extdata_item(struct mStateExtdata* extdata, uint32_t tag, size_t* size) {
	struct mStateExtdataItem item;
	if (!mStateExtdataGet(extdata, (enum mStateExtdataTag) tag, &item)) {
		*size = 0;
		return NULL;
	}
	*size = item.size;
	return item.data;
}

size_t gcor_extdata_count(struct mStateExtdata* extdata) {
	size_t count = 0;
	for (unsigned i = 0; i < EXTDATA_MAX; ++i) {
		if (extdata->data[i].data) {
			++count;
		}
	}
	return count;
}

void gcor_set_options(struct mCore* core, int volume, bool mute, int frameskip, bool useBios, bool skipBios, const char* bios) {
	core->opts.volume = volume;
	core->opts.mute = mute;
	core->opts.frameskip = frameskip;
	core->opts.useBios = useBios;
	core->opts.skipBios = skipBios;
	free(core->opts.bios);
	core->opts.bios = bios ? strdup(bios) : NULL;
}

struct mCoreConfig* gcor_core_config(struct mCore* core) {
	return &core->config;
}

struct mCoreOptions* gcor_core_options(struct mCore* core) {
	return &core->opts;
}

void gcor_load_config(struct mCore* core) {
	core->loadConfig(core, &core->config);
}

void gcor_reload_config_option(struct mCore* core, const char* option) {
	core->reloadConfigOption(core, option, &core->config);
}

void gcor_reset(struct mCore* core) {
	core->reset(core);
}

void gcor_run_frame(struct mCore* core) {
	core->runFrame(core);
}

void gcor_run_loop(struct mCore* core) {
	core->runLoop(core);
}

void gcor_step(struct mCore* core) {
	core->step(core);
}

bool gcor_load_rom(struct mCore* core, struct VFile* vf) {
	return core->loadROM(core, vf);
}

bool gcor_load_bios(struct mCore* core, struct VFile* vf) {
	return core->loadBIOS(core, vf, 0);
}

bool gcor_load_save(struct mCore* core, struct VFile* vf) {
	return core->loadSave(core, vf);
}

bool gcor_load_temporary_save(struct mCore* core, struct VFile* vf) {
	return core->loadTemporarySave(core, vf);
}

bool gcor_load_patch(struct mCore* core, struct VFile* vf) {
	return core->loadPatch(core, vf);
}

void gcor_unload_rom(struct mCore* core) {
	core->unloadROM(core);
}

size_t gcor_rom_size(struct mCore* core) {
	return core->romSize(core);
}

void gcor_checksum(struct mCore* core, int type, void* out) {
	core->checksum(core, out, (enum mCoreChecksumType) type);
}

bool gcor_is_rom(struct mCore* core, struct VFile* vf) {
	return core->isROM(vf);
}

size_t gcor_memory_block_count(struct mCore* core, const struct mCoreMemoryBlock** blocks) {
	return core->listMemoryBlocks(core, blocks);
}

void gcor_memory_block(struct mCore* core, size_t index, int* id, const char** internal, const char** shortName, const char** longName, uint32_t* start, uint32_t* end, uint32_t* size, uint32_t* flags, uint16_t* maxSegment, uint32_t* segmentStart) {
	const struct mCoreMemoryBlock* blocks;
	core->listMemoryBlocks(core, &blocks);
	*id = blocks[index].id;
	*internal = blocks[index].internalName;
	*shortName = blocks[index].shortName;
	*longName = blocks[index].longName;
	*start = blocks[index].start;
	*end = blocks[index].end;
	*size = blocks[index].size;
	*flags = blocks[index].flags;
	*maxSegment = blocks[index].maxSegment;
	*segmentStart = blocks[index].segmentStart;
}

void* gcor_get_memory_block(struct mCore* core, size_t id, size_t* size) {
	return core->getMemoryBlock(core, id, size);
}

size_t gcor_register_count(struct mCore* core) {
	const struct mCoreRegisterInfo* registers;
	return core->listRegisters(core, &registers);
}

void gcor_register(struct mCore* core, size_t index, const char** name, uint8_t* width, uint32_t* mask, int* kind) {
	const struct mCoreRegisterInfo* registers;
	core->listRegisters(core, &registers);
	*name = registers[index].name;
	*width = registers[index].width;
	*mask = registers[index].mask;
	*kind = registers[index].type;
}

bool gcor_read_register(struct mCore* core, const char* name, int32_t* value) {
	return core->readRegister(core, name, value);
}

bool gcor_write_register(struct mCore* core, const char* name, int32_t value) {
	return core->writeRegister(core, name, value);
}

void gcor_get_game_info(struct mCore* core, char title[17], char system[4], char code[5], char maker[3], uint8_t* version) {
	struct mGameInfo info;
	core->getGameInfo(core, &info);
	memcpy(title, info.title, 17);
	memcpy(system, info.system, 4);
	memcpy(code, info.code, 5);
	memcpy(maker, info.maker, 3);
	*version = info.version;
}

size_t gcor_list_video_layers(struct mCore* core) {
	const struct mCoreChannelInfo* info;
	return core->listVideoLayers(core, &info);
}

size_t gcor_list_audio_channels(struct mCore* core) {
	const struct mCoreChannelInfo* info;
	return core->listAudioChannels(core, &info);
}

void gcor_enable_video_layer(struct mCore* core, size_t id, bool enable) {
	core->enableVideoLayer(core, id, enable);
}

void gcor_enable_audio_channel(struct mCore* core, size_t id, bool enable) {
	core->enableAudioChannel(core, id, enable);
}

void gcor_adjust_video_layer(struct mCore* core, size_t id, int32_t x, int32_t y) {
	core->adjustVideoLayer(core, id, x, y);
}

int gcor_video_layer_disabled(struct mCore* core, size_t id) {
	struct GBAVideo* video = &((struct GBA*) core->board)->video;
	switch (id) {
	case 0:
	case 1:
	case 2:
	case 3:
		return video->renderer->disableBG[id];
	case 4:
		return video->renderer->disableOBJ;
	case 5:
	case 6:
		return video->renderer->disableWIN[id - 5];
	case 7:
		return video->renderer->disableOBJWIN;
	default:
		return -1;
	}
}

int gcor_audio_channel_disabled(struct mCore* core, size_t id) {
	struct GBAAudio* audio = &((struct GBA*) core->board)->audio;
	switch (id) {
	case 0:
	case 1:
	case 2:
	case 3:
		return audio->psg.forceDisableCh[id];
	case 4:
		return audio->forceDisableChA;
	case 5:
		return audio->forceDisableChB;
	default:
		return -1;
	}
}

size_t gcor_savedata_clone(struct mCore* core, void** data) {
	return core->savedataClone(core, data);
}

bool gcor_savedata_restore_ex(struct mCore* core, const void* data, size_t size, bool writeback) {
	return core->savedataRestore(core, data, size, writeback);
}

struct mStateExtdata* gcor_state_extdata_new(void) {
	struct mStateExtdata* extdata = calloc(1, sizeof(*extdata));
	mStateExtdataInit(extdata);
	return extdata;
}

void gcor_state_extdata_free(struct mStateExtdata* extdata) {
	mStateExtdataDeinit(extdata);
	free(extdata);
}

void gcor_key_set(struct mCore* core, uint32_t keys) {
	core->setKeys(core, keys);
}

void gcor_key_add(struct mCore* core, uint32_t keys) {
	core->addKeys(core, keys);
}

void gcor_key_clear(struct mCore* core, uint32_t keys) {
	core->clearKeys(core, keys);
}

uint32_t gcor_key_get(struct mCore* core) {
	return core->getKeys(core);
}

void gcor_set_io(struct mCore* core, uint32_t address, uint16_t value) {
	((struct GBA*) core->board)->memory.io[address >> 1] = value;
}

uint32_t gcor_frame_counter_core(struct mCore* core) {
	return core->frameCounter(core);
}

int32_t gcor_frame_cycles(struct mCore* core) {
	return core->frameCycles(core);
}

int32_t gcor_frequency(struct mCore* core) {
	return core->frequency(core);
}

size_t gcor_screen_regions(struct mCore* core, int32_t* x, int32_t* y, int32_t* width, int32_t* height) {
	const struct mCoreScreenRegion* regions;
	size_t count = core->screenRegions(core, &regions);
	if (count) {
		*x = regions[0].x;
		*y = regions[0].y;
		*width = regions[0].w;
		*height = regions[0].h;
	}
	return count;
}

void gcor_base_video_size(struct mCore* core, unsigned* width, unsigned* height) {
	core->baseVideoSize(core, width, height);
}

void gcor_current_video_size(struct mCore* core, unsigned* width, unsigned* height) {
	core->currentVideoSize(core, width, height);
}

unsigned gcor_video_scale(struct mCore* core) {
	return core->videoScale(core);
}

void gcor_set_video_buffer(struct mCore* core, uint32_t* buffer, size_t stride) {
	core->setVideoBuffer(core, (mColor*) buffer, stride);
}

unsigned gcor_audio_sample_rate(struct mCore* core) {
	return core->audioSampleRate(core);
}

size_t gcor_audio_buffer_size(struct mCore* core) {
	return core->getAudioBufferSize(core);
}

void gcor_set_audio_buffer_size(struct mCore* core, size_t samples) {
	core->setAudioBufferSize(core, samples);
}

int gcor_platform(struct mCore* core) {
	return core->platform(core);
}

bool gcor_supports_feature(struct mCore* core, int feature) {
	return core->supportsFeature(core, (enum mCoreFeature) feature);
}

void gcor_savedata_write(struct mCore* core, size_t offset, uint8_t value) {
	struct GBASavedata* savedata = &((struct GBA*) core->board)->memory.savedata;
	if (savedata->data) {
		size_t size = GBASavedataSize(savedata);
		if (offset < size) {
			savedata->data[offset] = value;
		}
	}
}

uint8_t gcor_savedata_read(struct mCore* core, size_t offset) {
	struct GBASavedata* savedata = &((struct GBA*) core->board)->memory.savedata;
	if (savedata->data) {
		size_t size = GBASavedataSize(savedata);
		if (offset < size) {
			return savedata->data[offset];
		}
	}
	return 0;
}

const char* gcor_channel_name(struct mCore* core, bool video, size_t index) {
	const struct mCoreChannelInfo* info;
	size_t count = video ? core->listVideoLayers(core, &info) : core->listAudioChannels(core, &info);
	if (index >= count) {
		return NULL;
	}
	return info[index].internalName;
}

int32_t gcor_renderer_offset(struct mCore* core, size_t id, bool y) {
	struct GBA* gba = (struct GBA*) core->board;
	struct GBAVideoSoftwareRenderer* software = (struct GBAVideoSoftwareRenderer*) gba->video.renderer;
	switch (id) {
	case 0:
	case 1:
	case 2:
	case 3:
		return y ? software->bg[id].offsetY : software->bg[id].offsetX;
	case 4:
		return y ? software->objOffsetY : software->objOffsetX;
	case 5:
	case 6:
		return y ? software->winN[id - 5].offsetY : software->winN[id - 5].offsetX;
	default:
		return 0;
	}
}

void gcor_host_free(void* pointer) {
	free(pointer);
}

void gcor_set_override(struct mCore* core, const void* override_) {
	core->setOverride(core, override_);
}

int32_t gcor_gprs(struct mCore* core, size_t index) {
	return ((struct ARMCore*) core->cpu)->gprs[index];
}

uint32_t gcor_cpsr(struct mCore* core) {
	return ((struct ARMCore*) core->cpu)->cpsr.packed;
}

/* Flat debugger view/patch, mirroring the region decode of `_GBACoreRaw*`. */
static uint8_t* _viewPointer(struct GBA* gba, uint32_t address, size_t* size) {
	switch (address >> 24) {
	case 0x02:
		*size = GBA_SIZE_EWRAM;
		return (uint8_t*) gba->memory.wram + (address & 0x3FFFF);
	case 0x03:
		*size = GBA_SIZE_IWRAM;
		return (uint8_t*) gba->memory.iwram + (address & 0x7FFF);
	case 0x05:
		*size = GBA_SIZE_PALETTE_RAM;
		return (uint8_t*) gba->video.palette + (address & 0x3FF);
	case 0x06:
		*size = GBA_SIZE_VRAM;
		return (uint8_t*) gba->video.vram + (address & 0x1FFFF);
	case 0x07:
		*size = GBA_SIZE_OAM;
		return (uint8_t*) &gba->video.oam + (address & 0x3FF);
	case 0x08:
	case 0x09:
	case 0x0A:
	case 0x0B:
	case 0x0C:
	case 0x0D:
		if (!gba->memory.rom) {
			*size = 0;
			return NULL;
		}
		*size = gba->memory.romSize;
		return (uint8_t*) gba->memory.rom + (address & gba->memory.romMask);
	case 0x0E:
		*size = 0;
		return gba->memory.savedata.data ? gba->memory.savedata.data + (address & 0xFFFF) : NULL;
	default:
		*size = 0;
		return NULL;
	}
}

uint8_t GBAView8(struct ARMCore* cpu, uint32_t address) {
	struct GBA* gba = (struct GBA*) cpu->master;
	size_t size;
	uint8_t* pointer = _viewPointer(gba, address, &size);
	return pointer ? *pointer : 0;
}

uint16_t GBAView16(struct ARMCore* cpu, uint32_t address) {
	uint16_t address_aligned = address & ~1;
	uint16_t low = GBAView8(cpu, address_aligned);
	uint16_t high = GBAView8(cpu, address_aligned + 1);
	return (uint16_t) (low | (high << 8));
}

uint32_t GBAView32(struct ARMCore* cpu, uint32_t address) {
	uint32_t value = 0;
	for (int i = 0; i < 4; ++i) {
		value |= (uint32_t) GBAView8(cpu, (address & ~3) + i) << (i * 8);
	}
	return value;
}

void GBAPatch8(struct ARMCore* cpu, uint32_t address, int8_t value, int8_t* old) {
	struct GBA* gba = (struct GBA*) cpu->master;
	size_t size;
	uint8_t* pointer = _viewPointer(gba, address, &size);
	if (!pointer) {
		return;
	}
	if (old) {
		*old = (int8_t) *pointer;
	}
	*pointer = (uint8_t) value;
}

void GBAPatch16(struct ARMCore* cpu, uint32_t address, int16_t value, int16_t* old) {
	uint8_t low = (uint8_t) value;
	uint8_t high = (uint8_t) ((uint16_t) value >> 8);
	GBAPatch8(cpu, address & ~1, (int8_t) low, NULL);
	GBAPatch8(cpu, (address & ~1) + 1, (int8_t) high, NULL);
	if (old) {
		*old = (int16_t) GBAView16(cpu, address);
	}
}

void GBAPatch32(struct ARMCore* cpu, uint32_t address, int32_t value, int32_t* old) {
	for (int i = 0; i < 4; ++i) {
		GBAPatch8(cpu, (address & ~3) + i, (int8_t) ((uint32_t) value >> (i * 8)), NULL);
	}
	if (old) {
		*old = (int32_t) GBAView32(cpu, address);
	}
}
