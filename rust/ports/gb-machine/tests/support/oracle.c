/* Differential-test oracle for the GB machine port.
 *
 * `src/gb/gb.c` is compiled unmodified together with every GB unit, the real SM83 core, the
 * real scheduler and the audio/circle buffers. This file supplies the machine around them:
 * a memory-backed `struct VFile`, a no-op `GBVideoRenderer`, the core callback vector, the
 * sync/audio seams, the cheat-set stubs and the allocator.
 *
 * `struct Oracle` embeds `struct GB` as its first member, so `cpu->master` (which gb.c casts
 * straight back to `struct GB*`) reaches the surrounding oracle state.
 */

#include <mgba/core/cheats.h>
#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/sync.h>
#include <mgba/core/timing.h>
#include <mgba/gb/interface.h>
#include <mgba/internal/gb/gb.h>
#include <mgba/internal/gb/memory.h>
#include <mgba/internal/gb/video.h>
#include <mgba/internal/sm83/sm83.h>
#include <mgba-util/common.h>
#include <mgba-util/vfs.h>

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_CALLBACK_CAPACITY 8

struct Oracle;

struct OracleFile {
	struct VFile d;
	uint8_t* data;
	size_t size;
	size_t position;
	bool owned;
};

struct OracleRenderer {
	struct GBVideoRenderer d;
	uint8_t* sgbCharRam;
	uint8_t* sgbMapRam;
	uint8_t* sgbPalRam;
	uint8_t* sgbAttributeFiles;
	uint8_t* sgbAttributes;
};

struct Oracle {
	struct GB gb;
	struct SM83Core cpu;
	struct OracleRenderer renderer;
	struct mCoreSync sync;
	struct mCoreCallbacks callbackStorage[ORACLE_CALLBACK_CAPACITY];
	struct mCoreCallbacks* callbacks[ORACLE_CALLBACK_CAPACITY];
	int16_t audioBuffer[0x4000 * 2];
	uint8_t keys;

	uint32_t frameStarted;
	uint32_t frameEnded;
	uint32_t keysRead;
	uint32_t sleepCalls;
	uint32_t shutdownCalls;
	uint32_t postFrames;
	uint32_t savedataUpdated;
};

struct OracleState {
	uint8_t a, f, b, c, d, e, h, l;
	uint16_t sp, pc;
	int32_t cycles;
	int32_t nextEvent;
	uint8_t executionState;
	int32_t tMultiplier;
	uint8_t halted;
	uint8_t irqPending;

	uint32_t model;
	uint32_t doubleSpeed;
	uint8_t ie;
	uint8_t ime;

	uint8_t io[GB_SIZE_IO];
	uint8_t hram[GB_SIZE_HRAM];
	uint8_t wram[GB_SIZE_WORKING_RAM];
	uint8_t vram[GB_SIZE_VRAM];
	uint8_t oam[GB_SIZE_OAM];
	uint8_t sram[0x20000];
	uint32_t sramSize;

	int32_t mbcType;
	int32_t currentBank;
	int32_t romSize;

	uint32_t timerInternalDiv;
	int32_t timerNextDiv;
	int32_t timaPeriod;
	int32_t timerUpdateWhen;
	int32_t timerIrqWhen;
	uint8_t timerUpdateScheduled;
	uint8_t timerIrqScheduled;

	int32_t videoLy;
	int32_t videoX;
	int32_t videoMode;
	int32_t videoStat;
	uint32_t frameCounter;
	int32_t videoModeWhen;
	int32_t videoFrameWhen;
	uint8_t videoModeScheduled;
	uint8_t videoFrameScheduled;
	uint16_t videoPalette[64];

	uint8_t audioEnable;
	int32_t audioFrame;
	int32_t audioSampleWhen;
	uint8_t audioSampleScheduled;

	int32_t sioPeriod;
	int32_t sioRemainingBits;
	int32_t sioNextEvent;
	int32_t sioWhen;
	uint8_t sioScheduled;

	int32_t masterCycles;
};

static struct Oracle* OracleOfGB(struct GB* gb) {
	return (struct Oracle*) gb;
}

/* ---- logging / allocator ---- */

int mLogGenerateCategory(const char* name, const char* id) {
	(void) name;
	(void) id;
	return 0;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

int _mLOG_CAT_GB = 0;

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size ? size : 1);
}

void mappedMemoryFree(void* memory, size_t size) {
	(void) size;
	free(memory);
}

size_t strlcpy(char* restrict dst, const char* restrict src, size_t dstsize) {
	size_t i = 0;
	for (; src[i] && dstsize > 1; ++i) {
		dst[i] = src[i];
		--dstsize;
	}
	if (dstsize) {
		dst[i] = '\0';
	}
	while (src[i]) {
		++i;
	}
	return i;
}

/* ---- VFile ---- */

static bool OracleFileClose(struct VFile* vf) {
	struct OracleFile* file = (struct OracleFile*) vf;
	if (file->owned) {
		free(file->data);
	}
	free(file);
	return true;
}

static off_t OracleFileSeek(struct VFile* vf, off_t offset, int whence) {
	struct OracleFile* file = (struct OracleFile*) vf;
	int64_t base = 0;
	switch (whence) {
	case SEEK_SET:
		base = 0;
		break;
	case SEEK_CUR:
		base = (int64_t) file->position;
		break;
	case SEEK_END:
		base = (int64_t) file->size;
		break;
	}
	int64_t target = base + offset;
	if (target < 0) {
		return -1;
	}
	file->position = (size_t) target;
	return (off_t) target;
}

static ssize_t OracleFileRead(struct VFile* vf, void* buffer, size_t size) {
	struct OracleFile* file = (struct OracleFile*) vf;
	size_t available = file->size - file->position;
	size_t count = available < size ? available : size;
	memcpy(buffer, file->data + file->position, count);
	file->position += count;
	return (ssize_t) count;
}

static ssize_t OracleFileWrite(struct VFile* vf, const void* buffer, size_t size) {
	struct OracleFile* file = (struct OracleFile*) vf;
	if (!file->owned) {
		return 0;
	}
	size_t end = file->position + size;
	if (end > file->size) {
		file->data = realloc(file->data, end);
		memset(file->data + file->size, 0, end - file->size);
		file->size = end;
	}
	memcpy(file->data + file->position, buffer, size);
	file->position = end;
	return (ssize_t) size;
}

static void* OracleFileMap(struct VFile* vf, size_t size, int flags) {
	struct OracleFile* file = (struct OracleFile*) vf;
	(void) size;
	(void) flags;
	return file->data;
}

static void OracleFileUnmap(struct VFile* vf, void* memory, size_t size) {
	(void) vf;
	(void) memory;
	(void) size;
}

static void OracleFileTruncate(struct VFile* vf, size_t size) {
	struct OracleFile* file = (struct OracleFile*) vf;
	if (!file->owned) {
		return;
	}
	if (size > file->size) {
		file->data = realloc(file->data, size);
		memset(file->data + file->size, 0, size - file->size);
	}
	file->size = size;
	if (file->position > size) {
		file->position = size;
	}
}

static ssize_t OracleFileSize(struct VFile* vf) {
	return (ssize_t) ((struct OracleFile*) vf)->size;
}

static bool OracleFileSync(struct VFile* vf, void* buffer, size_t size) {
	struct OracleFile* file = (struct OracleFile*) vf;
	if (!file->owned || size > file->size) {
		return false;
	}
	memcpy(file->data, buffer, size);
	return true;
}

static struct OracleFile* OracleFileCreate(const void* mem, size_t size, bool owned) {
	struct OracleFile* file = calloc(1, sizeof(*file));
	file->d.close = OracleFileClose;
	file->d.seek = OracleFileSeek;
	file->d.read = OracleFileRead;
	file->d.write = OracleFileWrite;
	file->d.map = OracleFileMap;
	file->d.unmap = OracleFileUnmap;
	file->d.truncate = OracleFileTruncate;
	file->d.size = OracleFileSize;
	file->d.sync = OracleFileSync;
	file->size = size;
	file->owned = owned;
	if (owned) {
		file->data = calloc(1, size ? size : 1);
		if (mem && size) {
			memcpy(file->data, mem, size);
		}
	} else {
		file->data = (uint8_t*) mem;
	}
	return file;
}

struct VFile* VFileMemChunk(const void* mem, size_t size) {
	struct OracleFile* file = OracleFileCreate(mem, size, true);
	return &file->d;
}

struct VFile* VFileFromMemory(void* mem, size_t size) {
	struct OracleFile* file = OracleFileCreate(mem, size, false);
	return &file->d;
}

struct VFile* VFileFromConstMemory(const void* mem, size_t size) {
	struct OracleFile* file = OracleFileCreate(mem, size, false);
	return &file->d;
}

/* ---- cache seams ---- */

void GBVideoCacheWriteVideoRegister(struct mCacheSet* cache, uint16_t address, uint8_t value) {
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

/* ---- core callbacks / sync ---- */

static struct Oracle* OracleOfSync(struct mCoreSync* sync) {
	return (struct Oracle*) ((uintptr_t) sync - offsetof(struct Oracle, sync));
}

void mCoreSyncPostFrame(struct mCoreSync* sync) {
	++OracleOfSync(sync)->postFrames;
}

bool mCoreSyncProduceAudio(struct mCoreSync* sync, const struct mAudioBuffer* buffer) {
	(void) sync;
	(void) buffer;
	return true;
}

void mCoreSyncLockAudio(struct mCoreSync* sync) {
	(void) sync;
}

void mCoreSyncUnlockAudio(struct mCoreSync* sync) {
	(void) sync;
}

void mCoreSyncConsumeAudio(struct mCoreSync* sync) {
	(void) sync;
}

void mCoreCallbacksListInit(struct mCoreCallbacksList* vector, size_t capacity) {
	vector->size = 0;
	vector->capacity = capacity ? capacity : 4;
	vector->vector = calloc(vector->capacity, sizeof(*vector->vector));
}

void mCoreCallbacksListDeinit(struct mCoreCallbacksList* vector) {
	free(vector->vector);
	vector->vector = NULL;
	vector->size = 0;
	vector->capacity = 0;
}

size_t mCoreCallbacksListSize(const struct mCoreCallbacksList* vector) {
	return vector->size;
}

struct mCoreCallbacks* mCoreCallbacksListGetPointer(struct mCoreCallbacksList* vector, size_t location) {
	return &vector->vector[location];
}

const struct mCoreCallbacks* mCoreCallbacksListGetConstPointer(
    const struct mCoreCallbacksList* vector, size_t location) {
	return &vector->vector[location];
}

struct mCoreCallbacks* mCoreCallbacksListAppend(struct mCoreCallbacksList* vector) {
	if (vector->size == vector->capacity) {
		vector->capacity *= 2;
		vector->vector = realloc(vector->vector, vector->capacity * sizeof(*vector->vector));
	}
	return &vector->vector[vector->size++];
}

/* ---- cheat stubs (gb.c references them even when no cheat device is attached) ---- */

size_t mCheatSetsSize(const struct mCheatSets* vector) {
	return vector->size;
}

struct mCheatSet** mCheatSetsGetPointer(struct mCheatSets* vector, size_t location) {
	return &vector->vector[location];
}

void mCheatRefresh(struct mCheatDevice* device, struct mCheatSet* cheats) {
	(void) device;
	(void) cheats;
}

/* ---- renderer ---- */

static void OracleRendererInit(struct GBVideoRenderer* renderer, enum GBModel model, bool borders) {
	(void) renderer;
	(void) model;
	(void) borders;
}

static void OracleRendererDeinit(struct GBVideoRenderer* renderer) {
	(void) renderer;
}

static uint8_t OracleRendererWriteVideoRegister(
    struct GBVideoRenderer* renderer, uint16_t address, uint8_t value) {
	(void) renderer;
	(void) address;
	return value;
}

static void OracleRendererWriteSGBPacket(struct GBVideoRenderer* renderer, uint8_t* data) {
	(void) renderer;
	(void) data;
}

static void OracleRendererWriteVRAM(struct GBVideoRenderer* renderer, uint16_t address) {
	(void) renderer;
	(void) address;
}

static void OracleRendererWritePalette(
    struct GBVideoRenderer* renderer, int index, uint16_t value) {
	(void) renderer;
	(void) index;
	(void) value;
}

static void OracleRendererWriteOAM(struct GBVideoRenderer* renderer, uint16_t oam) {
	(void) renderer;
	(void) oam;
}

static void OracleRendererDrawRange(
    struct GBVideoRenderer* renderer, int startX, int endX, int y) {
	(void) renderer;
	(void) startX;
	(void) endX;
	(void) y;
}

static void OracleRendererFinishScanline(struct GBVideoRenderer* renderer, int y) {
	(void) renderer;
	(void) y;
}

static void OracleRendererFinishFrame(struct GBVideoRenderer* renderer) {
	(void) renderer;
}

static void OracleRendererEnableSGBBorder(struct GBVideoRenderer* renderer, bool enable) {
	(void) renderer;
	(void) enable;
}

static void OracleRendererGetPixels(
    struct GBVideoRenderer* renderer, size_t* stride, const void** pixels) {
	(void) renderer;
	*stride = 0;
	*pixels = NULL;
}

static void OracleRendererPutPixels(
    struct GBVideoRenderer* renderer, size_t stride, const void* pixels) {
	(void) renderer;
	(void) stride;
	(void) pixels;
}

static void OracleRendererInstall(struct OracleRenderer* renderer) {
	memset(renderer, 0, sizeof(*renderer));
	renderer->d.init = OracleRendererInit;
	renderer->d.deinit = OracleRendererDeinit;
	renderer->d.writeVideoRegister = OracleRendererWriteVideoRegister;
	renderer->d.writeSGBPacket = OracleRendererWriteSGBPacket;
	renderer->d.writeVRAM = OracleRendererWriteVRAM;
	renderer->d.writePalette = OracleRendererWritePalette;
	renderer->d.writeOAM = OracleRendererWriteOAM;
	renderer->d.drawRange = OracleRendererDrawRange;
	renderer->d.finishScanline = OracleRendererFinishScanline;
	renderer->d.finishFrame = OracleRendererFinishFrame;
	renderer->d.enableSGBBorder = OracleRendererEnableSGBBorder;
	renderer->d.getPixels = OracleRendererGetPixels;
	renderer->d.putPixels = OracleRendererPutPixels;
}

/* ---- core callback recording ---- */

static void OracleFrameStarted(void* context) {
	++((struct Oracle*) context)->frameStarted;
}

static void OracleFrameEnded(void* context) {
	++((struct Oracle*) context)->frameEnded;
}

static void OracleKeysRead(void* context) {
	++((struct Oracle*) context)->keysRead;
}

static void OracleSleep(void* context) {
	++((struct Oracle*) context)->sleepCalls;
}

static void OracleShutdown(void* context) {
	++((struct Oracle*) context)->shutdownCalls;
}

static void OracleSavedataUpdated(void* context) {
	++((struct Oracle*) context)->savedataUpdated;
}

/* ---- oracle entry points ---- */

struct Oracle* oracle_create(uint32_t model) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	GBCreate(&oracle->gb);
	SM83SetComponents(&oracle->cpu, &oracle->gb.d, 0, NULL);
	SM83Init(&oracle->cpu);
	OracleRendererInstall(&oracle->renderer);
	oracle->gb.video.renderer = &oracle->renderer.d;
	oracle->gb.model = (enum GBModel) model;
	oracle->gb.keySource = &oracle->keys;
	oracle->gb.sync = &oracle->sync;
	oracle->keys = 0xFF;
	memset(oracle->callbackStorage, 0, sizeof(oracle->callbackStorage));
	struct mCoreCallbacks callbacks = {
		.context = oracle,
		.videoFrameStarted = OracleFrameStarted,
		.videoFrameEnded = OracleFrameEnded,
		.keysRead = OracleKeysRead,
		.sleep = OracleSleep,
		.shutdown = OracleShutdown,
		.savedataUpdated = OracleSavedataUpdated,
	};
	*mCoreCallbacksListAppend(&oracle->gb.coreCallbacks) = callbacks;
	return oracle;
}

void oracle_destroy(struct Oracle* oracle) {
	GBDestroy(&oracle->gb);
	free(oracle->renderer.sgbCharRam);
	free(oracle->renderer.sgbMapRam);
	free(oracle->renderer.sgbPalRam);
	free(oracle->renderer.sgbAttributeFiles);
	free(oracle->renderer.sgbAttributes);
	free(oracle);
}

int oracle_load_rom(struct Oracle* oracle, const uint8_t* data, size_t size) {
	return GBLoadROM(&oracle->gb, VFileMemChunk(data, size)) ? 1 : 0;
}

int oracle_load_bios(struct Oracle* oracle, const uint8_t* data, size_t size) {
	struct VFile* vf = VFileMemChunk(data, size);
	if (!GBIsBIOS(vf)) {
		vf->close(vf);
		return 0;
	}
	GBLoadBIOS(&oracle->gb, vf);
	return 1;
}

void oracle_set_model(struct Oracle* oracle, uint32_t model) {
	oracle->gb.model = (enum GBModel) model;
}

void oracle_set_keys(struct Oracle* oracle, uint8_t keys) {
	oracle->keys = keys;
}

void oracle_reset(struct Oracle* oracle) {
	SM83Reset(&oracle->cpu);
}

void oracle_run_frame(struct Oracle* oracle) {
	uint32_t frame = oracle->gb.video.frameCounter;
	while (oracle->gb.video.frameCounter == frame) {
		SM83Run(&oracle->cpu);
	}
}

void oracle_step(struct Oracle* oracle) {
	do {
		SM83Tick(&oracle->cpu);
	} while (oracle->cpu.executionState != SM83_CORE_FETCH);
}

uint32_t oracle_frame_counter(const struct Oracle* oracle) {
	return oracle->gb.video.frameCounter;
}

int32_t oracle_current_time(const struct Oracle* oracle) {
	return mTimingCurrentTime(&oracle->gb.timing);
}

uint32_t oracle_frame_started(const struct Oracle* oracle) {
	return oracle->frameStarted;
}

uint32_t oracle_frame_ended(const struct Oracle* oracle) {
	return oracle->frameEnded;
}

uint32_t oracle_post_frames(const struct Oracle* oracle) {
	return oracle->postFrames;
}

uint32_t oracle_keys_read(const struct Oracle* oracle) {
	return oracle->keysRead;
}

void oracle_state(const struct Oracle* oracle, struct OracleState* out) {
	const struct GB* gb = &oracle->gb;
	const struct SM83Core* cpu = &oracle->cpu;
	memset(out, 0, sizeof(*out));
	out->a = cpu->a;
	out->f = cpu->f.packed;
	out->b = cpu->b;
	out->c = cpu->c;
	out->d = cpu->d;
	out->e = cpu->e;
	out->h = cpu->h;
	out->l = cpu->l;
	out->sp = cpu->sp;
	out->pc = cpu->pc;
	out->cycles = cpu->cycles;
	out->nextEvent = cpu->nextEvent;
	out->executionState = cpu->executionState;
	out->tMultiplier = cpu->tMultiplier;
	out->halted = cpu->halted;
	out->irqPending = cpu->irqPending;
	out->model = gb->model;
	out->doubleSpeed = gb->doubleSpeed;
	out->ie = gb->memory.ie;
	out->ime = gb->memory.ime;
	memcpy(out->io, gb->memory.io, GB_SIZE_IO);
	memcpy(out->hram, gb->memory.hram, GB_SIZE_HRAM);
	if (gb->memory.wram) {
		memcpy(out->wram, gb->memory.wram, GB_SIZE_WORKING_RAM);
	}
	memcpy(out->vram, gb->video.vram, GB_SIZE_VRAM);
	memcpy(out->oam, gb->video.oam.raw, GB_SIZE_OAM);
	out->sramSize = gb->sramSize;
	if (gb->memory.sram && gb->sramSize && gb->sramSize <= sizeof(out->sram)) {
		memcpy(out->sram, gb->memory.sram, gb->sramSize);
	}
	out->mbcType = gb->memory.mbcType;
	out->currentBank = gb->memory.currentBank;
	out->romSize = (int32_t) gb->memory.romSize;
	out->timerInternalDiv = gb->timer.internalDiv;
	out->timerNextDiv = gb->timer.nextDiv;
	out->timaPeriod = (int32_t) gb->timer.timaPeriod;
	out->timerUpdateScheduled = mTimingIsScheduled(&gb->timing, &gb->timer.event);
	out->timerIrqScheduled = mTimingIsScheduled(&gb->timing, &gb->timer.irq);
	out->timerUpdateWhen = out->timerUpdateScheduled ? gb->timer.event.when : 0;
	out->timerIrqWhen = out->timerIrqScheduled ? gb->timer.irq.when : 0;
	out->videoLy = gb->video.ly;
	out->videoX = gb->video.x;
	out->videoMode = gb->video.mode;
	out->videoStat = gb->video.stat;
	out->frameCounter = gb->video.frameCounter;
	out->videoModeScheduled = mTimingIsScheduled(&gb->timing, &gb->video.modeEvent);
	out->videoFrameScheduled = mTimingIsScheduled(&gb->timing, &gb->video.frameEvent);
	out->videoModeWhen = out->videoModeScheduled ? gb->video.modeEvent.when : 0;
	out->videoFrameWhen = out->videoFrameScheduled ? gb->video.frameEvent.when : 0;
	memcpy(out->videoPalette, gb->video.palette, sizeof(out->videoPalette));
	out->audioEnable = gb->audio.enable;
	out->audioFrame = gb->audio.frame;
	out->audioSampleScheduled = mTimingIsScheduled(&gb->timing, &gb->audio.sampleEvent);
	out->audioSampleWhen = out->audioSampleScheduled ? gb->audio.sampleEvent.when : 0;
	out->sioPeriod = gb->sio.period;
	out->sioRemainingBits = gb->sio.remainingBits;
	out->sioNextEvent = gb->sio.nextEvent;
	out->sioScheduled = mTimingIsScheduled(&gb->timing, &gb->sio.event);
	out->sioWhen = out->sioScheduled ? gb->sio.event.when : 0;
	out->masterCycles = (int32_t) gb->timing.masterCycles;
}
