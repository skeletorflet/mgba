/* Test oracle for the GBA I/O port.
 *
 * src/gba/io.c is compiled unmodified together with the unit files its arms call: timer.c,
 * dma.c, video.c, audio.c + the PSG core gb/audio.c, sio.c + the GBP driver, and the real
 * timing/circle-buffer/audio-buffer/hash utilities. This file supplies only the emulator-core
 * seams those files reach for:
 *
 *  - allocation of struct GBA, its flat memory blocks and struct ARMCore;
 *  - the IO block's machine services (IRQ/HALT/STOP/DEBUG/waitstates/keypad IRQ, open bus);
 *  - the memory load/store function pointers DMA uses;
 *  - logging, sync and audio-buffer hooks.
 *
 * struct Oracle has struct GBA as its first member, so every seam can recover the oracle by a
 * plain pointer cast without globals; concurrent tests stay independent.
 */

#include <mgba/core/cache-set.h>
#include <mgba/core/cpu.h>
#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/sync.h>
#include <mgba/core/timing.h>
#include <mgba/internal/arm/arm.h>
#include <mgba/internal/gba/audio.h>
#include <mgba/internal/gba/cart/gpio.h>
#include <mgba/internal/gba/serialize.h>
#include <mgba/internal/gba/dma.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/memory.h>
#include <mgba/internal/gba/savedata.h>
#include <mgba/internal/gba/sio.h>
#include <mgba/internal/gba/timer.h>
#include <mgba/internal/gba/video.h>
#include <mgba/internal/gba/renderers/cache-set.h>
#include <mgba-util/audio-buffer.h>
#include <mgba-util/memory.h>
#include <mgba-util/vector.h>

#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_EVENT_CAPACITY 262144

enum OracleEventKind {
	ORACLE_EV_IRQ = 1,
	ORACLE_EV_TEST_IRQ,
	ORACLE_EV_HALT,
	ORACLE_EV_STOP,
	ORACLE_EV_DEBUG,
	ORACLE_EV_DEBUG_SEND,
	ORACLE_EV_WAITSTATES,
	ORACLE_EV_EWRAM_WAITSTATES,
	ORACLE_EV_KEYS_READ,
	ORACLE_EV_READ_KEYS,
	ORACLE_EV_LOAD_BAD,
	ORACLE_EV_INTERRUPT,
};

struct OracleEvent {
	int kind;
	uint32_t a;
	uint32_t b;
};

struct Oracle {
	struct GBA gba;
	int32_t relativeCycles;
	int32_t nextEvent;
	struct ARMCore cpu;
	struct GBAVideoRenderer renderer;
	struct mKeyCallback keyCallback;

	uint8_t* wram;
	uint8_t* iwram;
	uint8_t* rom;
	uint8_t* vram;
	uint16_t palette[0x200];
	uint8_t oam[0x400];

	uint16_t openBus;
	uint16_t keyCallbackValue;

	size_t eventCount;
	struct OracleEvent events[ORACLE_EVENT_CAPACITY];
};

DEFINE_VECTOR(mCoreCallbacksList, struct mCoreCallbacks);

static struct Oracle* _oracle(struct GBA* gba) {
	return (struct Oracle*) gba;
}

static struct Oracle* _oracleFromCpu(struct ARMCore* cpu) {
	return (struct Oracle*) cpu->master;
}

static void _event(struct Oracle* oracle, int kind, uint32_t a, uint32_t b) {
	if (oracle->eventCount < ORACLE_EVENT_CAPACITY) {
		oracle->events[oracle->eventCount].kind = kind;
		oracle->events[oracle->eventCount].a = a;
		oracle->events[oracle->eventCount].b = b;
	}
	++oracle->eventCount;
}

/* ------------------------------------------------------------------------- */
/* Logging stubs.                                                            */

int _mLOG_CAT_GBA_MEM;
const uint32_t GBASavestateMagic = 0x01000000;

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

/* ------------------------------------------------------------------------- */
/* Sync stubs. The machine never blocks.                                     */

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

void mCoreSyncPostFrame(struct mCoreSync* sync) {
	(void) sync;
}

bool mCoreSyncWaitFrameStart(struct mCoreSync* sync) {
	(void) sync;
	return false;
}

void mCoreSyncWaitFrameEnd(struct mCoreSync* sync) {
	(void) sync;
}

/* ------------------------------------------------------------------------- */
/* Machine services.                                                         */

void GBARaiseIRQ(struct GBA* gba, enum GBAIRQ irq, uint32_t cyclesLate) {
	_event(_oracle(gba), ORACLE_EV_IRQ, (uint32_t) irq, cyclesLate);
}

void GBATestIRQ(struct GBA* gba, uint32_t cyclesLate) {
	_event(_oracle(gba), ORACLE_EV_TEST_IRQ, cyclesLate, 0);
}

void GBAHalt(struct GBA* gba) {
	_event(_oracle(gba), ORACLE_EV_HALT, 0, 0);
}

void GBAStop(struct GBA* gba) {
	_event(_oracle(gba), ORACLE_EV_STOP, 0, 0);
}

void GBADebug(struct GBA* gba, uint16_t value) {
	struct Oracle* oracle = _oracle(gba);
	gba->debugFlags = value;
	if (GBADebugFlagsIsSend(gba->debugFlags)) {
		_event(oracle, ORACLE_EV_DEBUG_SEND, gba->debugFlags, 0);
		memset(gba->debugString, 0, sizeof(gba->debugString));
	}
	gba->debugFlags = GBADebugFlagsClearSend(gba->debugFlags);
}

void GBAInterrupt(struct GBA* gba) {
	_event(_oracle(gba), ORACLE_EV_INTERRUPT, 0, 0);
}

void GBAAdjustWaitstates(struct GBA* gba, uint16_t parameters) {
	_event(_oracle(gba), ORACLE_EV_WAITSTATES, parameters, 0);
}

void GBAAdjustEWRAMWaitstates(struct GBA* gba, uint16_t parameters) {
	_event(_oracle(gba), ORACLE_EV_EWRAM_WAITSTATES, parameters, 0);
}

void GBATestKeypadIRQ(struct GBA* gba) {
	uint16_t keysLast = gba->keysLast;
	uint16_t keysActive = gba->keysActive;

	uint16_t keycnt = gba->memory.io[GBA_REG(KEYCNT)];
	if (!(keycnt & 0x4000)) {
		return;
	}
	gba->keysLast = keysActive;
	int isAnd = keycnt & 0x8000;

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

static void _oracleKeysRead(void* context) {
	struct Oracle* oracle = context;
	_event(oracle, ORACLE_EV_KEYS_READ, 0, 0);
}

static uint16_t _oracleReadKeys(struct mKeyCallback* callback) {
	/* The callback pointer is embedded in struct Oracle at a known offset. */
	struct Oracle* owner = (struct Oracle*) ((char*) callback - offsetof(struct Oracle, keyCallback));
	_event(owner, ORACLE_EV_READ_KEYS, owner->keyCallbackValue, 0);
	return owner->keyCallbackValue;
}

/* ------------------------------------------------------------------------- */
/* Video/audio/SIO seams video.c and audio.c reference.                      */

void GBAFrameStarted(struct GBA* gba) {
	(void) gba;
}

void GBAFrameEnded(struct GBA* gba) {
	(void) gba;
}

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

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size);
}

void mappedMemoryFree(void* memory, size_t size) {
	(void) size;
	free(memory);
}

void GBAHardwareSerialize(const struct GBACartridgeHardware* gpio, struct GBASerializedState* state) {
	(void) gpio;
	(void) state;
}

void GBAHardwareDeserialize(struct GBACartridgeHardware* gpio, const struct GBASerializedState* state) {
	(void) gpio;
	(void) state;
}

/* ------------------------------------------------------------------------- */
/* Open bus and the DMA memory interface.                                    */

uint32_t GBALoadBad(struct ARMCore* cpu) {
	struct Oracle* oracle = _oracleFromCpu(cpu);
	_event(oracle, ORACLE_EV_LOAD_BAD, 0, 0);
	return oracle->openBus;
}

static uint8_t _load8(struct Oracle* oracle, uint32_t address) {
	switch (address >> 24) {
	case GBA_REGION_EWRAM:
		return oracle->wram[address & (GBA_SIZE_EWRAM - 1)];
	case GBA_REGION_IWRAM:
		return oracle->iwram[address & (GBA_SIZE_IWRAM - 1)];
	case GBA_REGION_IO:
		return (GBAIORead(&oracle->gba, address & 0xFFFE) >> ((address & 1) << 3)) & 0xFF;
	case GBA_REGION_PALETTE_RAM:
		return ((const uint8_t*) oracle->palette)[address & (0x400 - 1)];
	case GBA_REGION_VRAM:
		return oracle->vram[address & (GBA_SIZE_VRAM - 1)];
	case GBA_REGION_OAM:
		return oracle->oam[address & (0x400 - 1)];
	case GBA_REGION_ROM0:
	case GBA_REGION_ROM0_EX:
	case GBA_REGION_ROM1:
	case GBA_REGION_ROM1_EX:
	case GBA_REGION_ROM2:
	case GBA_REGION_ROM2_EX:
		return oracle->rom[address & 0x00FFFFFF];
	default:
		return (uint8_t) oracle->openBus;
	}
}

static uint32_t _load16(struct Oracle* oracle, uint32_t address) {
	switch (address >> 24) {
	case GBA_REGION_EWRAM:
		return (uint32_t) oracle->wram[address & (GBA_SIZE_EWRAM - 2)]
		     | ((uint32_t) oracle->wram[(address & (GBA_SIZE_EWRAM - 2)) + 1] << 8);
	case GBA_REGION_IWRAM:
		return (uint32_t) oracle->iwram[address & (GBA_SIZE_IWRAM - 2)]
		     | ((uint32_t) oracle->iwram[(address & (GBA_SIZE_IWRAM - 2)) + 1] << 8);
	case GBA_REGION_IO:
		return GBAIORead(&oracle->gba, address & 0xFFFFFE);
	case GBA_REGION_PALETTE_RAM:
		return oracle->palette[(address & (0x400 - 2)) >> 1];
	case GBA_REGION_VRAM:
		return (uint32_t) oracle->vram[address & (GBA_SIZE_VRAM - 2)]
		     | ((uint32_t) oracle->vram[(address & (GBA_SIZE_VRAM - 2)) + 1] << 8);
	case GBA_REGION_OAM:
		return (uint32_t) oracle->oam[address & (0x400 - 2)]
		     | ((uint32_t) oracle->oam[(address & (0x400 - 2)) + 1] << 8);
	case GBA_REGION_ROM0:
	case GBA_REGION_ROM0_EX:
	case GBA_REGION_ROM1:
	case GBA_REGION_ROM1_EX:
	case GBA_REGION_ROM2:
	case GBA_REGION_ROM2_EX: {
		uint32_t offset = address & 0x00FFFFFE;
		return (uint32_t) oracle->rom[offset] | ((uint32_t) oracle->rom[offset + 1] << 8);
	}
	default:
		return oracle->openBus;
	}
}

static uint32_t _load32(struct Oracle* oracle, uint32_t address) {
	switch (address >> 24) {
	case GBA_REGION_EWRAM:
		address &= GBA_SIZE_EWRAM - 4;
		return (uint32_t) oracle->wram[address] | ((uint32_t) oracle->wram[address + 1] << 8)
		     | ((uint32_t) oracle->wram[address + 2] << 16) | ((uint32_t) oracle->wram[address + 3] << 24);
	case GBA_REGION_IWRAM:
		address &= GBA_SIZE_IWRAM - 4;
		return (uint32_t) oracle->iwram[address] | ((uint32_t) oracle->iwram[address + 1] << 8)
		     | ((uint32_t) oracle->iwram[address + 2] << 16) | ((uint32_t) oracle->iwram[address + 3] << 24);
	case GBA_REGION_IO:
		return (uint32_t) GBAIORead(&oracle->gba, address & 0x00FFFFFC)
		     | ((uint32_t) GBAIORead(&oracle->gba, (address & 0x00FFFFFC) | 2) << 16);
	case GBA_REGION_PALETTE_RAM:
		address &= 0x400 - 4;
		return (uint32_t) oracle->palette[address >> 1] | ((uint32_t) oracle->palette[(address >> 1) + 1] << 16);
	case GBA_REGION_VRAM:
		address &= GBA_SIZE_VRAM - 4;
		return (uint32_t) oracle->vram[address] | ((uint32_t) oracle->vram[address + 1] << 8)
		     | ((uint32_t) oracle->vram[address + 2] << 16) | ((uint32_t) oracle->vram[address + 3] << 24);
	case GBA_REGION_OAM:
		address &= 0x400 - 4;
		return (uint32_t) oracle->oam[address] | ((uint32_t) oracle->oam[address + 1] << 8)
		     | ((uint32_t) oracle->oam[address + 2] << 16) | ((uint32_t) oracle->oam[address + 3] << 24);
	case GBA_REGION_ROM0:
	case GBA_REGION_ROM0_EX:
	case GBA_REGION_ROM1:
	case GBA_REGION_ROM1_EX:
	case GBA_REGION_ROM2:
	case GBA_REGION_ROM2_EX:
		address &= 0x00FFFFFC;
		return (uint32_t) oracle->rom[address] | ((uint32_t) oracle->rom[address + 1] << 8)
		     | ((uint32_t) oracle->rom[address + 2] << 16) | ((uint32_t) oracle->rom[address + 3] << 24);
	default:
		return oracle->openBus;
	}
}

static uint32_t _armLoad8(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	(void) cycleCounter;
	return _load8(_oracleFromCpu(cpu), address);
}

static uint32_t _armLoad16(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	(void) cycleCounter;
	return _load16(_oracleFromCpu(cpu), address);
}

static uint32_t _armLoad32(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	(void) cycleCounter;
	return _load32(_oracleFromCpu(cpu), address);
}

static void _store8(struct Oracle* oracle, uint32_t address, uint8_t value) {
	switch (address >> 24) {
	case GBA_REGION_EWRAM:
		oracle->wram[address & (GBA_SIZE_EWRAM - 1)] = value;
		break;
	case GBA_REGION_IWRAM:
		oracle->iwram[address & (GBA_SIZE_IWRAM - 1)] = value;
		break;
	case GBA_REGION_IO:
		GBAIOWrite8(&oracle->gba, address & 0x00FFFFFF, value);
		break;
	case GBA_REGION_PALETTE_RAM:
		oracle->palette[(address & (0x400 - 2)) >> 1] = (uint16_t) value | ((uint16_t) value << 8);
		break;
	case GBA_REGION_VRAM:
		oracle->vram[address & (GBA_SIZE_VRAM - 1)] = value;
		break;
	default:
		break;
	}
}

static void _store16(struct Oracle* oracle, uint32_t address, uint16_t value) {
	switch (address >> 24) {
	case GBA_REGION_EWRAM:
		address &= GBA_SIZE_EWRAM - 2;
		oracle->wram[address] = (uint8_t) value;
		oracle->wram[address + 1] = (uint8_t) (value >> 8);
		break;
	case GBA_REGION_IWRAM:
		address &= GBA_SIZE_IWRAM - 2;
		oracle->iwram[address] = (uint8_t) value;
		oracle->iwram[address + 1] = (uint8_t) (value >> 8);
		break;
	case GBA_REGION_IO:
		GBAIOWrite(&oracle->gba, address & 0x00FFFFFE, value);
		break;
	case GBA_REGION_PALETTE_RAM:
		oracle->palette[(address & (0x400 - 2)) >> 1] = value;
		break;
	case GBA_REGION_VRAM:
		address &= GBA_SIZE_VRAM - 2;
		oracle->vram[address] = (uint8_t) value;
		oracle->vram[address + 1] = (uint8_t) (value >> 8);
		break;
	case GBA_REGION_OAM:
		address &= 0x400 - 2;
		oracle->oam[address] = (uint8_t) value;
		oracle->oam[address + 1] = (uint8_t) (value >> 8);
		break;
	default:
		break;
	}
}

static void _store32(struct Oracle* oracle, uint32_t address, uint32_t value) {
	switch (address >> 24) {
	case GBA_REGION_EWRAM:
		address &= GBA_SIZE_EWRAM - 4;
		oracle->wram[address] = (uint8_t) value;
		oracle->wram[address + 1] = (uint8_t) (value >> 8);
		oracle->wram[address + 2] = (uint8_t) (value >> 16);
		oracle->wram[address + 3] = (uint8_t) (value >> 24);
		break;
	case GBA_REGION_IWRAM:
		address &= GBA_SIZE_IWRAM - 4;
		oracle->iwram[address] = (uint8_t) value;
		oracle->iwram[address + 1] = (uint8_t) (value >> 8);
		oracle->iwram[address + 2] = (uint8_t) (value >> 16);
		oracle->iwram[address + 3] = (uint8_t) (value >> 24);
		break;
	case GBA_REGION_IO:
		GBAIOWrite32(&oracle->gba, address & 0x00FFFFFC, value);
		break;
	case GBA_REGION_PALETTE_RAM:
		_store16(oracle, address & ~1, (uint16_t) value);
		_store16(oracle, (address & ~1) + 2, (uint16_t) (value >> 16));
		break;
	case GBA_REGION_VRAM:
		address &= GBA_SIZE_VRAM - 4;
		oracle->vram[address] = (uint8_t) value;
		oracle->vram[address + 1] = (uint8_t) (value >> 8);
		oracle->vram[address + 2] = (uint8_t) (value >> 16);
		oracle->vram[address + 3] = (uint8_t) (value >> 24);
		break;
	case GBA_REGION_OAM:
		address &= 0x400 - 4;
		oracle->oam[address] = (uint8_t) value;
		oracle->oam[address + 1] = (uint8_t) (value >> 8);
		oracle->oam[address + 2] = (uint8_t) (value >> 16);
		oracle->oam[address + 3] = (uint8_t) (value >> 24);
		break;
	default:
		break;
	}
}

static void _armStore8(struct ARMCore* cpu, uint32_t address, int8_t value, int* cycleCounter) {
	(void) cycleCounter;
	_store8(_oracleFromCpu(cpu), address, (uint8_t) value);
}

static void _armStore16(struct ARMCore* cpu, uint32_t address, int16_t value, int* cycleCounter) {
	(void) cycleCounter;
	_store16(_oracleFromCpu(cpu), address, (uint16_t) value);
}

static void _armStore32(struct ARMCore* cpu, uint32_t address, int32_t value, int* cycleCounter) {
	(void) cycleCounter;
	_store32(_oracleFromCpu(cpu), address, (uint32_t) value);
}

void GBAStore8(struct ARMCore* cpu, uint32_t address, int8_t value, int* cycleCounter) {
	_armStore8(cpu, address, value, cycleCounter);
}

void GBAStore16(struct ARMCore* cpu, uint32_t address, int16_t value, int* cycleCounter) {
	_armStore16(cpu, address, value, cycleCounter);
}

void GBAStore32(struct ARMCore* cpu, uint32_t address, int32_t value, int* cycleCounter) {
	_armStore32(cpu, address, value, cycleCounter);
}

/* ------------------------------------------------------------------------- */
/* Lifecycle.                                                                */

void* gio_oracle_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		abort();
	}
	oracle->wram = calloc(GBA_SIZE_EWRAM, 1);
	oracle->iwram = calloc(GBA_SIZE_IWRAM, 1);
	oracle->rom = calloc(0x01000000, 1);
	oracle->vram = calloc(GBA_SIZE_VRAM, 1);
	if (!oracle->wram || !oracle->iwram || !oracle->rom || !oracle->vram) {
		abort();
	}

	struct GBA* gba = &oracle->gba;
	mTimingInit(&gba->timing, &oracle->relativeCycles, &oracle->nextEvent);
	gba->memory.wram = (uint32_t*) oracle->wram;
	gba->memory.iwram = (uint32_t*) oracle->iwram;
	gba->memory.rom = (uint32_t*) oracle->rom;
	gba->memory.activeRegion = GBA_REGION_ROM0;
	gba->memory.savedata.type = GBA_SAVEDATA_FORCE_NONE;

	mCoreCallbacksListInit(&gba->coreCallbacks, 0);
	struct mCoreCallbacks* callbacks = mCoreCallbacksListAppend(&gba->coreCallbacks);
	callbacks->context = oracle;
	callbacks->keysRead = _oracleKeysRead;

	oracle->keyCallback.readKeys = _oracleReadKeys;
	gba->keyCallback = NULL;
	gba->keysLast = 0x400;

	gba->cpu = &oracle->cpu;
	gba->cpu->master = (struct mCPUComponent*) gba;
	gba->cpu->gprs[15] = 0x08000000;
	gba->cpu->memory.load8 = _armLoad8;
	gba->cpu->memory.load16 = _armLoad16;
	gba->cpu->memory.load32 = _armLoad32;
	gba->cpu->memory.store8 = _armStore8;
	gba->cpu->memory.store16 = _armStore16;
	gba->cpu->memory.store32 = _armStore32;
	gba->cpu->memory.accessSource = mACCESS_PROGRAM;

	gba->video.p = gba;
	gba->video.vram = (uint16_t*) oracle->vram;
	gba->video.renderer = NULL;
	GBAVideoDummyRendererCreate(&oracle->renderer);
	oracle->renderer.palette = oracle->palette;
	oracle->renderer.vram = gba->video.vram;
	oracle->renderer.oam = (union GBAOAM*) oracle->oam;
	GBAVideoAssociateRenderer(&gba->video, &oracle->renderer);
	GBAVideoReset(&gba->video);

	gba->audio.p = gba;
	GBAAudioInit(&gba->audio, GBA_AUDIO_SAMPLES);
	GBAAudioReset(&gba->audio);

	gba->sio.p = gba;
	GBASIOInit(&gba->sio);

	GBADMAInit(gba);
	GBADMAReset(gba);
	GBATimerInit(gba);
	GBAIOInit(gba);
	return oracle;
}

void gio_oracle_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	free(oracle->wram);
	free(oracle->iwram);
	free(oracle->rom);
	free(oracle->vram);
	mCoreCallbacksListDeinit(&oracle->gba.coreCallbacks);
	free(oracle);
}

/* ------------------------------------------------------------------------- */
/* Test API.                                                                 */

void gio_oracle_write16(void* handle, uint32_t address, uint16_t value) {
	struct Oracle* oracle = handle;
	GBAIOWrite(&oracle->gba, address, value);
}

void gio_oracle_write8(void* handle, uint32_t address, uint8_t value) {
	struct Oracle* oracle = handle;
	GBAIOWrite8(&oracle->gba, address, value);
}

void gio_oracle_write32(void* handle, uint32_t address, uint32_t value) {
	struct Oracle* oracle = handle;
	GBAIOWrite32(&oracle->gba, address, value);
}

uint16_t gio_oracle_read16(void* handle, uint32_t address) {
	struct Oracle* oracle = handle;
	return GBAIORead(&oracle->gba, address);
}

uint32_t gio_oracle_read32(void* handle, uint32_t address) {
	struct Oracle* oracle = handle;
	uint32_t low = GBAIORead(&oracle->gba, address & 0x00FFFFFC);
	uint32_t high = GBAIORead(&oracle->gba, (address & 0x00FFFFFC) | 2);
	return low | (high << 16);
}

uint16_t gio_oracle_io(void* handle, int index) {
	struct Oracle* oracle = handle;
	return oracle->gba.memory.io[index];
}

void gio_oracle_set_time(void* handle, int32_t time) {
	struct Oracle* oracle = handle;
	oracle->gba.timing.masterCycles = (uint32_t) time;
	oracle->relativeCycles = 0;
}

int32_t gio_oracle_time(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingCurrentTime(&oracle->gba.timing);
}

size_t gio_oracle_event_count(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->eventCount;
}

int gio_oracle_event_kind(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	return oracle->events[index].kind;
}

uint32_t gio_oracle_event_a(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	return oracle->events[index].a;
}

uint32_t gio_oracle_event_b(void* handle, size_t index) {
	struct Oracle* oracle = handle;
	return oracle->events[index].b;
}

void gio_oracle_clear_events(void* handle) {
	struct Oracle* oracle = handle;
	oracle->eventCount = 0;
}

void gio_oracle_set_keys(void* handle, uint16_t active, uint16_t last, int allowOpposing) {
	struct Oracle* oracle = handle;
	oracle->gba.keysActive = active;
	oracle->gba.keysLast = last;
	oracle->gba.allowOpposingDirections = allowOpposing;
}

void gio_oracle_set_key_callback(void* handle, int present, uint16_t value, int requireOpposing) {
	struct Oracle* oracle = handle;
	oracle->keyCallbackValue = value;
	oracle->keyCallback.requireOpposingDirections = requireOpposing;
	oracle->gba.keyCallback = present ? &oracle->keyCallback : NULL;
}

uint16_t gio_oracle_keys_active(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.keysActive;
}

uint16_t gio_oracle_keys_last(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.keysLast;
}

int gio_oracle_debug_enabled(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.debug;
}

uint16_t gio_oracle_debug_flags(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.debugFlags;
}

uint8_t gio_oracle_debug_string_byte(void* handle, size_t offset) {
	struct Oracle* oracle = handle;
	return (uint8_t) oracle->gba.debugString[offset];
}

int gio_oracle_halt_pending(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.haltPending;
}

void gio_oracle_set_active_region(void* handle, int region) {
	struct Oracle* oracle = handle;
	oracle->gba.memory.activeRegion = region;
}

void gio_oracle_set_vcount(void* handle, int vcount) {
	struct Oracle* oracle = handle;
	oracle->gba.video.vcount = vcount;
}

void gio_oracle_set_open_bus(void* handle, uint16_t value) {
	struct Oracle* oracle = handle;
	oracle->openBus = value;
}

int gio_oracle_audio_enable(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.audio.enable;
}

uint16_t gio_oracle_siocnt(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.sio.siocnt;
}

uint16_t gio_oracle_rcnt(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->gba.sio.rcnt;
}

uint16_t gio_oracle_timer_reload(void* handle, int timer) {
	struct Oracle* oracle = handle;
	return oracle->gba.timers[timer].reload;
}

uint32_t gio_oracle_timer_flags(void* handle, int timer) {
	struct Oracle* oracle = handle;
	return (uint32_t) oracle->gba.timers[timer].flags;
}

uint32_t gio_oracle_dma_reg(void* handle, int dma) {
	struct Oracle* oracle = handle;
	return oracle->gba.memory.dma[dma].reg;
}

uint32_t gio_oracle_dma_source(void* handle, int dma) {
	struct Oracle* oracle = handle;
	return oracle->gba.memory.dma[dma].source;
}

uint32_t gio_oracle_dma_dest(void* handle, int dma) {
	struct Oracle* oracle = handle;
	return oracle->gba.memory.dma[dma].dest;
}

uint32_t gio_oracle_dma_count(void* handle, int dma) {
	struct Oracle* oracle = handle;
	return (uint32_t) oracle->gba.memory.dma[dma].nextCount;
}

uint32_t gio_oracle_dma_next_source(void* handle, int dma) {
	struct Oracle* oracle = handle;
	return oracle->gba.memory.dma[dma].nextSource;
}

uint32_t gio_oracle_dma_next_dest(void* handle, int dma) {
	struct Oracle* oracle = handle;
	return oracle->gba.memory.dma[dma].nextDest;
}

int32_t gio_oracle_dma_when(void* handle, int dma) {
	struct Oracle* oracle = handle;
	return (int32_t) oracle->gba.memory.dma[dma].when;
}

void gio_oracle_set_bios_file(void* handle, int present) {
	struct Oracle* oracle = handle;
	oracle->gba.biosVf = present ? (struct VFile*) (uintptr_t) 1 : NULL;
}

void gio_oracle_reinit_io(void* handle) {
	struct Oracle* oracle = handle;
	GBAIOInit(&oracle->gba);
}

void gio_oracle_set_halt_pending(void* handle, int pending) {
	struct Oracle* oracle = handle;
	oracle->gba.haltPending = pending;
}
