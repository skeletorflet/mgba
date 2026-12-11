/* Differential-test oracle for the GB video port.
 *
 * `src/gb/video.c` is compiled unmodified against the real mGBA headers, together with the real
 * `mTiming` scheduler from `src/core/timing.c`. This file supplies the machine around it:
 *
 *  - a zeroed `struct GB` plus an `SM83Core`, with the I/O page, VRAM/OAM storage, model,
 *    double-speed latch and SGB controller registers;
 *  - the external hooks `video.c` calls (`GBUpdateIRQs`, `GBFrameStarted`/`GBFrameEnded`,
 *    `GBInterrupt`, `mCoreSyncPostFrame`), which only count calls;
 *  - the SGB HDMA trigger and the cache/memory/logging symbols the file references;
 *  - a logging `GBVideoRenderer` with the same callbacks as the Rust test renderer.
 *
 * `struct Oracle` starts with `struct GB`, so callbacks receiving a `GB*` recover the oracle with
 * a plain cast. Concurrent tests share no state.
 */

#include <mgba/core/cache-set.h>
#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/sync.h>
#include <mgba/core/timing.h>
#include <mgba/gb/interface.h>
#include <mgba/internal/gb/gb.h>
#include <mgba/internal/gb/io.h>
#include <mgba/internal/gb/renderers/cache-set.h>
#include <mgba/internal/gb/serialize.h>
#include <mgba/internal/gb/video.h>
#include <mgba/internal/sm83/sm83.h>

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_LOG_CAPACITY 1024
#define ORACLE_IO_SIZE 0x100
#define ORACLE_OAM_SIZE 0xA0
#define ORACLE_VRAM_SIZE 0x4000
#define ORACLE_SGB_CHAR_RAM (0x2000)
#define ORACLE_SGB_MAP_RAM (0x1000)
#define ORACLE_SGB_PAL_RAM (0x1000)
#define ORACLE_SGB_ATF_RAM (0x1000)
#define ORACLE_SGB_ATTRIBUTES (90 * 45)

enum OracleRenderKind {
	ORACLE_R_INIT = 1,
	ORACLE_R_DEINIT = 2,
	ORACLE_R_WRITE_REGISTER = 3,
	ORACLE_R_WRITE_PALETTE = 4,
	ORACLE_R_WRITE_SGB_PACKET = 5,
	ORACLE_R_DRAW_RANGE = 6,
	ORACLE_R_FINISH_SCANLINE = 7,
	ORACLE_R_FINISH_FRAME = 8,
	ORACLE_R_ENABLE_SGB_BORDER = 9,
};

struct Oracle;

struct OracleRenderer {
	struct GBVideoRenderer d;
	struct Oracle* oracle;
};

struct Oracle {
	struct GB gb;
	struct SM83Core cpu;
	int32_t relativeCycles;
	int32_t nextEvent;
	struct mCoreSync sync;

	uint32_t irqUpdates;
	uint32_t frameStarted;
	uint32_t frameEnded;
	uint32_t interrupts;
	uint32_t postFrames;
	uint8_t hdmaRestarted;

	struct OracleRenderer renderer;

	uint32_t logCount;
	int32_t logKind[ORACLE_LOG_CAPACITY];
	int32_t logA[ORACLE_LOG_CAPACITY];
	int32_t logB[ORACLE_LOG_CAPACITY];
	int32_t logC[ORACLE_LOG_CAPACITY];
	uint8_t logPacket[ORACLE_LOG_CAPACITY][16];
};

struct OracleVideoState {
	int32_t x;
	int32_t ly;
	int32_t mode;
	int32_t stat;
	int32_t objMax;
	int32_t dotClock;
	int32_t bcpIndex;
	int32_t ocpIndex;
	uint8_t bcpIncrement;
	uint8_t ocpIncrement;
	uint8_t sgbCommandHeader;
	int32_t sgbBufferIndex;
	uint8_t sgbPacketBuffer[128];
	uint16_t dmgPalette[12];
	uint16_t palette[64];
	uint8_t sgbBorders;
	uint32_t frameCounter;
	int32_t frameskip;
	int32_t frameskipCounter;
	int32_t vramCurrentBank;
	uint8_t io[ORACLE_IO_SIZE];
	uint8_t oam[ORACLE_OAM_SIZE];
	uint8_t vram[ORACLE_VRAM_SIZE];
	int32_t masterCycles;
	int32_t relativeCycles;
	int32_t modeIn;
	int32_t frameIn;
	uint8_t modeScheduled;
	uint8_t frameScheduled;
	int32_t executionState;
	uint8_t doubleSpeed;
	uint8_t isHdma;
	uint32_t irqUpdates;
	uint32_t frameStarted;
	uint32_t frameEnded;
	uint32_t interrupts;
	uint32_t postFrames;
	uint8_t hdmaRestarted;
	int32_t hdmaRemaining;
	uint8_t cpuBlocked;
	uint8_t sgbCurrentController;
	uint8_t sgbControllers;
	int32_t sgbRenderMode;
	uint32_t logCount;
	int32_t logKind[ORACLE_LOG_CAPACITY];
	int32_t logA[ORACLE_LOG_CAPACITY];
	int32_t logB[ORACLE_LOG_CAPACITY];
	int32_t logC[ORACLE_LOG_CAPACITY];
	uint8_t logPacket[ORACLE_LOG_CAPACITY * 16];
	uint8_t hasCharRam;
	uint8_t hasMapRam;
	uint8_t hasPalRam;
	uint8_t hasAttributeFiles;
	uint8_t hasAttributes;
	uint8_t charRam[ORACLE_SGB_CHAR_RAM];
	uint8_t mapRam[ORACLE_SGB_MAP_RAM];
	uint8_t palRam[ORACLE_SGB_PAL_RAM];
	uint8_t attributeFiles[ORACLE_SGB_ATF_RAM];
	uint8_t attributes[ORACLE_SGB_ATTRIBUTES];
};

struct OracleSerializedVideo {
	int16_t x;
	int16_t ly;
	uint32_t frameCounter;
	int32_t dotClock;
	uint8_t vramCurrentBank;
	uint8_t bcpIncrement;
	uint8_t ocpIncrement;
	uint8_t mode;
	uint8_t notModeEventScheduled;
	uint8_t notFrameEventScheduled;
	uint16_t bcpIndex;
	uint16_t ocpIndex;
	uint16_t palette[64];
	uint32_t nextMode;
	uint32_t nextFrame;
	uint8_t flags;
	uint32_t modeWhen;
	uint32_t frameWhen;
};

static struct Oracle* OracleOfGB(struct GB* gb) {
	return (struct Oracle*) gb;
}

static void OracleLog(struct Oracle* oracle, int32_t kind, int32_t a, int32_t b, int32_t c) {
	if (oracle->logCount < ORACLE_LOG_CAPACITY) {
		uint32_t index = oracle->logCount;
		oracle->logKind[index] = kind;
		oracle->logA[index] = a;
		oracle->logB[index] = b;
		oracle->logC[index] = c;
		++oracle->logCount;
	}
}

/* ---- host hooks ---- */

void GBUpdateIRQs(struct GB* gb) {
	++OracleOfGB(gb)->irqUpdates;
}

void GBFrameStarted(struct GB* gb) {
	++OracleOfGB(gb)->frameStarted;
}

void GBFrameEnded(struct GB* gb) {
	++OracleOfGB(gb)->frameEnded;
}

void GBInterrupt(struct GB* gb) {
	++OracleOfGB(gb)->interrupts;
}

static void OracleHDMAService(struct mTiming* timing, void* context, uint32_t cyclesLate) {
	(void) timing;
	(void) cyclesLate;
	struct Oracle* oracle = context;
	(void) oracle;
}

void mCoreSyncPostFrame(struct mCoreSync* sync) {
	struct Oracle* oracle = (struct Oracle*) ((uintptr_t) sync - offsetof(struct Oracle, sync));
	++oracle->postFrames;
}

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size ? size : 1);
}

void mappedMemoryFree(void* memory, size_t size) {
	(void) size;
	free(memory);
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

int mLogGenerateCategory(const char* name, const char* id) {
	(void) name;
	(void) id;
	return 0;
}

/* Declared by `mLOG_DECLARE_CATEGORY(GB)` in gb.h and defined by gb.c. */
int _mLOG_CAT_GB = 0;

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

/* ---- logging renderer ---- */

static struct Oracle* OracleOfRenderer(struct GBVideoRenderer* renderer) {
	return ((struct OracleRenderer*) renderer)->oracle;
}

static void OracleRendererInit(struct GBVideoRenderer* renderer, enum GBModel model, bool borders) {
	(void) model;
	(void) borders;
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_INIT, 0, 0, 0);
}

static void OracleRendererDeinit(struct GBVideoRenderer* renderer) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_DEINIT, 0, 0, 0);
}

static uint8_t OracleRendererWriteVideoRegister(struct GBVideoRenderer* renderer, uint16_t address, uint8_t value) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_WRITE_REGISTER, address, value, value);
	return value;
}

static void OracleRendererWriteSGBPacket(struct GBVideoRenderer* renderer, uint8_t* data) {
	struct Oracle* oracle = OracleOfRenderer(renderer);
	if (oracle->logCount < ORACLE_LOG_CAPACITY) {
		memcpy(oracle->logPacket[oracle->logCount], data, 16);
	}
	OracleLog(oracle, ORACLE_R_WRITE_SGB_PACKET, data[0], data[1], 0);
}

static void OracleRendererWriteVRAM(struct GBVideoRenderer* renderer, uint16_t address) {
	(void) renderer;
	(void) address;
}

static void OracleRendererWriteOAM(struct GBVideoRenderer* renderer, uint16_t oam) {
	(void) renderer;
	(void) oam;
}

static void OracleRendererWritePalette(struct GBVideoRenderer* renderer, int index, uint16_t value) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_WRITE_PALETTE, index, value, 0);
}

static void OracleRendererDrawRange(struct GBVideoRenderer* renderer, int startX, int endX, int y) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_DRAW_RANGE, startX, endX, y);
}

static void OracleRendererFinishScanline(struct GBVideoRenderer* renderer, int y) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_FINISH_SCANLINE, y, 0, 0);
}

static void OracleRendererFinishFrame(struct GBVideoRenderer* renderer) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_FINISH_FRAME, 0, 0, 0);
}

static void OracleRendererEnableSGBBorder(struct GBVideoRenderer* renderer, bool enable) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_ENABLE_SGB_BORDER, enable, 0, 0);
}

static void OracleRendererGetPixels(struct GBVideoRenderer* renderer, size_t* stride, const void** pixels) {
	(void) renderer;
	(void) stride;
	*pixels = NULL;
}

static void OracleRendererPutPixels(struct GBVideoRenderer* renderer, size_t stride, const void* pixels) {
	(void) renderer;
	(void) stride;
	(void) pixels;
}

static void OracleInitRenderer(struct Oracle* oracle) {
	struct GBVideoRenderer* renderer = &oracle->renderer.d;
	memset(&oracle->renderer, 0, sizeof(oracle->renderer));
	oracle->renderer.oracle = oracle;
	renderer->init = OracleRendererInit;
	renderer->deinit = OracleRendererDeinit;
	renderer->writeVideoRegister = OracleRendererWriteVideoRegister;
	renderer->writeSGBPacket = OracleRendererWriteSGBPacket;
	renderer->writeVRAM = OracleRendererWriteVRAM;
	renderer->writeOAM = OracleRendererWriteOAM;
	renderer->writePalette = OracleRendererWritePalette;
	renderer->drawRange = OracleRendererDrawRange;
	renderer->finishScanline = OracleRendererFinishScanline;
	renderer->finishFrame = OracleRendererFinishFrame;
	renderer->enableSGBBorder = OracleRendererEnableSGBBorder;
	renderer->getPixels = OracleRendererGetPixels;
	renderer->putPixels = OracleRendererPutPixels;
}

/* ---- lifecycle ---- */

void* oracle_video_new(int32_t model, int32_t sgbBorders) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->gb.cpu = &oracle->cpu;
	oracle->cpu.executionState = SM83_CORE_FETCH;
	oracle->gb.model = (enum GBModel) model;
	oracle->gb.doubleSpeed = 0;
	oracle->gb.sync = &oracle->sync;
	oracle->gb.video.p = &oracle->gb;
	oracle->gb.memory.hdmaEvent.context = oracle;
	oracle->gb.memory.hdmaEvent.callback = OracleHDMAService;
	oracle->gb.memory.hdmaEvent.priority = 0x41;
	OracleInitRenderer(oracle);
	mTimingInit(&oracle->gb.timing, &oracle->relativeCycles, &oracle->nextEvent);
	GBVideoInit(&oracle->gb.video);
	oracle->gb.video.sgbBorders = sgbBorders != 0;
	oracle->gb.video.renderer = &oracle->renderer.d;
	oracle->renderer.d.vram = oracle->gb.video.vram;
	oracle->renderer.d.oam = &oracle->gb.video.oam;
	return oracle;
}

void oracle_video_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	GBVideoDeinit(&oracle->gb.video);
	free(oracle);
}

void oracle_video_set_model(void* handle, int32_t model) {
	struct Oracle* oracle = handle;
	oracle->gb.model = (enum GBModel) model;
}

/* ---- state ---- */

static void OracleResetLog(struct Oracle* oracle) {
	oracle->logCount = 0;
}

void oracle_video_set_state(void* handle, const struct OracleVideoState* state) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBVideo* video = &gb->video;

	mTimingDeschedule(&gb->timing, &video->modeEvent);
	mTimingDeschedule(&gb->timing, &video->frameEvent);
	mTimingDeschedule(&gb->timing, &gb->memory.hdmaEvent);

	video->x = state->x;
	video->ly = state->ly;
	video->mode = state->mode;
	video->stat = state->stat;
	video->objMax = state->objMax;
	video->dotClock = state->dotClock;
	video->bcpIndex = state->bcpIndex;
	video->ocpIndex = state->ocpIndex;
	video->bcpIncrement = state->bcpIncrement != 0;
	video->ocpIncrement = state->ocpIncrement != 0;
	video->sgbCommandHeader = state->sgbCommandHeader;
	video->sgbBufferIndex = state->sgbBufferIndex;
	memcpy(video->sgbPacketBuffer, state->sgbPacketBuffer, sizeof(state->sgbPacketBuffer));
	memcpy(video->dmgPalette, state->dmgPalette, sizeof(state->dmgPalette));
	memcpy(video->palette, state->palette, sizeof(state->palette));
	video->sgbBorders = state->sgbBorders != 0;
	video->frameCounter = state->frameCounter;
	video->frameskip = state->frameskip;
	video->frameskipCounter = state->frameskipCounter;
	video->vramCurrentBank = state->vramCurrentBank;
	GBVideoSwitchBank(video, (uint8_t) state->vramCurrentBank);

	memcpy(gb->memory.io, state->io, sizeof(state->io));
	memcpy(video->oam.raw, state->oam, sizeof(state->oam));
	memcpy(video->vram, state->vram, sizeof(state->vram));

	oracle->cpu.executionState = (enum SM83ExecutionState) state->executionState;
	gb->doubleSpeed = state->doubleSpeed;
	gb->memory.isHdma = state->isHdma != 0;
	oracle->irqUpdates = state->irqUpdates;
	oracle->frameStarted = state->frameStarted;
	oracle->frameEnded = state->frameEnded;
	oracle->interrupts = state->interrupts;
	oracle->postFrames = state->postFrames;
	oracle->hdmaRestarted = state->hdmaRestarted;
	gb->memory.hdmaRemaining = state->hdmaRemaining;
	gb->cpuBlocked = state->cpuBlocked != 0;
	gb->sgbCurrentController = state->sgbCurrentController;
	gb->sgbControllers = state->sgbControllers;
	oracle->renderer.d.sgbRenderMode = state->sgbRenderMode;

	oracle->relativeCycles = state->relativeCycles;
	gb->timing.masterCycles = state->masterCycles;

	int32_t now = gb->timing.masterCycles + oracle->relativeCycles;
	video->modeEvent.when = now + state->modeIn;
	video->frameEvent.when = now + state->frameIn;
	if (state->modeScheduled) {
		mTimingSchedule(&gb->timing, &video->modeEvent, state->modeIn);
	}
	if (state->frameScheduled) {
		mTimingSchedule(&gb->timing, &video->frameEvent, state->frameIn);
	}
	OracleResetLog(oracle);
}

void oracle_video_get_state(void* handle, struct OracleVideoState* state) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBVideo* video = &gb->video;
	int32_t now = gb->timing.masterCycles + oracle->relativeCycles;

	memset(state, 0, sizeof(*state));
	state->x = video->x;
	state->ly = video->ly;
	state->mode = video->mode;
	state->stat = video->stat;
	state->objMax = video->objMax;
	state->dotClock = video->dotClock;
	state->bcpIndex = video->bcpIndex;
	state->ocpIndex = video->ocpIndex;
	state->bcpIncrement = video->bcpIncrement;
	state->ocpIncrement = video->ocpIncrement;
	state->sgbCommandHeader = video->sgbCommandHeader;
	state->sgbBufferIndex = video->sgbBufferIndex;
	memcpy(state->sgbPacketBuffer, video->sgbPacketBuffer, sizeof(state->sgbPacketBuffer));
	memcpy(state->dmgPalette, video->dmgPalette, sizeof(state->dmgPalette));
	memcpy(state->palette, video->palette, sizeof(state->palette));
	state->sgbBorders = video->sgbBorders;
	state->frameCounter = video->frameCounter;
	state->frameskip = video->frameskip;
	state->frameskipCounter = video->frameskipCounter;
	state->vramCurrentBank = video->vramCurrentBank;
	memcpy(state->io, gb->memory.io, sizeof(state->io));
	memcpy(state->oam, video->oam.raw, sizeof(state->oam));
	memcpy(state->vram, video->vram, sizeof(state->vram));
	state->masterCycles = gb->timing.masterCycles;
	state->relativeCycles = oracle->relativeCycles;
	state->modeScheduled = mTimingIsScheduled(&gb->timing, &video->modeEvent);
	state->frameScheduled = mTimingIsScheduled(&gb->timing, &video->frameEvent);
	state->modeIn = video->modeEvent.when - now;
	state->frameIn = video->frameEvent.when - now;
	state->executionState = oracle->cpu.executionState;
	state->doubleSpeed = gb->doubleSpeed;
	state->isHdma = gb->memory.isHdma;
	state->irqUpdates = oracle->irqUpdates;
	state->frameStarted = oracle->frameStarted;
	state->frameEnded = oracle->frameEnded;
	state->interrupts = oracle->interrupts;
	state->postFrames = oracle->postFrames;
	state->hdmaRestarted = oracle->hdmaRestarted;
	state->hdmaRemaining = gb->memory.hdmaRemaining;
	state->cpuBlocked = gb->cpuBlocked;
	state->sgbCurrentController = gb->sgbCurrentController;
	state->sgbControllers = gb->sgbControllers;
	state->sgbRenderMode = oracle->renderer.d.sgbRenderMode;
	state->logCount = oracle->logCount;
	memcpy(state->logKind, oracle->logKind, sizeof(oracle->logKind));
	memcpy(state->logA, oracle->logA, sizeof(oracle->logA));
	memcpy(state->logB, oracle->logB, sizeof(oracle->logB));
	memcpy(state->logC, oracle->logC, sizeof(oracle->logC));
	memcpy(state->logPacket, oracle->logPacket, sizeof(oracle->logPacket));

	state->hasCharRam = oracle->renderer.d.sgbCharRam != NULL;
	state->hasMapRam = oracle->renderer.d.sgbMapRam != NULL;
	state->hasPalRam = oracle->renderer.d.sgbPalRam != NULL;
	state->hasAttributeFiles = oracle->renderer.d.sgbAttributeFiles != NULL;
	state->hasAttributes = oracle->renderer.d.sgbAttributes != NULL;
	if (oracle->renderer.d.sgbCharRam) {
		memcpy(state->charRam, oracle->renderer.d.sgbCharRam, sizeof(state->charRam));
	}
	if (oracle->renderer.d.sgbMapRam) {
		memcpy(state->mapRam, oracle->renderer.d.sgbMapRam, sizeof(state->mapRam));
	}
	if (oracle->renderer.d.sgbPalRam) {
		memcpy(state->palRam, oracle->renderer.d.sgbPalRam, sizeof(state->palRam));
	}
	if (oracle->renderer.d.sgbAttributeFiles) {
		memcpy(state->attributeFiles, oracle->renderer.d.sgbAttributeFiles, sizeof(state->attributeFiles));
	}
	if (oracle->renderer.d.sgbAttributes) {
		memcpy(state->attributes, oracle->renderer.d.sgbAttributes, sizeof(state->attributes));
	}
}

void oracle_video_clear_log(void* handle) {
	OracleResetLog(handle);
}

/* ---- scheduling ---- */

int32_t oracle_video_tick(void* handle, int32_t cycles) {
	struct Oracle* oracle = handle;
	return mTimingTick(&oracle->gb.timing, cycles);
}

int32_t oracle_video_next_event(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingNextEvent(&oracle->gb.timing);
}

int32_t oracle_video_current_time(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingCurrentTime(&oracle->gb.timing);
}

int oracle_video_hdma_scheduled(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingIsScheduled(&oracle->gb.timing, &oracle->gb.memory.hdmaEvent);
}

/* ---- video entry points ---- */

void oracle_video_reset(void* handle) {
	struct Oracle* oracle = handle;
	GBVideoReset(&oracle->gb.video);
}

void oracle_video_skip_bios(void* handle) {
	struct Oracle* oracle = handle;
	GBVideoSkipBIOS(&oracle->gb.video);
}

void oracle_video_process_dots(void* handle, uint32_t cyclesLate) {
	struct Oracle* oracle = handle;
	GBVideoProcessDots(&oracle->gb.video, cyclesLate);
}

void oracle_video_write_lcdc(void* handle, uint8_t value) {
	struct Oracle* oracle = handle;
	GBVideoWriteLCDC(&oracle->gb.video, value);
}

void oracle_video_write_stat(void* handle, uint8_t value) {
	struct Oracle* oracle = handle;
	GBVideoWriteSTAT(&oracle->gb.video, value);
}

void oracle_video_write_lyc(void* handle, uint8_t value) {
	struct Oracle* oracle = handle;
	GBVideoWriteLYC(&oracle->gb.video, value);
}

void oracle_video_write_palette(void* handle, uint16_t address, uint8_t value) {
	struct Oracle* oracle = handle;
	GBVideoWritePalette(&oracle->gb.video, address, value);
}

void oracle_video_switch_bank(void* handle, uint8_t value) {
	struct Oracle* oracle = handle;
	GBVideoSwitchBank(&oracle->gb.video, value);
}

void oracle_video_set_palette(void* handle, uint32_t index, uint32_t color) {
	struct Oracle* oracle = handle;
	GBVideoSetPalette(&oracle->gb.video, index, color);
}

void oracle_video_disable_cgb(void* handle) {
	struct Oracle* oracle = handle;
	GBVideoDisableCGB(&oracle->gb.video);
}

void oracle_video_write_sgb_packet(void* handle, const uint8_t* data) {
	struct Oracle* oracle = handle;
	uint8_t packet[16];
	memcpy(packet, data, 16);
	GBVideoWriteSGBPacket(&oracle->gb.video, packet);
}

void oracle_video_fill_sgb_ram(void* handle, const uint8_t* palRam, size_t size) {
	struct Oracle* oracle = handle;
	if (oracle->renderer.d.sgbPalRam && palRam) {
		if (size > ORACLE_SGB_PAL_RAM) {
			size = ORACLE_SGB_PAL_RAM;
		}
		memcpy(oracle->renderer.d.sgbPalRam, palRam, size);
	}
}

/* The video slice of `GBIOWrite` for the registers `video.c` handles. */
void oracle_video_write_io(void* handle, uint16_t address, uint8_t value) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBVideo* video = &gb->video;

	switch (address) {
	case GB_REG_LCDC:
		GBVideoProcessDots(video, 0);
		value = video->renderer->writeVideoRegister(video->renderer, address, value);
		GBVideoWriteLCDC(video, value);
		break;
	case GB_REG_LYC:
		GBVideoWriteLYC(video, value);
		break;
	case GB_REG_SCY:
	case GB_REG_SCX:
	case GB_REG_WY:
	case GB_REG_WX:
		GBVideoProcessDots(video, 0);
		value = video->renderer->writeVideoRegister(video->renderer, address, value);
		break;
	case GB_REG_BGP:
	case GB_REG_OBP0:
	case GB_REG_OBP1:
		GBVideoProcessDots(video, 0);
		GBVideoWritePalette(video, address, value);
		break;
	case GB_REG_STAT:
		GBVideoWriteSTAT(video, value);
		value = video->stat;
		break;
	default:
		if (gb->model >= GB_MODEL_CGB) {
			switch (address) {
			case GB_REG_VBK:
				GBVideoSwitchBank(video, value);
				break;
			case GB_REG_BCPS:
				video->bcpIndex = value & 0x3F;
				video->bcpIncrement = value & 0x80;
				gb->memory.io[GB_REG_BCPD] = video->palette[video->bcpIndex >> 1] >> (8 * (video->bcpIndex & 1));
				break;
			case GB_REG_BCPD:
				GBVideoWritePalette(video, address, value);
				return;
			case GB_REG_OCPS:
				video->ocpIndex = value & 0x3F;
				video->ocpIncrement = value & 0x80;
				gb->memory.io[GB_REG_OCPD] = video->palette[8 * 4 + (video->ocpIndex >> 1)] >> (8 * (video->ocpIndex & 1));
				break;
			case GB_REG_OCPD:
				GBVideoWritePalette(video, address, value);
				return;
			default:
				return;
			}
		} else {
			return;
		}
	}
	gb->memory.io[address] = value;
}

/* ---- serialization ---- */

void oracle_video_serialize(void* handle, struct OracleSerializedVideo* out) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBSerializedState* state = calloc(1, sizeof(*state));
	GBVideoSerialize(&gb->video, state);
	out->x = state->video.x;
	out->ly = state->video.ly;
	out->frameCounter = state->video.frameCounter;
	out->dotClock = state->video.dotCounter;
	out->vramCurrentBank = state->video.vramCurrentBank;
	out->bcpIncrement = GBSerializedVideoFlagsGetBcpIncrement(state->video.flags);
	out->ocpIncrement = GBSerializedVideoFlagsGetOcpIncrement(state->video.flags);
	out->mode = GBSerializedVideoFlagsGetMode(state->video.flags);
	out->notModeEventScheduled = GBSerializedVideoFlagsIsNotModeEventScheduled(state->video.flags);
	out->notFrameEventScheduled = GBSerializedVideoFlagsIsNotFrameEventScheduled(state->video.flags);
	out->bcpIndex = state->video.bcpIndex;
	out->ocpIndex = state->video.ocpIndex;
	memcpy(out->palette, state->video.palette, sizeof(out->palette));
	out->nextMode = state->video.nextMode;
	out->nextFrame = state->video.nextFrame;
	out->flags = state->video.flags;
	out->modeWhen = (uint32_t) gb->video.modeEvent.when;
	out->frameWhen = (uint32_t) gb->video.frameEvent.when;
	free(state);
}

void oracle_video_deserialize(void* handle, const struct OracleSerializedVideo* in) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBSerializedState* state = calloc(1, sizeof(*state));
	memset(&state->video, 0, sizeof(state->video));
	state->model = gb->model;
	state->video.x = in->x;
	state->video.ly = in->ly;
	state->video.frameCounter = in->frameCounter;
	state->video.dotCounter = in->dotClock;
	state->video.vramCurrentBank = in->vramCurrentBank;
	state->video.flags = 0;
	state->video.flags = GBSerializedVideoFlagsSetBcpIncrement(state->video.flags, in->bcpIncrement);
	state->video.flags = GBSerializedVideoFlagsSetOcpIncrement(state->video.flags, in->ocpIncrement);
	state->video.flags = GBSerializedVideoFlagsSetMode(state->video.flags, in->mode);
	state->video.flags = GBSerializedVideoFlagsSetNotModeEventScheduled(state->video.flags, in->notModeEventScheduled);
	state->video.flags = GBSerializedVideoFlagsSetNotFrameEventScheduled(state->video.flags, in->notFrameEventScheduled);
	state->video.bcpIndex = in->bcpIndex;
	state->video.ocpIndex = in->ocpIndex;
	memcpy(state->video.palette, in->palette, sizeof(in->palette));
	state->video.nextMode = in->nextMode;
	state->video.nextFrame = in->nextFrame;
	memcpy(state->vram, gb->video.vram, GB_SIZE_VRAM);
	memcpy(state->oam, gb->video.oam.raw, GB_SIZE_OAM);
	mTimingDeschedule(&gb->timing, &gb->video.modeEvent);
	mTimingDeschedule(&gb->timing, &gb->video.frameEvent);
	GBVideoDeserialize(&gb->video, state);
	free(state);
}
