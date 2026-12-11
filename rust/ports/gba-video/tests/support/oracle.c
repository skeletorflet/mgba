/* Test oracle for the GBA video port.
 *
 * src/gba/video.c and src/core/timing.c are the real C implementations. This file supplies the
 * rest of struct GBA: the renderer object, the OAM/PRAM/VRAM arrays video.c owns in a real
 * machine, the DMA/frame/IRQ/sync callbacks it invokes, and the io.c write path the tests drive.
 * The io.c arm is reproduced here because linking io.c pulls in DMA, audio, SIO and memory
 * subsystems that have nothing to do with the video unit. GBAIOWrite's video fast path is
 * reproduced exactly: registers below SOUND1CNT_LO are sent to the renderer and the returned
 * value is stored; DISPSTAT goes through GBAVideoWriteDISPSTAT; VCOUNT drops writes.
 *
 * Every observable seam is recorded in order:
 *  - host events: frame started/ended, post-frame, GBAInterrupt, IRQ (number and cycles late),
 *    and the three DMA runs (cycles argument);
 *  - renderer events: reset, writeVideoRegister (address and returned value), drawScanline,
 *    finishFrame, and the writePalette/writeOAM notifications GBAStore16 makes during
 *    GBAVideoDeserialize.
 *
 * struct Oracle has struct GBA as its first member; sync, cpu and renderer are embedded at fixed
 * offsets, so the C entry points recover the oracle without globals and concurrent tests stay
 * independent.
 */

#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/video.h>
#include <mgba/internal/gba/dma.h>
#include <mgba/internal/gba/memory.h>
#include <mgba/internal/gba/serialize.h>
#include <mgba/internal/gba/renderers/cache-set.h>
#include <mgba/core/cache-set.h>
#include <mgba/core/sync.h>
#include <mgba/internal/arm/arm.h>
#include <mgba-util/memory.h>

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#define ORACLE_EVENT_CAPACITY 65536

enum OracleHostEventKind {
	ORACLE_EV_FRAME_STARTED = 1,
	ORACLE_EV_FRAME_ENDED,
	ORACLE_EV_POST_FRAME,
	ORACLE_EV_INTERRUPT,
	ORACLE_EV_IRQ,
	ORACLE_EV_DMA_HBLANK,
	ORACLE_EV_DMA_VBLANK,
	ORACLE_EV_DMA_DISPLAY_START,
};

enum OracleRendererEventKind {
	ORACLE_RE_RESET = 1,
	ORACLE_RE_WRITE_REGISTER,
	ORACLE_RE_DRAW_SCANLINE,
	ORACLE_RE_FINISH_FRAME,
	ORACLE_RE_WRITE_PALETTE,
	ORACLE_RE_WRITE_OAM,
};

struct OracleHostEvent {
	int kind;
	int32_t value;
	uint32_t late;
};

struct OracleRendererEvent {
	int kind;
	uint32_t a;
	uint32_t b;
};

struct Oracle {
	struct GBA gba;
	int32_t relativeCycles;
	int32_t nextEvent;
	struct mCoreSync sync;
	struct ARMCore cpu;
	struct GBAVideoRenderer renderer;

	size_t hostCount;
	struct OracleHostEvent hostEvents[ORACLE_EVENT_CAPACITY];
	size_t rendererCount;
	struct OracleRendererEvent rendererEvents[ORACLE_EVENT_CAPACITY];
};

static struct Oracle* _oracleFromGBA(struct GBA* gba) {
	return (struct Oracle*) gba;
}

static struct Oracle* _oracleFromSync(struct mCoreSync* sync) {
	return (struct Oracle*) ((char*) sync - offsetof(struct Oracle, sync));
}

static struct Oracle* _oracleFromRenderer(struct GBAVideoRenderer* renderer) {
	return (struct Oracle*) ((char*) renderer - offsetof(struct Oracle, renderer));
}

static void _hostEvent(struct Oracle* oracle, int kind, int32_t value, uint32_t late) {
	if (oracle->hostCount < ORACLE_EVENT_CAPACITY) {
		oracle->hostEvents[oracle->hostCount].kind = kind;
		oracle->hostEvents[oracle->hostCount].value = value;
		oracle->hostEvents[oracle->hostCount].late = late;
		++oracle->hostCount;
	}
}

static void _rendererEvent(struct Oracle* oracle, int kind, uint32_t a, uint32_t b) {
	if (oracle->rendererCount < ORACLE_EVENT_CAPACITY) {
		oracle->rendererEvents[oracle->rendererCount].kind = kind;
		oracle->rendererEvents[oracle->rendererCount].a = a;
		oracle->rendererEvents[oracle->rendererCount].b = b;
		++oracle->rendererCount;
	}
}

void GBARaiseIRQ(struct GBA* gba, enum GBAIRQ irq, uint32_t cyclesLate) {
	_hostEvent(_oracleFromGBA(gba), ORACLE_EV_IRQ, (int32_t) irq, cyclesLate);
}

void GBADMARunHblank(struct GBA* gba, int32_t cycles) {
	_hostEvent(_oracleFromGBA(gba), ORACLE_EV_DMA_HBLANK, cycles, 0);
}

void GBADMARunVblank(struct GBA* gba, int32_t cycles) {
	_hostEvent(_oracleFromGBA(gba), ORACLE_EV_DMA_VBLANK, cycles, 0);
}

void GBADMARunDisplayStart(struct GBA* gba, int32_t cycles) {
	_hostEvent(_oracleFromGBA(gba), ORACLE_EV_DMA_DISPLAY_START, cycles, 0);
}

void GBAFrameStarted(struct GBA* gba) {
	_hostEvent(_oracleFromGBA(gba), ORACLE_EV_FRAME_STARTED, 0, 0);
}

void GBAFrameEnded(struct GBA* gba) {
	_hostEvent(_oracleFromGBA(gba), ORACLE_EV_FRAME_ENDED, 0, 0);
}

void GBAInterrupt(struct GBA* gba) {
	_hostEvent(_oracleFromGBA(gba), ORACLE_EV_INTERRUPT, 0, 0);
}

void mCoreSyncPostFrame(struct mCoreSync* sync) {
	_hostEvent(_oracleFromSync(sync), ORACLE_EV_POST_FRAME, 0, 0);
}

/* The logging category constructor runs before main; the video unit only logs when no renderer
 * is associated, which this oracle never does. */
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

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size);
}

void mappedMemoryFree(void* memory, size_t size) {
	(void) size;
	free(memory);
}

/* video.c's dummy renderer forwards to the cache when one is attached; the oracle leaves
 * renderer.cache NULL, but the symbols still have to resolve. */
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

/* GBAVideoDeserialize stores OAM and palette words through the CPU memory map. Reproduce the
 * two store arms it can reach, including the "notify only on change" rule. */
void GBAStore16(struct ARMCore* cpu, uint32_t address, int16_t value, int* cycleCounter) {
	(void) cycleCounter;
	struct GBA* gba = (struct GBA*) cpu->master;
	uint16_t uvalue = (uint16_t) value;
	switch (address >> BASE_OFFSET) {
	case GBA_REGION_PALETTE_RAM: {
		uint32_t offset = address & (GBA_SIZE_PALETTE_RAM - 2);
		uint16_t* entry = &gba->video.palette[offset >> 1];
		if (*entry != uvalue) {
			*entry = uvalue;
			gba->video.renderer->writePalette(gba->video.renderer, offset, uvalue);
		}
		break;
	}
	case GBA_REGION_OAM: {
		uint32_t offset = address & (GBA_SIZE_OAM - 2);
		uint16_t* entry = &gba->video.oam.raw[offset >> 1];
		if (*entry != uvalue) {
			*entry = uvalue;
			gba->video.renderer->writeOAM(gba->video.renderer, offset >> 1);
		}
		break;
	}
	default:
		break;
	}
}

static uint16_t _maskVideoRegister(uint32_t address, uint16_t value) {
	switch (address) {
	case GBA_REG_DISPCNT:
		value &= 0xFFF7;
		break;
	case GBA_REG_BG0CNT:
	case GBA_REG_BG1CNT:
		value &= 0xDFFF;
		break;
	case GBA_REG_BG2CNT:
	case GBA_REG_BG3CNT:
		value &= 0xFFFF;
		break;
	case GBA_REG_BG0HOFS:
	case GBA_REG_BG0VOFS:
	case GBA_REG_BG1HOFS:
	case GBA_REG_BG1VOFS:
	case GBA_REG_BG2HOFS:
	case GBA_REG_BG2VOFS:
	case GBA_REG_BG3HOFS:
	case GBA_REG_BG3VOFS:
		value &= 0x01FF;
		break;
	case GBA_REG_BLDCNT:
		value &= 0x3FFF;
		break;
	case GBA_REG_BLDALPHA:
		value &= 0x1F1F;
		break;
	case GBA_REG_WININ:
	case GBA_REG_WINOUT:
		value &= 0x3F3F;
		break;
	default:
		break;
	}
	return value;
}

static void _rendererInit(struct GBAVideoRenderer* renderer) {
	(void) renderer;
}

static void _rendererReset(struct GBAVideoRenderer* renderer) {
	_rendererEvent(_oracleFromRenderer(renderer), ORACLE_RE_RESET, 0, 0);
}

static void _rendererDeinit(struct GBAVideoRenderer* renderer) {
	(void) renderer;
}

static uint32_t _rendererId(const struct GBAVideoRenderer* renderer) {
	(void) renderer;
	return 0xDEADBEEF;
}

static bool _rendererLoadState(struct GBAVideoRenderer* renderer, const void* state, size_t size) {
	(void) renderer;
	(void) state;
	return size == 0;
}

static void _rendererSaveState(struct GBAVideoRenderer* renderer, void** state, size_t* size) {
	(void) renderer;
	*state = NULL;
	*size = 0;
}

static uint16_t _rendererWriteVideoRegister(struct GBAVideoRenderer* renderer, uint32_t address, uint16_t value) {
	uint16_t masked = _maskVideoRegister(address, value);
	_rendererEvent(_oracleFromRenderer(renderer), ORACLE_RE_WRITE_REGISTER, address, masked);
	return masked;
}

static void _rendererWriteVRAM(struct GBAVideoRenderer* renderer, uint32_t address) {
	(void) address;
	(void) renderer;
}

static void _rendererWritePalette(struct GBAVideoRenderer* renderer, uint32_t address, uint16_t value) {
	_rendererEvent(_oracleFromRenderer(renderer), ORACLE_RE_WRITE_PALETTE, address, value);
}

static void _rendererWriteOAM(struct GBAVideoRenderer* renderer, uint32_t oam) {
	_rendererEvent(_oracleFromRenderer(renderer), ORACLE_RE_WRITE_OAM, oam, 0);
}

static void _rendererDrawScanline(struct GBAVideoRenderer* renderer, int y) {
	_rendererEvent(_oracleFromRenderer(renderer), ORACLE_RE_DRAW_SCANLINE, (uint32_t) y, 0);
}

static void _rendererFinishFrame(struct GBAVideoRenderer* renderer) {
	_rendererEvent(_oracleFromRenderer(renderer), ORACLE_RE_FINISH_FRAME, 0, 0);
}

static void _rendererGetPixels(struct GBAVideoRenderer* renderer, size_t* stride, const void** pixels) {
	(void) renderer;
	(void) stride;
	*pixels = NULL;
}

static void _rendererPutPixels(struct GBAVideoRenderer* renderer, size_t stride, const void* pixels) {
	(void) renderer;
	(void) stride;
	(void) pixels;
}

void* oracle_video_new(int fullBios) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	mTimingInit(&oracle->gba.timing, &oracle->relativeCycles, &oracle->nextEvent);
	oracle->gba.memory.fullBios = fullBios != 0;
	oracle->gba.sync = &oracle->sync;
	oracle->gba.cpu = &oracle->cpu;
	oracle->cpu.master = &oracle->gba;

	/* Video-related GBAIOInit defaults. */
	oracle->gba.memory.io[GBA_REG(DISPCNT)] = 0x0080;
	oracle->gba.memory.io[GBA_REG(BG2PA)] = 0x100;
	oracle->gba.memory.io[GBA_REG(BG2PD)] = 0x100;
	oracle->gba.memory.io[GBA_REG(BG3PA)] = 0x100;
	oracle->gba.memory.io[GBA_REG(BG3PD)] = 0x100;

	GBAVideoInit(&oracle->gba.video);
	oracle->gba.video.p = &oracle->gba;

	oracle->renderer.init = _rendererInit;
	oracle->renderer.reset = _rendererReset;
	oracle->renderer.deinit = _rendererDeinit;
	oracle->renderer.rendererId = _rendererId;
	oracle->renderer.loadState = _rendererLoadState;
	oracle->renderer.saveState = _rendererSaveState;
	oracle->renderer.writeVideoRegister = _rendererWriteVideoRegister;
	oracle->renderer.writeVRAM = _rendererWriteVRAM;
	oracle->renderer.writePalette = _rendererWritePalette;
	oracle->renderer.writeOAM = _rendererWriteOAM;
	oracle->renderer.drawScanline = _rendererDrawScanline;
	oracle->renderer.finishFrame = _rendererFinishFrame;
	oracle->renderer.getPixels = _rendererGetPixels;
	oracle->renderer.putPixels = _rendererPutPixels;

	GBAVideoAssociateRenderer(&oracle->gba.video, &oracle->renderer);
	GBAVideoReset(&oracle->gba.video);
	return oracle;
}

void oracle_video_free(void* handle) {
	struct Oracle* oracle = handle;
	GBAVideoDeinit(&oracle->gba.video);
	free(oracle);
}

void oracle_clear_events(void* handle) {
	struct Oracle* oracle = handle;
	oracle->hostCount = 0;
	oracle->rendererCount = 0;
}

void oracle_write_io(void* handle, uint16_t address, uint16_t value) {
	struct Oracle* oracle = handle;
	GBAIOWrite(&oracle->gba, address, value);
}

/* The video fast path and special cases from io.c's GBAIOWrite. Other register ranges belong to
 * units this oracle does not link. */
void GBAIOWrite(struct GBA* gba, uint32_t address, uint16_t value) {
	if (address < GBA_REG_SOUND1CNT_LO && (address > GBA_REG_VCOUNT || address < GBA_REG_DISPSTAT)) {
		gba->memory.io[address >> 1] = gba->video.renderer->writeVideoRegister(gba->video.renderer, address, value);
		return;
	}
	switch (address) {
	case GBA_REG_DISPSTAT:
		value = GBAVideoWriteDISPSTAT(&gba->video, value);
		break;
	case GBA_REG_VCOUNT:
		return;
	default:
		break;
	}
	gba->memory.io[address >> 1] = value;
}

uint16_t oracle_read_io(void* handle, uint16_t address) {
	struct Oracle* oracle = handle;
	return oracle->gba.memory.io[address >> 1];
}

void oracle_reset(void* handle) {
	struct Oracle* oracle = handle;
	GBAVideoReset(&oracle->gba.video);
}

int32_t oracle_tick(void* handle, int32_t cycles) {
	struct Oracle* oracle = handle;
	return mTimingTick(&oracle->gba.timing, cycles);
}

int32_t oracle_next_event(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingNextEvent(&oracle->gba.timing);
}

int32_t oracle_event_until(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingUntil(&oracle->gba.timing, &oracle->gba.video.event);
}

void oracle_set_relative(void* handle, int32_t relative) {
	struct Oracle* oracle = handle;
	oracle->relativeCycles = relative;
}

uint32_t oracle_master_cycles(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.timing.masterCycles;
}

int32_t oracle_vcount(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.video.vcount;
}

uint32_t oracle_stall_mask(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.video.stallMask;
}

uint32_t oracle_frame_counter(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.video.frameCounter;
}

int32_t oracle_frameskip(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.video.frameskip;
}

int32_t oracle_frameskip_counter(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.video.frameskipCounter;
}

void oracle_set_frameskip(void* handle, int32_t frameskip) {
	struct Oracle* oracle = handle;
	oracle->gba.video.frameskip = frameskip;
}

uint32_t oracle_event_when(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.video.event.when;
}

uint32_t oracle_event_priority(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.video.event.priority;
}

int oracle_obj_size(uint32_t index, uint32_t axis) {
	return GBAVideoObjSizes[index & 15][axis & 1];
}

int oracle_irq_number(int which) {
	switch (which) {
	case 0:
		return GBA_IRQ_VBLANK;
	case 1:
		return GBA_IRQ_HBLANK;
	default:
		return GBA_IRQ_VCOUNTER;
	}
}

uint32_t oracle_event_mode(void* handle) {
	struct Oracle* oracle = handle;
	struct GBASerializedState* state = calloc(1, sizeof(*state));
	if (!state) {
		return 0;
	}
	GBAVideoSerialize(&oracle->gba.video, state);
	uint32_t mode = state->video.flags & 0x3;
	free(state);
	return mode;
}

uint8_t oracle_vram_byte(void* handle, uint32_t address) {
	struct Oracle* oracle = handle;
	return ((uint8_t*) oracle->gba.video.vram)[address % GBA_SIZE_VRAM];
}

uint16_t oracle_pram_word(void* handle, uint32_t index) {
	struct Oracle* oracle = handle;
	return oracle->gba.video.palette[index & (GBA_SIZE_PALETTE_RAM / 2 - 1)];
}

uint16_t oracle_oam_word(void* handle, uint32_t index) {
	struct Oracle* oracle = handle;
	return oracle->gba.video.oam.raw[index & (GBA_SIZE_OAM / 2 - 1)];
}

void oracle_set_vram_byte(void* handle, uint32_t address, uint8_t value) {
	struct Oracle* oracle = handle;
	((uint8_t*) oracle->gba.video.vram)[address % GBA_SIZE_VRAM] = value;
}

void oracle_set_pram_word(void* handle, uint32_t index, uint16_t value) {
	struct Oracle* oracle = handle;
	oracle->gba.video.palette[index & (GBA_SIZE_PALETTE_RAM / 2 - 1)] = value;
}

void oracle_set_oam_word(void* handle, uint32_t index, uint16_t value) {
	struct Oracle* oracle = handle;
	oracle->gba.video.oam.raw[index & (GBA_SIZE_OAM / 2 - 1)] = value;
}

size_t oracle_host_event_count(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->hostCount;
}

int oracle_host_event_kind(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	return oracle->hostEvents[index].kind;
}

int32_t oracle_host_event_value(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	return oracle->hostEvents[index].value;
}

uint32_t oracle_host_event_late(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	return oracle->hostEvents[index].late;
}

size_t oracle_renderer_event_count(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->rendererCount;
}

int oracle_renderer_event_kind(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	return oracle->rendererEvents[index].kind;
}

uint32_t oracle_renderer_event_a(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	return oracle->rendererEvents[index].a;
}

uint32_t oracle_renderer_event_b(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	return oracle->rendererEvents[index].b;
}

/* --- Serialization ---------------------------------------------------------------- */

void* oracle_state_new(void) {
	return calloc(1, sizeof(struct GBASerializedState));
}

void oracle_state_free(void* state) {
	free(state);
}

void oracle_serialize(void* handle, void* stateVoid) {
	struct Oracle* oracle = handle;
	GBAVideoSerialize(&oracle->gba.video, stateVoid);
}

void oracle_deserialize(void* handle, void* stateVoid) {
	struct Oracle* oracle = handle;
	GBAVideoDeserialize(&oracle->gba.video, stateVoid);
}

/* GBADeserialize clears the scheduler and loads the master clock before dispatching to the
 * video unit. Reproduce that ordering so the video event is not scheduled twice. */
void oracle_prepare_deserialize(void* handle, uint32_t masterCycles) {
	struct Oracle* oracle = handle;
	mTimingClear(&oracle->gba.timing);
	oracle->gba.timing.masterCycles = masterCycles;
}

uint32_t oracle_state_next_event(void* stateVoid) {
	struct GBASerializedState* state = stateVoid;
	return (uint32_t) state->video.nextEvent;
}

uint32_t oracle_state_flags(void* stateVoid) {
	struct GBASerializedState* state = stateVoid;
	return state->video.flags;
}

uint32_t oracle_state_frame_counter(void* stateVoid) {
	struct GBASerializedState* state = stateVoid;
	return state->video.frameCounter;
}

uint8_t oracle_state_vram_byte(void* stateVoid, uint32_t address) {
	struct GBASerializedState* state = stateVoid;
	return ((uint8_t*) state->vram)[address % GBA_SIZE_VRAM];
}

uint16_t oracle_state_oam_word(void* stateVoid, uint32_t index) {
	struct GBASerializedState* state = stateVoid;
	return state->oam[index & (GBA_SIZE_OAM / 2 - 1)];
}

uint16_t oracle_state_pram_word(void* stateVoid, uint32_t index) {
	struct GBASerializedState* state = stateVoid;
	return state->pram[index & (GBA_SIZE_PALETTE_RAM / 2 - 1)];
}

void oracle_state_set_next_event(void* stateVoid, uint32_t value) {
	struct GBASerializedState* state = stateVoid;
	state->video.nextEvent = (int32_t) value;
}

void oracle_state_set_flags(void* stateVoid, uint32_t value) {
	struct GBASerializedState* state = stateVoid;
	state->video.flags = value;
}

void oracle_state_set_frame_counter(void* stateVoid, uint32_t value) {
	struct GBASerializedState* state = stateVoid;
	state->video.frameCounter = value;
}

void oracle_state_set_version(void* stateVoid, uint32_t version) {
	struct GBASerializedState* state = stateVoid;
	state->versionMagic = version;
}

void oracle_state_set_vram_byte(void* stateVoid, uint32_t address, uint8_t value) {
	struct GBASerializedState* state = stateVoid;
	((uint8_t*) state->vram)[address % GBA_SIZE_VRAM] = value;
}

void oracle_state_set_oam_word(void* stateVoid, uint32_t index, uint16_t value) {
	struct GBASerializedState* state = stateVoid;
	state->oam[index & (GBA_SIZE_OAM / 2 - 1)] = value;
}

void oracle_state_set_pram_word(void* stateVoid, uint32_t index, uint16_t value) {
	struct GBASerializedState* state = stateVoid;
	state->pram[index & (GBA_SIZE_PALETTE_RAM / 2 - 1)] = value;
}

void oracle_state_set_io(void* stateVoid, uint16_t address, uint16_t value) {
	struct GBASerializedState* state = stateVoid;
	state->io[address >> 1] = value;
}

void oracle_state_set_audio_last_sample(void* stateVoid, int32_t value) {
	struct GBASerializedState* state = stateVoid;
	state->audio.lastSample = value;
}

void oracle_copy_video_memory_to_state(void* handle, void* stateVoid) {
	struct Oracle* oracle = handle;
	struct GBASerializedState* state = stateVoid;
	memcpy(state->vram, oracle->gba.video.vram, GBA_SIZE_VRAM);
	memcpy(state->oam, oracle->gba.video.oam.raw, GBA_SIZE_OAM);
	memcpy(state->pram, oracle->gba.video.palette, GBA_SIZE_PALETTE_RAM);
}
