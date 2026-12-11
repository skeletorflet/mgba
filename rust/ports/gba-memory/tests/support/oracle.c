/* Test oracle for the GBA memory bus port.
 *
 * Compiles the unmodified src/gba/memory.c, src/gba/io.c and src/gba/savedata.c. Supplies the
 * rest of struct GBA: the flat region buffers, the renderer object, a single-event timing
 * scheduler, and deterministic stubs for the audio, timer, SIO and cart-hardware units those
 * files reach out to. Every observable seam (renderer notifications, hardware hook calls,
 * open-bus CPU state) is either recorded or exposed through the accessor API.
 *
 * struct Oracle embeds struct GBA first, so the C entry points recover the oracle from the
 * machine pointer without globals and concurrent tests stay independent. */

#include <mgba/core/core.h>
#include <mgba/core/interface.h>
#include <mgba/core/timing.h>
#include <mgba/internal/arm/arm.h>
#include <mgba/internal/arm/decoder.h>
#include <mgba/internal/defines.h>
#include <mgba/internal/gba/audio.h>
#include <mgba/internal/gba/dma.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/memory.h>
#include <mgba/internal/gba/savedata.h>
#include <mgba/internal/gba/serialize.h>
#include <mgba/internal/gba/sio.h>
#include <mgba/internal/gba/timer.h>
#include <mgba/internal/gba/video.h>
#include <mgba-util/memory.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_WRAM_SIZE 0x40000
#define ORACLE_IWRAM_SIZE 0x8000
#define ORACLE_PRAM_SIZE 0x400
#define ORACLE_VRAM_SIZE 0x20000
#define ORACLE_BIOS_SIZE 0x4000
#define ORACLE_ROM_SIZE 0x2000000
#define ORACLE_EVENT_CAPACITY 4096

enum OracleEventKind {
	ORACLE_EV_WRITE_VRAM = 1,
	ORACLE_EV_WRITE_PALETTE,
	ORACLE_EV_WRITE_OAM,
	ORACLE_EV_WRITE_VIDEO_REGISTER,
	ORACLE_EV_COW,
	ORACLE_EV_GPIO_WRITE,
	ORACLE_EV_EREADER_READ,
	ORACLE_EV_EREADER_READ_FLASH,
	ORACLE_EV_EREADER_WRITE,
	ORACLE_EV_EREADER_WRITE_FLASH,
	ORACLE_EV_TILT_READ,
	ORACLE_EV_TILT_WRITE,
	ORACLE_EV_MATRIX_WRITE,
	ORACLE_EV_MATRIX_WRITE16,
	ORACLE_EV_UNL_WRITE_ROM,
	ORACLE_EV_UNL_WRITE_SRAM,
	ORACLE_EV_CORE_CRASHED,
	ORACLE_EV_HALT,
	ORACLE_EV_STOP,
	ORACLE_EV_DMA_RECALCULATE,
	ORACLE_EV_VFAME,
	ORACLE_EV_DEBUG_PRINT,
};

struct OracleEvent {
	int kind;
	uint32_t a;
	uint32_t b;
};

struct Oracle {
	struct GBA gba;
	struct ARMCore cpu;
	struct GBAVideoRenderer renderer;
	int32_t relativeCycles;

	uint8_t* bios;
	uint8_t* wram;
	uint8_t* iwram;
	uint8_t* pram;
	uint8_t* vram;
	uint8_t* rom;

	size_t eventCount;
	struct OracleEvent events[ORACLE_EVENT_CAPACITY];
};

static struct Oracle* _oracleFromGBA(struct GBA* gba) {
	return (struct Oracle*) gba;
}

static struct Oracle* _oracleFromRenderer(struct GBAVideoRenderer* renderer) {
	return (struct Oracle*) ((char*) renderer - offsetof(struct Oracle, renderer));
}

static struct Oracle* _oracleFromCpu(struct ARMCore* cpu) {
	return (struct Oracle*) cpu->master;
}

static void _event(struct Oracle* oracle, int kind, uint32_t a, uint32_t b) {
	if (oracle->eventCount < ORACLE_EVENT_CAPACITY) {
		oracle->events[oracle->eventCount].kind = kind;
		oracle->events[oracle->eventCount].a = a;
		oracle->events[oracle->eventCount].b = b;
		++oracle->eventCount;
	}
}

/* ------------------------------------------------------------------------- */
/* Logging.                                                                   */

int mLogGenerateCategory(const char* name, const char* id) {
	UNUSED(name);
	UNUSED(id);
	return 0;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	UNUSED(category);
	UNUSED(level);
	UNUSED(format);
}

/* ------------------------------------------------------------------------- */
/* Memory helpers.                                                            */

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size);
}

void mappedMemoryFree(void* memory, size_t size) {
	UNUSED(size);
	free(memory);
}

/* ------------------------------------------------------------------------- */
/* Vector accessors for mCoreCallbacksList (no vector.c in the link).          */

size_t mCoreCallbacksListSize(const struct mCoreCallbacksList* vector) {
	return vector->size;
}

const struct mCoreCallbacks* mCoreCallbacksListGetConstPointer(
    const struct mCoreCallbacksList* vector, size_t location) {
	return &vector->vector[location];
}

/* ------------------------------------------------------------------------- */
/* Timing: one event is either armed or not.                                  */

void mTimingSchedule(struct mTiming* timing, struct mTimingEvent* event, int32_t when) {
	event->when = timing->masterCycles + (uint32_t) *timing->relativeCycles + (uint32_t) when;
	event->next = (struct mTimingEvent*) 1;
}

void mTimingScheduleAbsolute(struct mTiming* timing, struct mTimingEvent* event, int32_t when) {
	event->when = (uint32_t) when;
	event->next = (struct mTimingEvent*) 1;
}

void mTimingDeschedule(struct mTiming* timing, struct mTimingEvent* event) {
	UNUSED(timing);
	event->next = NULL;
}

bool mTimingIsScheduled(const struct mTiming* timing, const struct mTimingEvent* event) {
	UNUSED(timing);
	return event->next != NULL;
}

int32_t mTimingCurrentTime(const struct mTiming* timing) {
	return (int32_t) (timing->masterCycles + (uint32_t) *timing->relativeCycles);
}

int32_t mTimingUntil(const struct mTiming* timing, const struct mTimingEvent* event) {
	return (int32_t) (event->when - timing->masterCycles - (uint32_t) *timing->relativeCycles);
}

/* ------------------------------------------------------------------------- */
/* Renderer.                                                                  */

static uint16_t _rendererWriteVideoRegister(struct GBAVideoRenderer* renderer, uint32_t address,
                                            uint16_t value) {
	_event(_oracleFromRenderer(renderer), ORACLE_EV_WRITE_VIDEO_REGISTER, address, value);
	return value;
}

static void _rendererWriteVRAM(struct GBAVideoRenderer* renderer, uint32_t address) {
	_event(_oracleFromRenderer(renderer), ORACLE_EV_WRITE_VRAM, address, 0);
}

static void _rendererWritePalette(struct GBAVideoRenderer* renderer, uint32_t address,
                                  uint16_t value) {
	_event(_oracleFromRenderer(renderer), ORACLE_EV_WRITE_PALETTE, address, value);
}

static void _rendererWriteOAM(struct GBAVideoRenderer* renderer, uint32_t oam) {
	_event(_oracleFromRenderer(renderer), ORACLE_EV_WRITE_OAM, oam, 0);
}

static void _rendererNoop(struct GBAVideoRenderer* renderer) {
	UNUSED(renderer);
}

/* ------------------------------------------------------------------------- */
/* Audio, timer, SIO and DMA stubs.                                           */

void GBAAudioWriteSOUND1CNT_LO(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUND1CNT_HI(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUND1CNT_X(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUND2CNT_LO(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUND2CNT_HI(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUND3CNT_LO(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUND3CNT_HI(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUND3CNT_X(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUND4CNT_LO(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUND4CNT_HI(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUNDCNT_LO(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUNDCNT_HI(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUNDCNT_X(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteSOUNDBIAS(struct GBAAudio* audio, uint16_t value) {
	UNUSED(audio);
	UNUSED(value);
}
void GBAAudioWriteWaveRAM(struct GBAAudio* audio, int address, uint32_t value) {
	UNUSED(audio);
	UNUSED(address);
	UNUSED(value);
}
uint32_t GBAAudioReadWaveRAM(struct GBAAudio* audio, int address) {
	UNUSED(audio);
	UNUSED(address);
	return 0;
}
uint32_t GBAAudioWriteFIFO(struct GBAAudio* audio, int address, uint32_t value) {
	UNUSED(audio);
	UNUSED(address);
	return value;
}
void GBAAudioSampleFIFO(struct GBAAudio* audio, int fifoId, int32_t cycles) {
	UNUSED(audio);
	UNUSED(fifoId);
	UNUSED(cycles);
}
void GBAAudioSample(struct GBAAudio* audio, int32_t timestamp) {
	UNUSED(audio);
	UNUSED(timestamp);
}

#define ORACLE_AUDIO_NR(name) \
	void name(struct GBAudio* audio, uint8_t value) { \
		UNUSED(audio); \
		UNUSED(value); \
	}
ORACLE_AUDIO_NR(GBAudioWriteNR10)
ORACLE_AUDIO_NR(GBAudioWriteNR11)
ORACLE_AUDIO_NR(GBAudioWriteNR12)
ORACLE_AUDIO_NR(GBAudioWriteNR13)
ORACLE_AUDIO_NR(GBAudioWriteNR14)
ORACLE_AUDIO_NR(GBAudioWriteNR21)
ORACLE_AUDIO_NR(GBAudioWriteNR22)
ORACLE_AUDIO_NR(GBAudioWriteNR23)
ORACLE_AUDIO_NR(GBAudioWriteNR24)
ORACLE_AUDIO_NR(GBAudioWriteNR31)
ORACLE_AUDIO_NR(GBAudioWriteNR33)
ORACLE_AUDIO_NR(GBAudioWriteNR34)
ORACLE_AUDIO_NR(GBAudioWriteNR41)
ORACLE_AUDIO_NR(GBAudioWriteNR42)
ORACLE_AUDIO_NR(GBAudioWriteNR43)
ORACLE_AUDIO_NR(GBAudioWriteNR44)
#undef ORACLE_AUDIO_NR

uint16_t GBAVideoWriteDISPSTAT(struct GBAVideo* video, uint16_t value) {
	UNUSED(video);
	return value;
}

void GBATimerUpdateRegister(struct GBA* gba, int timer, int32_t cyclesLate) {
	UNUSED(gba);
	UNUSED(timer);
	UNUSED(cyclesLate);
}

void GBATimerWriteTMCNT_LO(struct GBA* gba, int timer, uint16_t value) {
	UNUSED(gba);
	UNUSED(timer);
	UNUSED(value);
}

void GBATimerWriteTMCNT_HI(struct GBA* gba, int timer, uint16_t value) {
	UNUSED(gba);
	UNUSED(timer);
	UNUSED(value);
}

void GBASIOWriteSIOCNT(struct GBASIO* sio, uint16_t value) {
	sio->siocnt = value;
}

void GBASIOWriteRCNT(struct GBASIO* sio, uint16_t value) {
	sio->rcnt = value;
}

uint16_t GBASIOWriteRegister(struct GBASIO* sio, uint32_t address, uint16_t value) {
	UNUSED(sio);
	UNUSED(address);
	return value;
}

void GBADMAInit(struct GBA* gba) {
	UNUSED(gba);
}

void GBADMAReset(struct GBA* gba) {
	UNUSED(gba);
}

uint32_t GBADMAWriteSAD(struct GBA* gba, int dma, uint32_t address) {
	UNUSED(gba);
	UNUSED(dma);
	return address;
}

uint32_t GBADMAWriteDAD(struct GBA* gba, int dma, uint32_t address) {
	UNUSED(gba);
	UNUSED(dma);
	return address;
}

uint16_t GBADMAWriteCNT_HI(struct GBA* gba, int dma, uint16_t control) {
	UNUSED(gba);
	UNUSED(dma);
	return control;
}

void GBADMASerialize(const struct GBA* gba, struct GBASerializedState* state) {
	UNUSED(gba);
	UNUSED(state);
}

void GBADMADeserialize(struct GBA* gba, const struct GBASerializedState* state) {
	UNUSED(gba);
	UNUSED(state);
}

void GBADMARecalculateCycles(struct GBA* gba) {
	_event(_oracleFromGBA(gba), ORACLE_EV_DMA_RECALCULATE, 0, 0);
}

void GBAHardwareSerialize(const struct GBACartridgeHardware* gpio, struct GBASerializedState* state) {
	UNUSED(gpio);
	UNUSED(state);
}

void GBAHardwareDeserialize(struct GBACartridgeHardware* gpio, const struct GBASerializedState* state) {
	UNUSED(gpio);
	UNUSED(state);
}

void GBAHardwareReset(struct GBACartridgeHardware* gpio) {
	UNUSED(gpio);
}

void GBAHardwareGPIOWrite(struct GBACartridgeHardware* gpio, uint32_t address, uint16_t value) {
	struct GBA* gba = (struct GBA*) ((char*) gpio - offsetof(struct GBA, memory.hw));
	_event(_oracleFromGBA(gba), ORACLE_EV_GPIO_WRITE, address, value);
}

uint8_t GBAHardwareTiltRead(struct GBACartridgeHardware* gpio, uint32_t address) {
	struct GBA* gba = (struct GBA*) ((char*) gpio - offsetof(struct GBA, memory.hw));
	_event(_oracleFromGBA(gba), ORACLE_EV_TILT_READ, address, 0);
	return 0x5A;
}

void GBAHardwareTiltWrite(struct GBACartridgeHardware* gpio, uint32_t address, uint8_t value) {
	struct GBA* gba = (struct GBA*) ((char*) gpio - offsetof(struct GBA, memory.hw));
	_event(_oracleFromGBA(gba), ORACLE_EV_TILT_WRITE, address, value);
}

void GBATestIRQ(struct GBA* gba, uint32_t cyclesLate) {
	UNUSED(gba);
	UNUSED(cyclesLate);
}

void GBATestKeypadIRQ(struct GBA* gba) {
	UNUSED(gba);
}

void GBAHalt(struct GBA* gba) {
	_event(_oracleFromGBA(gba), ORACLE_EV_HALT, 0, 0);
}

void GBAStop(struct GBA* gba) {
	_event(_oracleFromGBA(gba), ORACLE_EV_STOP, 0, 0);
}

void GBADebug(struct GBA* gba, uint16_t value) {
	UNUSED(gba);
	UNUSED(value);
}

/* ------------------------------------------------------------------------- */
/* Cart hardware stubs.                                                       */

void GBAUnlCartInit(struct GBA* gba) {
	UNUSED(gba);
}

void GBAUnlCartReset(struct GBA* gba) {
	UNUSED(gba);
}

void GBAUnlCartWriteROM(struct GBA* gba, uint32_t address, uint16_t value) {
	_event(_oracleFromGBA(gba), ORACLE_EV_UNL_WRITE_ROM, address, value);
}

void GBAUnlCartWriteSRAM(struct GBA* gba, uint32_t address, uint8_t value) {
	_event(_oracleFromGBA(gba), ORACLE_EV_UNL_WRITE_SRAM, address, value);
}

uint32_t GBAVFameGetPatternValue(uint32_t address, int bits) {
	if (bits == 8) {
		return address & 0xFF;
	}
	if (bits == 16) {
		return (address >> 1) & 0xFFFF;
	}
	return ((address >> 1) & 0xFFFF) | ((((address + 2) >> 1) & 0xFFFF) << 16);
}

void GBAMatrixWrite(struct GBA* gba, uint32_t address, uint32_t value) {
	_event(_oracleFromGBA(gba), ORACLE_EV_MATRIX_WRITE, address, value);
}

void GBAMatrixWrite16(struct GBA* gba, uint32_t address, uint16_t value) {
	_event(_oracleFromGBA(gba), ORACLE_EV_MATRIX_WRITE16, address, value);
}

void GBACartEReaderDeinit(struct GBACartEReader* ereader) {
	UNUSED(ereader);
}

void GBACartEReaderWrite(struct GBACartEReader* ereader, uint32_t address, uint16_t value) {
	struct GBA* gba = (struct GBA*) ((char*) ereader - offsetof(struct GBA, memory.ereader));
	_event(_oracleFromGBA(gba), ORACLE_EV_EREADER_WRITE, address, value);
}

void GBACartEReaderWriteFlash(struct GBACartEReader* ereader, uint32_t address, uint8_t value) {
	struct GBA* gba = (struct GBA*) ((char*) ereader - offsetof(struct GBA, memory.ereader));
	_event(_oracleFromGBA(gba), ORACLE_EV_EREADER_WRITE_FLASH, address, value);
}

uint16_t GBACartEReaderRead(struct GBACartEReader* ereader, uint32_t address) {
	struct GBA* gba = (struct GBA*) ((char*) ereader - offsetof(struct GBA, memory.ereader));
	_event(_oracleFromGBA(gba), ORACLE_EV_EREADER_READ, address, 0);
	return 0x1234;
}

uint8_t GBACartEReaderReadFlash(struct GBACartEReader* ereader, uint32_t address) {
	struct GBA* gba = (struct GBA*) ((char*) ereader - offsetof(struct GBA, memory.ereader));
	_event(_oracleFromGBA(gba), ORACLE_EV_EREADER_READ_FLASH, address, 0);
	return 0x34;
}

const uint8_t hleBios[GBA_SIZE_BIOS] = { 0 };

/* ------------------------------------------------------------------------- */
/* Oracle lifecycle.                                                          */

static void* oracleCreate(int allocate) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		abort();
	}
	if (allocate) {
		oracle->bios = calloc(1, ORACLE_BIOS_SIZE);
		oracle->wram = calloc(1, ORACLE_WRAM_SIZE);
		oracle->iwram = calloc(1, ORACLE_IWRAM_SIZE);
		oracle->pram = calloc(1, ORACLE_PRAM_SIZE);
		oracle->vram = calloc(1, ORACLE_VRAM_SIZE);
		oracle->rom = calloc(1, ORACLE_ROM_SIZE);
		if (!oracle->bios || !oracle->wram || !oracle->iwram || !oracle->pram || !oracle->vram ||
		    !oracle->rom) {
			abort();
		}
	}

	struct GBA* gba = &oracle->gba;
	gba->cpu = &oracle->cpu;
	oracle->cpu.master = (struct mCPUComponent*) gba;
	gba->memory.bios = (uint32_t*) oracle->bios;
	gba->memory.wram = (uint32_t*) oracle->wram;
	gba->memory.iwram = (uint32_t*) oracle->iwram;
	gba->memory.rom = (uint32_t*) oracle->rom;
	gba->memory.io[GBA_REG(DISPCNT)] = 0;

	gba->video.p = gba;
	gba->video.vram = oracle->vram;
	gba->video.renderer = &oracle->renderer;
	oracle->renderer.init = _rendererNoop;
	oracle->renderer.reset = _rendererNoop;
	oracle->renderer.deinit = _rendererNoop;
	oracle->renderer.writeVideoRegister = _rendererWriteVideoRegister;
	oracle->renderer.writeVRAM = _rendererWriteVRAM;
	oracle->renderer.writePalette = _rendererWritePalette;
	oracle->renderer.writeOAM = _rendererWriteOAM;
	oracle->renderer.palette = gba->video.palette;
	oracle->renderer.vram = (uint16_t*) oracle->vram;
	oracle->renderer.oam = &gba->video.oam;

	gba->timing.relativeCycles = &oracle->relativeCycles;
	gba->audio.enable = true;
	gba->isPristine = false;
	gba->idleOptimization = IDLE_LOOP_IGNORE;
	gba->memory.agbPrintBuffer = NULL;
	gba->memory.agbPrintBufferBackup = NULL;
	gba->memory.savedata.p = gba;
	GBASavedataInit(&gba->memory.savedata, NULL);

	static const char baseWaitstates[16] = { 0, 0, 2, 0, 0, 0, 0, 0, 4, 4, 4, 4, 4, 4, 4 };
	static const char baseWaitstates32[16] = { 0, 0, 5, 0, 0, 1, 1, 0, 7, 7, 9, 9, 13, 13, 9 };
	static const char baseWaitstatesSeq[16] = { 0, 0, 2, 0, 0, 0, 0, 0, 2, 2, 4, 4, 8, 8, 4 };
	static const char baseWaitstatesSeq32[16] = { 0, 0, 5, 0, 0, 1, 1, 0, 5, 5, 9, 9, 17, 17, 9 };
	int i;
	for (i = 0; i < 16; ++i) {
		gba->memory.waitstatesNonseq16[i] = baseWaitstates[i];
		gba->memory.waitstatesSeq16[i] = baseWaitstatesSeq[i];
		gba->memory.waitstatesNonseq32[i] = baseWaitstates32[i];
		gba->memory.waitstatesSeq32[i] = baseWaitstatesSeq32[i];
	}
	gba->memory.activeRegion = 0;
	GBAAdjustWaitstates(gba, 0);
	gba->memory.activeRegion = -1;
	gba->memory.prefetch = false;
	gba->memory.lastPrefetchedPc = 0;
	gba->memory.biosPrefetch = 0;

	GBAIOInit(gba);
	return oracle;
}

void* oracle_new(void) {
	return oracleCreate(1);
}

void* oracle_new_light(void) {
	return oracleCreate(0);
}

void oracle_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	GBASavedataDeinit(&oracle->gba.memory.savedata);
	if (oracle->gba.memory.agbPrintBuffer) {
		free(oracle->gba.memory.agbPrintBuffer);
	}
	if (oracle->gba.memory.agbPrintBufferBackup) {
		free(oracle->gba.memory.agbPrintBufferBackup);
	}
	free(oracle->bios);
	free(oracle->wram);
	free(oracle->iwram);
	free(oracle->pram);
	free(oracle->vram);
	free(oracle->rom);
	free(oracle);
}

/* ------------------------------------------------------------------------- */
/* State loading and inspection.                                              */

void oracle_set_bios(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	if (size > ORACLE_BIOS_SIZE) {
		size = ORACLE_BIOS_SIZE;
	}
	memcpy(oracle->bios, data, size);
}

void oracle_set_wram(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	if (size > ORACLE_WRAM_SIZE) {
		size = ORACLE_WRAM_SIZE;
	}
	memcpy(oracle->wram, data, size);
}

void oracle_set_iwram(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	if (size > ORACLE_IWRAM_SIZE) {
		size = ORACLE_IWRAM_SIZE;
	}
	memcpy(oracle->iwram, data, size);
}

void oracle_set_io(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	if (size > sizeof(oracle->gba.memory.io)) {
		size = sizeof(oracle->gba.memory.io);
	}
	memcpy(oracle->gba.memory.io, data, size);
}

void oracle_set_pram(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	if (size > ORACLE_PRAM_SIZE) {
		size = ORACLE_PRAM_SIZE;
	}
	memcpy(oracle->gba.video.palette, data, size);
}

void oracle_set_vram(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	if (size > ORACLE_VRAM_SIZE) {
		size = ORACLE_VRAM_SIZE;
	}
	memcpy(oracle->vram, data, size);
}

void oracle_set_oam(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	if (size > sizeof(oracle->gba.video.oam.raw)) {
		size = sizeof(oracle->gba.video.oam.raw);
	}
	memcpy(oracle->gba.video.oam.raw, data, size);
}

void oracle_set_rom(void* handle, const uint8_t* data, size_t size, uint32_t mask) {
	struct Oracle* oracle = handle;
	if (size > ORACLE_ROM_SIZE) {
		size = ORACLE_ROM_SIZE;
	}
	memcpy(oracle->rom, data, size);
	oracle->gba.memory.romSize = size;
	oracle->gba.memory.romMask = mask;
}

void oracle_set_savedata_type(void* handle, int type) {
	struct GBASavedata* savedata = &((struct Oracle*) handle)->gba.memory.savedata;
	switch (type) {
	case GBA_SAVEDATA_SRAM:
		savedata->type = GBA_SAVEDATA_AUTODETECT;
		GBASavedataInitSRAM(savedata);
		break;
	case GBA_SAVEDATA_SRAM512:
		savedata->type = GBA_SAVEDATA_AUTODETECT;
		GBASavedataInitSRAM512(savedata);
		break;
	case GBA_SAVEDATA_FLASH512:
	case GBA_SAVEDATA_FLASH1M:
		savedata->type = (enum GBASavedataType) type;
		GBASavedataInitFlash(savedata);
		break;
	case GBA_SAVEDATA_EEPROM:
	case GBA_SAVEDATA_EEPROM512:
		savedata->type = (enum GBASavedataType) type;
		GBASavedataInitEEPROM(savedata);
		break;
	default:
		savedata->type = (enum GBASavedataType) type;
		break;
	}
}

int oracle_savedata_type(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.savedata.type;
}

void oracle_savedata_init_kind(void* handle, int kind) {
	struct GBASavedata* savedata = &((struct Oracle*) handle)->gba.memory.savedata;
	if (savedata->type != GBA_SAVEDATA_AUTODETECT) {
		return;
	}
	switch (kind) {
	case 0:
		GBASavedataInitSRAM(savedata);
		break;
	case 1:
		GBASavedataInitFlash(savedata);
		break;
	case 2:
		GBASavedataInitEEPROM(savedata);
		break;
	default:
		break;
	}
}

const uint8_t* oracle_savedata_data_ptr(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.savedata.data;
}

size_t oracle_savedata_data_size(void* handle) {
	return GBASavedataSize(&((struct Oracle*) handle)->gba.memory.savedata);
}

uint8_t oracle_savedata_read_data(void* handle, uint32_t offset) {
	struct GBASavedata* savedata = &((struct Oracle*) handle)->gba.memory.savedata;
	if (!savedata->data) {
		return 0;
	}
	return savedata->data[offset];
}

void oracle_savedata_write_data(void* handle, uint32_t offset, uint8_t value) {
	struct GBASavedata* savedata = &((struct Oracle*) handle)->gba.memory.savedata;
	if (savedata->data) {
		savedata->data[offset] = value;
	}
}

uint16_t oracle_savedata_read_eeprom(void* handle) {
	return GBASavedataReadEEPROM(&((struct Oracle*) handle)->gba.memory.savedata);
}

void oracle_savedata_write_eeprom(void* handle, uint16_t value, uint32_t size) {
	GBASavedataWriteEEPROM(&((struct Oracle*) handle)->gba.memory.savedata, value, size);
}

uint8_t oracle_savedata_read_flash(void* handle, uint16_t address) {
	return GBASavedataReadFlash(&((struct Oracle*) handle)->gba.memory.savedata, address);
}

void oracle_savedata_write_flash(void* handle, uint16_t address, uint8_t value) {
	GBASavedataWriteFlash(&((struct Oracle*) handle)->gba.memory.savedata, address, value);
}

void oracle_savedata_mark_dirty(void* handle) {
	struct GBASavedata* savedata = &((struct Oracle*) handle)->gba.memory.savedata;
	savedata->dirty |= mSAVEDATA_DIRT_NEW;
}

uint32_t oracle_savedata_dirty(void* handle) {
	return (uint32_t) ((struct Oracle*) handle)->gba.memory.savedata.dirty;
}

/* ------------------------------------------------------------------------- */
/* Configuration.                                                             */

void oracle_config(void* handle, uint32_t pc, int thumb, uint32_t prefetch0,
                   uint32_t prefetch1, int performingDMA, uint32_t bus, uint32_t dmaPC,
                   int activeRegion, int prefetch, int32_t seq16, int32_t nonseq16) {
	struct Oracle* oracle = handle;
	struct GBA* gba = &oracle->gba;
	oracle->cpu.gprs[ARM_PC] = (int32_t) pc;
	oracle->cpu.executionMode = thumb ? MODE_THUMB : MODE_ARM;
	oracle->cpu.prefetch[0] = prefetch0;
	oracle->cpu.prefetch[1] = prefetch1;
	oracle->cpu.cpsr.t = thumb ? 1 : 0;
	gba->performingDMA = performingDMA;
	gba->bus = bus;
	gba->dmaPC = dmaPC;
	gba->memory.activeRegion = activeRegion;
	gba->memory.prefetch = prefetch != 0;
	oracle->cpu.memory.activeSeqCycles16 = seq16;
	oracle->cpu.memory.activeNonseqCycles16 = nonseq16;
	oracle->cpu.memory.activeSeqCycles32 = seq16;
	oracle->cpu.memory.activeNonseqCycles32 = nonseq16;
}

void oracle_set_video(void* handle, uint32_t stallMask, int32_t eventWhen, uint32_t masterCycles,
                      int32_t relativeCycles, int32_t vcount) {
	struct Oracle* oracle = handle;
	oracle->gba.video.stallMask = stallMask;
	oracle->gba.video.event.when = (uint32_t) eventWhen;
	oracle->gba.timing.masterCycles = masterCycles;
	oracle->relativeCycles = relativeCycles;
	oracle->gba.video.vcount = vcount;
}

void oracle_set_hardware(void* handle, int devices, int unlType) {
	struct Oracle* oracle = handle;
	oracle->gba.memory.hw.devices = (enum GBAHardwareDevice) devices;
	oracle->gba.memory.unl.type = (enum GBAUnlCartType) unlType;
}

void oracle_set_matrix_size(void* handle, uint32_t size) {
	((struct Oracle*) handle)->gba.memory.matrix.size = size;
}

void oracle_select_region(void* handle, uint32_t address) {
	struct Oracle* oracle = handle;
	struct GBA* gba = &oracle->gba;
	struct GBAMemory* memory = &gba->memory;
	int newRegion = (int) (address >> BASE_OFFSET);
	memory->lastPrefetchedPc = 0;
	if (newRegion == memory->activeRegion) {
		if (oracle->cpu.cpsr.t) {
			oracle->cpu.memory.activeMask |= 2;
		} else {
			oracle->cpu.memory.activeMask &= -4;
		}
		if (newRegion < GBA_REGION_ROM0 ||
		    (address & (GBA_SIZE_ROM0 - 1)) < memory->romSize) {
			return;
		}
	}
	if (memory->activeRegion == GBA_REGION_BIOS) {
		memory->biosPrefetch = oracle->cpu.prefetch[1];
	}
	memory->activeRegion = newRegion;
	switch (newRegion) {
	case GBA_REGION_BIOS:
		oracle->cpu.memory.accessSource = mACCESS_SYSTEM;
		oracle->cpu.memory.activeMask = GBA_SIZE_BIOS - 1;
		break;
	case GBA_REGION_EWRAM:
		oracle->cpu.memory.accessSource = mACCESS_PROGRAM;
		oracle->cpu.memory.activeMask = GBA_SIZE_EWRAM - 1;
		break;
	case GBA_REGION_IWRAM:
		oracle->cpu.memory.accessSource = mACCESS_PROGRAM;
		oracle->cpu.memory.activeMask = GBA_SIZE_IWRAM - 1;
		break;
	case GBA_REGION_PALETTE_RAM:
		oracle->cpu.memory.accessSource = mACCESS_PROGRAM;
		oracle->cpu.memory.activeMask = GBA_SIZE_PALETTE_RAM - 1;
		break;
	case GBA_REGION_VRAM:
		oracle->cpu.memory.accessSource = mACCESS_PROGRAM;
		oracle->cpu.memory.activeMask = (address & 0x10000) ? 0x7FFF : 0xFFFF;
		break;
	case GBA_REGION_OAM:
		oracle->cpu.memory.accessSource = mACCESS_PROGRAM;
		oracle->cpu.memory.activeMask = GBA_SIZE_OAM - 1;
		break;
	case GBA_REGION_ROM0:
	case GBA_REGION_ROM0_EX:
	case GBA_REGION_ROM1:
	case GBA_REGION_ROM1_EX:
	case GBA_REGION_ROM2:
	case GBA_REGION_ROM2_EX:
		oracle->cpu.memory.accessSource = mACCESS_PROGRAM;
		oracle->cpu.memory.activeMask = memory->romMask;
		if ((address & (GBA_SIZE_ROM0 - 1)) < memory->romSize) {
			break;
		}
		if ((address & 0x00FFFFFE) == AGB_PRINT_FLUSH_ADDR && memory->agbPrintProtect == 0x20) {
			oracle->cpu.memory.activeMask = 3;
			break;
		}
		// fall through
	default:
		memory->activeRegion = -1;
		oracle->cpu.memory.accessSource = mACCESS_UNKNOWN;
		oracle->cpu.memory.activeMask = 0;
		return;
	}
	oracle->cpu.memory.activeMask &= -(oracle->cpu.cpsr.t ? 2 : 4);
	oracle->cpu.memory.activeSeqCycles32 = memory->waitstatesSeq32[memory->activeRegion];
	oracle->cpu.memory.activeSeqCycles16 = memory->waitstatesSeq16[memory->activeRegion];
	oracle->cpu.memory.activeNonseqCycles32 = memory->waitstatesNonseq32[memory->activeRegion];
	oracle->cpu.memory.activeNonseqCycles16 = memory->waitstatesNonseq16[memory->activeRegion];
}

void oracle_adjust_waitstates(void* handle, uint16_t parameters) {
	GBAAdjustWaitstates(&((struct Oracle*) handle)->gba, parameters);
}

void oracle_adjust_ewram(void* handle, uint16_t parameters) {
	GBAAdjustEWRAMWaitstates(&((struct Oracle*) handle)->gba, parameters);
}

/* ------------------------------------------------------------------------- */
/* Bus access.                                                                */

uint32_t oracle_load32(void* handle, uint32_t address, int* cycles) {
	return GBALoad32(&((struct Oracle*) handle)->cpu, address, cycles);
}

uint32_t oracle_load16(void* handle, uint32_t address, int* cycles) {
	return GBALoad16(&((struct Oracle*) handle)->cpu, address, cycles);
}

uint32_t oracle_load8(void* handle, uint32_t address, int* cycles) {
	return GBALoad8(&((struct Oracle*) handle)->cpu, address, cycles);
}

uint32_t oracle_load_bad(void* handle) {
	return GBALoadBad(&((struct Oracle*) handle)->cpu);
}

void oracle_store32(void* handle, uint32_t address, uint32_t value, int* cycles) {
	GBAStore32(&((struct Oracle*) handle)->cpu, address, (int32_t) value, cycles);
}

void oracle_store16(void* handle, uint32_t address, uint16_t value, int* cycles) {
	GBAStore16(&((struct Oracle*) handle)->cpu, address, (int16_t) value, cycles);
}

void oracle_store8(void* handle, uint32_t address, uint8_t value, int* cycles) {
	GBAStore8(&((struct Oracle*) handle)->cpu, address, (int8_t) value, cycles);
}

uint32_t oracle_load_multiple(void* handle, uint32_t address, int mask, int direction,
                              int* cycles) {
	return GBALoadMultiple(&((struct Oracle*) handle)->cpu, address, mask,
	                       (enum LSMDirection) direction, cycles);
}

uint32_t oracle_store_multiple(void* handle, uint32_t address, int mask, int direction,
                               int* cycles) {
	return GBAStoreMultiple(&((struct Oracle*) handle)->cpu, address, mask,
	                        (enum LSMDirection) direction, cycles);
}

uint32_t oracle_view32(void* handle, uint32_t address) {
	return GBAView32(&((struct Oracle*) handle)->cpu, address);
}

uint16_t oracle_view16(void* handle, uint32_t address) {
	return GBAView16(&((struct Oracle*) handle)->cpu, address);
}

uint8_t oracle_view8(void* handle, uint32_t address) {
	return GBAView8(&((struct Oracle*) handle)->cpu, address);
}

int32_t oracle_patch32(void* handle, uint32_t address, uint32_t value) {
	int32_t old = 0;
	GBAPatch32(&((struct Oracle*) handle)->cpu, address, (int32_t) value, &old);
	return old;
}

int16_t oracle_patch16(void* handle, uint32_t address, uint16_t value) {
	int16_t old = 0;
	GBAPatch16(&((struct Oracle*) handle)->cpu, address, (int16_t) value, &old);
	return old;
}

int8_t oracle_patch8(void* handle, uint32_t address, uint8_t value) {
	int8_t old = 0;
	GBAPatch8(&((struct Oracle*) handle)->cpu, address, (int8_t) value, &old);
	return old;
}

/* ------------------------------------------------------------------------- */
/* IO peer.                                                                   */

uint16_t oracle_io_read(void* handle, uint32_t address) {
	return GBAIORead(&((struct Oracle*) handle)->gba, address);
}

uint16_t oracle_io_peek(void* handle, uint32_t address) {
	return ((struct Oracle*) handle)->gba.memory.io[(address & 0x3FF) >> 1];
}

void oracle_io_write(void* handle, uint32_t address, uint16_t value) {
	GBAIOWrite(&((struct Oracle*) handle)->gba, address, value);
}

void oracle_io_write8(void* handle, uint32_t address, uint8_t value) {
	GBAIOWrite8(&((struct Oracle*) handle)->gba, address, value);
}

void oracle_io_write32(void* handle, uint32_t address, uint32_t value) {
	GBAIOWrite32(&((struct Oracle*) handle)->gba, address, value);
}

/* ------------------------------------------------------------------------- */
/* State accessors.                                                           */

int oracle_active_region(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.activeRegion;
}

int oracle_prefetch(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.prefetch ? 1 : 0;
}

uint32_t oracle_last_prefetched_pc(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.lastPrefetchedPc;
}

uint32_t oracle_bios_prefetch(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.biosPrefetch;
}

uint32_t oracle_rom_size(void* handle) {
	return (uint32_t) ((struct Oracle*) handle)->gba.memory.romSize;
}

uint32_t oracle_rom_mask(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.romMask;
}

uint32_t oracle_pc(void* handle) {
	return (uint32_t) ((struct Oracle*) handle)->cpu.gprs[ARM_PC];
}

uint32_t oracle_gpr(void* handle, int index) {
	return (uint32_t) ((struct Oracle*) handle)->cpu.gprs[index];
}

int oracle_waitstate(void* handle, int table, int region) {
	struct GBAMemory* memory = &((struct Oracle*) handle)->gba.memory;
	switch (table) {
	case 0:
		return memory->waitstatesSeq32[region];
	case 1:
		return memory->waitstatesSeq16[region];
	case 2:
		return memory->waitstatesNonseq32[region];
	case 3:
		return memory->waitstatesNonseq16[region];
	default:
		return 0;
	}
}

int oracle_cpu_seq16(void* handle) {
	return ((struct Oracle*) handle)->cpu.memory.activeSeqCycles16;
}

int oracle_cpu_nonseq16(void* handle) {
	return ((struct Oracle*) handle)->cpu.memory.activeNonseqCycles16;
}

int oracle_cpu_seq32(void* handle) {
	return ((struct Oracle*) handle)->cpu.memory.activeSeqCycles32;
}

int oracle_cpu_nonseq32(void* handle) {
	return ((struct Oracle*) handle)->cpu.memory.activeNonseqCycles32;
}

int oracle_performing_dma(void* handle) {
	return ((struct Oracle*) handle)->gba.performingDMA;
}

uint32_t oracle_agb_print_protect(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.agbPrintProtect;
}

uint32_t oracle_agb_print_base(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.agbPrintBase;
}

int oracle_agb_print_has_buffer(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.agbPrintBuffer != NULL;
}

uint32_t oracle_agb_print_ctx(void* handle, int index) {
	struct GBAPrintContext* ctx = &((struct Oracle*) handle)->gba.memory.agbPrintCtx;
	switch (index) {
	case 0:
		return ctx->request;
	case 1:
		return ctx->bank;
	case 2:
		return ctx->get;
	case 3:
		return ctx->put;
	default:
		return 0;
	}
}

const uint8_t* oracle_wram_ptr(void* handle) {
	return ((struct Oracle*) handle)->wram;
}

const uint8_t* oracle_iwram_ptr(void* handle) {
	return ((struct Oracle*) handle)->iwram;
}

const uint8_t* oracle_bios_ptr(void* handle) {
	return ((struct Oracle*) handle)->bios;
}

const uint8_t* oracle_pram_ptr(void* handle) {
	return (const uint8_t*) ((struct Oracle*) handle)->gba.video.palette;
}

const uint8_t* oracle_vram_ptr(void* handle) {
	return ((struct Oracle*) handle)->vram;
}

const uint8_t* oracle_oam_ptr(void* handle) {
	return (const uint8_t*) ((struct Oracle*) handle)->gba.video.oam.raw;
}

const uint8_t* oracle_rom_ptr(void* handle) {
	return ((struct Oracle*) handle)->rom;
}

const uint16_t* oracle_io_ptr(void* handle) {
	return ((struct Oracle*) handle)->gba.memory.io;
}

size_t oracle_event_count(void* handle) {
	return ((struct Oracle*) handle)->eventCount;
}

int oracle_event_kind(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	if (index >= oracle->eventCount) {
		return 0;
	}
	return oracle->events[index].kind;
}

uint32_t oracle_event_a(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	if (index >= oracle->eventCount) {
		return 0;
	}
	return oracle->events[index].a;
}

uint32_t oracle_event_b(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	if (index >= oracle->eventCount) {
		return 0;
	}
	return oracle->events[index].b;
}

void oracle_clear_events(void* handle) {
	((struct Oracle*) handle)->eventCount = 0;
}

void oracle_reset_memory(void* handle) {
	struct Oracle* oracle = handle;
	struct GBAMemory* memory = &oracle->gba.memory;
	memory->activeRegion = -1;
	memory->prefetch = false;
	memory->lastPrefetchedPc = 0;
	memory->biosPrefetch = 0;
	memory->agbPrintProtect = 0;
	memory->agbPrintBase = 0;
	memset(&memory->agbPrintCtx, 0, sizeof(memory->agbPrintCtx));
	oracle->gba.performingDMA = 0;
	oracle->gba.bus = 0;
	oracle->gba.dmaPC = 0;
	oracle->gba.video.stallMask = 0;
	oracle->gba.timing.masterCycles = 0;
	oracle->relativeCycles = 0;
	oracle->eventCount = 0;
}

void oracle_print_flush(void* handle) {
	GBAPrintFlush(&((struct Oracle*) handle)->gba);
}

void oracle_set_gpr(void* handle, int index, uint32_t value) {
	((struct Oracle*) handle)->cpu.gprs[index] = (int32_t) value;
}

void oracle_set_pc(void* handle, uint32_t value) {
	((struct Oracle*) handle)->cpu.gprs[ARM_PC] = (int32_t) value;
}

void ARMDecodeThumb(uint16_t opcode, struct ARMInstructionInfo* info) {
	UNUSED(opcode);
	if (info) {
		memset(info, 0, sizeof(*info));
	}
}

size_t mCoreCallbacksListSize(const struct mCoreCallbacksList* vector);
struct mCoreCallbacks* mCoreCallbacksListGetPointer(struct mCoreCallbacksList* vector,
                                                    size_t location) {
	return &vector->vector[location];
}

int _mLOG_CAT_GBA_HW;
int _mLOG_CAT_GBA_DEBUG;

uint32_t oracle_active_mask(void* handle) {
	return ((struct Oracle*) handle)->cpu.memory.activeMask;
}
