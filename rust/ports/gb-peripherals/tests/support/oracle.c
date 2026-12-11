/* Differential-test oracle for the GB peripheral port.
 *
 * The four C originals (input.c, sio.c, timer.c, cheats.c) are compiled unmodified. This file
 * supplies the machine they run against:
 *
 *  - a zeroed struct GB plus an SM83Core, with the real mTiming scheduler from
 *    src/core/timing.c;
 *  - the two external hooks timer.c/sio.c call, GBUpdateIRQs and GBAudioUpdateFrame, which only
 *    count their calls;
 *  - a logging GBSIODriver so driver callbacks can be compared in order;
 *  - an mCore whose bus/raw accessors read and write a flat byte array, so the real
 *    mCheatRefresh from src/core/cheats.c can apply parsed GB codes;
 *  - mCoreGetMemoryBlockInfo and the logging symbols core/cheats.c and sio.c reference.
 *
 * struct Oracle starts with struct GB so callbacks that receive a GB pointer can recover the
 * oracle with a plain cast. Concurrent tests therefore share no state.
 */

#include <mgba/core/core.h>
#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/gb/interface.h>
#include <mgba/internal/gb/cheats.h>
#include <mgba/internal/gb/gb.h>
#include <mgba/internal/gb/input.h>
#include <mgba/internal/gb/io.h>
#include <mgba/internal/gb/serialize.h>
#include <mgba/internal/gb/sio.h>
#include <mgba/internal/gb/timer.h>
#include <mgba/internal/sm83/sm83.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_LOG_CAPACITY 512

enum OracleSioLogKind {
	ORACLE_SIO_INIT = 1,
	ORACLE_SIO_DEINIT = 2,
	ORACLE_SIO_WRITE_SB = 3,
	ORACLE_SIO_WRITE_SC = 4,
};

struct Oracle;

struct OracleSIODriver {
	struct GBSIODriver d;
	struct Oracle* oracle;
	bool initOk;
};

struct Oracle {
	struct GB gb;
	struct SM83Core cpu;
	int32_t relativeCycles;
	int32_t nextEvent;

	uint32_t irqUpdates;
	uint32_t audioFrames;

	struct OracleSIODriver sioDriver;
	uint32_t sioLogCount;
	int32_t sioLogKind[ORACLE_LOG_CAPACITY];
	int32_t sioLogValue[ORACLE_LOG_CAPACITY];

	struct mCore cheatCore;
	uint8_t* cheatMemory;
	size_t cheatMemorySize;
	struct mCheatDevice* cheatDevice;
};

struct OracleTimerState {
	int32_t nextDiv;
	uint32_t internalDiv;
	uint32_t timaPeriod;
	int32_t updateIn;
	int32_t irqIn;
	uint8_t updateScheduled;
	uint8_t irqScheduled;
	uint8_t doubleSpeed;
	int32_t executionState;
	int32_t relativeCycles;
	uint32_t masterCycles;
	uint8_t io[0x100];
	uint32_t irqUpdates;
	uint32_t audioFrames;
};

struct OracleSerializedTimer {
	uint32_t nextDiv;
	uint32_t internalDiv;
	uint8_t timaPeriod;
	uint32_t nextEvent;
	uint32_t nextIRQ;
	uint8_t irqPending;
	int32_t eventWhen;
	int32_t irqWhen;
};

struct OracleSioState {
	int32_t period;
	int32_t remainingBits;
	int32_t nextEvent;
	uint8_t pendingSB;
	uint8_t doubleSpeed;
	int32_t relativeCycles;
	uint32_t masterCycles;
	uint8_t io[0x100];
	int32_t eventIn;
	uint8_t eventScheduled;
	uint8_t driverAttached;
	uint32_t irqUpdates;
	uint32_t logCount;
	int32_t logKind[ORACLE_LOG_CAPACITY];
	int32_t logValue[ORACLE_LOG_CAPACITY];
};

static struct Oracle* OracleOfGB(struct GB* gb) {
	return (struct Oracle*) gb;
}

static struct Oracle* OracleOfAudio(struct GBAudio* audio) {
	return (struct Oracle*) ((uintptr_t) audio - offsetof(struct GB, audio));
}

static void OracleSioLog(struct Oracle* oracle, int32_t kind, int32_t value) {
	if (oracle->sioLogCount < ORACLE_LOG_CAPACITY) {
		oracle->sioLogKind[oracle->sioLogCount] = kind;
		oracle->sioLogValue[oracle->sioLogCount] = value;
		++oracle->sioLogCount;
	}
}

void GBUpdateIRQs(struct GB* gb) {
	++OracleOfGB(gb)->irqUpdates;
}

void GBAudioUpdateFrame(struct GBAudio* audio) {
	++OracleOfAudio(audio)->audioFrames;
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

static bool OracleSIODriverInit(struct GBSIODriver* driver) {
	struct OracleSIODriver* self = (struct OracleSIODriver*) driver;
	OracleSioLog(self->oracle, ORACLE_SIO_INIT, 0);
	return self->initOk;
}

static void OracleSIODriverDeinit(struct GBSIODriver* driver) {
	struct OracleSIODriver* self = (struct OracleSIODriver*) driver;
	OracleSioLog(self->oracle, ORACLE_SIO_DEINIT, 0);
}

static void OracleSIODriverWriteSB(struct GBSIODriver* driver, uint8_t value) {
	struct OracleSIODriver* self = (struct OracleSIODriver*) driver;
	/* Real drivers own the SB store; the harness uses a plain echo. */
	driver->p->p->memory.io[GB_REG_SB] = value;
	OracleSioLog(self->oracle, ORACLE_SIO_WRITE_SB, value);
}

static uint8_t OracleSIODriverWriteSC(struct GBSIODriver* driver, uint8_t value) {
	struct OracleSIODriver* self = (struct OracleSIODriver*) driver;
	driver->p->p->memory.io[GB_REG_SC] = value;
	OracleSioLog(self->oracle, ORACLE_SIO_WRITE_SC, value);
	return value;
}

static void OracleInitSioDriver(struct Oracle* oracle) {
	oracle->sioDriver.oracle = oracle;
	oracle->sioDriver.initOk = true;
	oracle->sioDriver.d.init = OracleSIODriverInit;
	oracle->sioDriver.d.deinit = OracleSIODriverDeinit;
	oracle->sioDriver.d.writeSB = OracleSIODriverWriteSB;
	oracle->sioDriver.d.writeSC = OracleSIODriverWriteSC;
}

/* ---- flat memory mCore for the cheat device ---- */

static struct Oracle* OracleOfCore(struct mCore* core) {
	return (struct Oracle*) core->board;
}

static uint8_t OracleCoreRead8(struct mCore* core, uint32_t address) {
	struct Oracle* oracle = OracleOfCore(core);
	if (address >= oracle->cheatMemorySize) {
		return 0;
	}
	return oracle->cheatMemory[address];
}

static uint16_t OracleCoreRead16(struct mCore* core, uint32_t address) {
	return OracleCoreRead8(core, address) | (uint16_t) (OracleCoreRead8(core, address + 1) << 8);
}

static uint32_t OracleCoreRead32(struct mCore* core, uint32_t address) {
	return (uint32_t) OracleCoreRead8(core, address) |
	       ((uint32_t) OracleCoreRead8(core, address + 1) << 8) |
	       ((uint32_t) OracleCoreRead8(core, address + 2) << 16) |
	       ((uint32_t) OracleCoreRead8(core, address + 3) << 24);
}

static void OracleCoreWrite8(struct mCore* core, uint32_t address, uint8_t value) {
	struct Oracle* oracle = OracleOfCore(core);
	if (address < oracle->cheatMemorySize) {
		oracle->cheatMemory[address] = value;
	}
}

static void OracleCoreWrite16(struct mCore* core, uint32_t address, uint16_t value) {
	OracleCoreWrite8(core, address, (uint8_t) value);
	OracleCoreWrite8(core, address + 1, (uint8_t) (value >> 8));
}

static void OracleCoreWrite32(struct mCore* core, uint32_t address, uint32_t value) {
	OracleCoreWrite8(core, address, (uint8_t) value);
	OracleCoreWrite8(core, address + 1, (uint8_t) (value >> 8));
	OracleCoreWrite8(core, address + 2, (uint8_t) (value >> 16));
	OracleCoreWrite8(core, address + 3, (uint8_t) (value >> 24));
}

static uint8_t OracleCoreRawRead8(struct mCore* core, uint32_t address, int segment) {
	(void) segment;
	return OracleCoreRead8(core, address);
}

static uint16_t OracleCoreRawRead16(struct mCore* core, uint32_t address, int segment) {
	(void) segment;
	return OracleCoreRead16(core, address);
}

static uint32_t OracleCoreRawRead32(struct mCore* core, uint32_t address, int segment) {
	(void) segment;
	return OracleCoreRead32(core, address);
}

static void OracleCoreRawWrite8(struct mCore* core, uint32_t address, int segment, uint8_t value) {
	(void) segment;
	OracleCoreWrite8(core, address, value);
}

static void OracleCoreRawWrite16(struct mCore* core, uint32_t address, int segment, uint16_t value) {
	(void) segment;
	OracleCoreWrite16(core, address, value);
}

static void OracleCoreRawWrite32(struct mCore* core, uint32_t address, int segment, uint32_t value) {
	(void) segment;
	OracleCoreWrite32(core, address, value);
}

const struct mCoreMemoryBlock* mCoreGetMemoryBlockInfo(const struct mCore* core, uint32_t address) {
	static const struct mCoreMemoryBlock block = {
		.start = 0,
		.end = 0xFFFF,
		.size = 0x10000,
		.maxSegment = 1,
	};
	(void) core;
	(void) address;
	return &block;
}

static void OracleInitCore(struct Oracle* oracle) {
	struct mCore* core = &oracle->cheatCore;
	memset(core, 0, sizeof(*core));
	core->board = oracle;
	core->busRead8 = OracleCoreRead8;
	core->busRead16 = OracleCoreRead16;
	core->busRead32 = OracleCoreRead32;
	core->busWrite8 = OracleCoreWrite8;
	core->busWrite16 = OracleCoreWrite16;
	core->busWrite32 = OracleCoreWrite32;
	core->rawRead8 = OracleCoreRawRead8;
	core->rawRead16 = OracleCoreRawRead16;
	core->rawRead32 = OracleCoreRawRead32;
	core->rawWrite8 = OracleCoreRawWrite8;
	core->rawWrite16 = OracleCoreRawWrite16;
	core->rawWrite32 = OracleCoreRawWrite32;
}

/* ---- shared construction ---- */

static struct Oracle* OracleNew(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->gb.cpu = &oracle->cpu;
	oracle->cpu.executionState = SM83_CORE_FETCH;
	/* Normally set by GBCreate. */
	oracle->gb.timer.p = &oracle->gb;
	oracle->gb.sio.p = &oracle->gb;
	mTimingInit(&oracle->gb.timing, &oracle->relativeCycles, &oracle->nextEvent);
	OracleInitSioDriver(oracle);
	OracleInitCore(oracle);
	return oracle;
}

/* ---- input ---- */

const char* oracle_input_platform(void) {
	return GBInputInfo.platformName;
}

size_t oracle_input_nkeys(void) {
	return GBInputInfo.nKeys;
}

const char* oracle_input_key(size_t index) {
	return GBInputInfo.keyId[index];
}

int oracle_input_hat_up(void) {
	return GBInputInfo.hat.up;
}

int oracle_input_hat_right(void) {
	return GBInputInfo.hat.right;
}

int oracle_input_hat_down(void) {
	return GBInputInfo.hat.down;
}

int oracle_input_hat_left(void) {
	return GBInputInfo.hat.left;
}

/* ---- timer ---- */

void* oracle_timer_new(void) {
	struct Oracle* oracle = OracleNew();
	if (!oracle) {
		return NULL;
	}
	GBTimerReset(&oracle->gb.timer);
	return oracle;
}

void oracle_timer_free(void* handle) {
	free(handle);
}

static int32_t OracleCurrentTime(struct Oracle* oracle) {
	return mTimingCurrentTime(&oracle->gb.timing);
}

void oracle_timer_set_state(void* handle, const struct OracleTimerState* state) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBTimer* timer = &gb->timer;

	mTimingDeschedule(&gb->timing, &timer->event);
	mTimingDeschedule(&gb->timing, &timer->irq);

	timer->nextDiv = state->nextDiv;
	timer->internalDiv = state->internalDiv;
	timer->timaPeriod = state->timaPeriod;
	gb->doubleSpeed = state->doubleSpeed;
	oracle->cpu.executionState = (enum SM83ExecutionState) state->executionState;
	oracle->relativeCycles = state->relativeCycles;
	gb->timing.masterCycles = state->masterCycles;
	memcpy(gb->memory.io, state->io, sizeof(state->io));
	oracle->irqUpdates = state->irqUpdates;
	oracle->audioFrames = state->audioFrames;

	int32_t now = OracleCurrentTime(oracle);
	timer->event.when = now + state->updateIn;
	timer->irq.when = now + state->irqIn;
	if (state->updateScheduled) {
		mTimingSchedule(&gb->timing, &timer->event, state->updateIn);
	}
	if (state->irqScheduled) {
		mTimingSchedule(&gb->timing, &timer->irq, state->irqIn);
	}
}

void oracle_timer_get_state(void* handle, struct OracleTimerState* state) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBTimer* timer = &gb->timer;
	int32_t now = OracleCurrentTime(oracle);

	memset(state, 0, sizeof(*state));
	state->nextDiv = timer->nextDiv;
	state->internalDiv = timer->internalDiv;
	state->timaPeriod = timer->timaPeriod;
	state->updateScheduled = mTimingIsScheduled(&gb->timing, &timer->event);
	state->irqScheduled = mTimingIsScheduled(&gb->timing, &timer->irq);
	state->updateIn = timer->event.when - now;
	state->irqIn = timer->irq.when - now;
	state->doubleSpeed = gb->doubleSpeed;
	state->executionState = oracle->cpu.executionState;
	state->relativeCycles = oracle->relativeCycles;
	state->masterCycles = gb->timing.masterCycles;
	memcpy(state->io, gb->memory.io, sizeof(state->io));
	state->irqUpdates = oracle->irqUpdates;
	state->audioFrames = oracle->audioFrames;
}

int32_t oracle_timer_tick(void* handle, int32_t cycles) {
	struct Oracle* oracle = handle;
	return mTimingTick(&oracle->gb.timing, cycles);
}

void oracle_timer_div_reset(void* handle) {
	struct Oracle* oracle = handle;
	GBTimerDivReset(&oracle->gb.timer);
}

uint8_t oracle_timer_write_tac(void* handle, uint8_t tac) {
	struct Oracle* oracle = handle;
	return GBTimerUpdateTAC(&oracle->gb.timer, tac);
}

int32_t oracle_timer_next_event(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingNextEvent(&oracle->gb.timing);
}

int32_t oracle_timer_current_time(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingCurrentTime(&oracle->gb.timing);
}

void oracle_timer_serialize(void* handle, struct OracleSerializedTimer* out) {
	struct Oracle* oracle = handle;
	struct GBSerializedState state;
	memset(&state, 0, sizeof(state));
	GBTimerSerialize(&oracle->gb.timer, &state);
	out->nextDiv = state.timer.nextDiv;
	out->internalDiv = state.timer.internalDiv;
	out->timaPeriod = state.timer.timaPeriod;
	out->nextEvent = state.timer.nextEvent;
	out->nextIRQ = state.timer.nextIRQ;
	out->irqPending = (state.timer.flags & 1) != 0;
	out->eventWhen = oracle->gb.timer.event.when;
	out->irqWhen = oracle->gb.timer.irq.when;
}

void oracle_timer_deserialize(void* handle, const struct OracleSerializedTimer* in) {
	struct Oracle* oracle = handle;
	struct GBSerializedState state;
	memset(&state, 0, sizeof(state));
	state.timer.nextDiv = in->nextDiv;
	state.timer.internalDiv = in->internalDiv;
	state.timer.timaPeriod = in->timaPeriod;
	state.timer.nextEvent = in->nextEvent;
	state.timer.nextIRQ = in->nextIRQ;
	state.timer.flags = in->irqPending;
	mTimingDeschedule(&oracle->gb.timing, &oracle->gb.timer.event);
	mTimingDeschedule(&oracle->gb.timing, &oracle->gb.timer.irq);
	GBTimerDeserialize(&oracle->gb.timer, &state);
}

/* ---- serial I/O ---- */

void* oracle_sio_new(void) {
	struct Oracle* oracle = OracleNew();
	if (!oracle) {
		return NULL;
	}
	GBSIOInit(&oracle->gb.sio);
	return oracle;
}

void oracle_sio_free(void* handle) {
	free(handle);
}

void oracle_sio_reset(void* handle) {
	struct Oracle* oracle = handle;
	GBSIOReset(&oracle->gb.sio);
}

void oracle_sio_set_driver(void* handle, int attached, int initOk) {
	struct Oracle* oracle = handle;
	oracle->sioDriver.initOk = initOk != 0;
	GBSIOSetDriver(&oracle->gb.sio, attached ? &oracle->sioDriver.d : NULL);
}

void oracle_sio_set_state(void* handle, const struct OracleSioState* state) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBSIO* sio = &gb->sio;

	mTimingDeschedule(&gb->timing, &sio->event);

	sio->period = state->period;
	sio->remainingBits = state->remainingBits;
	sio->nextEvent = state->nextEvent;
	sio->pendingSB = state->pendingSB;
	gb->doubleSpeed = state->doubleSpeed;
	oracle->relativeCycles = state->relativeCycles;
	gb->timing.masterCycles = state->masterCycles;
	memcpy(gb->memory.io, state->io, sizeof(state->io));
	oracle->irqUpdates = state->irqUpdates;
	oracle->sioLogCount = 0;

	int32_t now = OracleCurrentTime(oracle);
	sio->event.when = now + state->eventIn;
	if (state->eventScheduled) {
		mTimingSchedule(&gb->timing, &sio->event, state->eventIn);
	}
}

void oracle_sio_get_state(void* handle, struct OracleSioState* state) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBSIO* sio = &gb->sio;
	int32_t now = OracleCurrentTime(oracle);

	memset(state, 0, sizeof(*state));
	state->period = sio->period;
	state->remainingBits = sio->remainingBits;
	state->nextEvent = sio->nextEvent;
	state->pendingSB = sio->pendingSB;
	state->doubleSpeed = gb->doubleSpeed;
	state->relativeCycles = oracle->relativeCycles;
	state->masterCycles = gb->timing.masterCycles;
	memcpy(state->io, gb->memory.io, sizeof(state->io));
	state->eventScheduled = mTimingIsScheduled(&gb->timing, &sio->event);
	state->eventIn = sio->event.when - now;
	state->driverAttached = sio->driver != NULL;
	state->irqUpdates = oracle->irqUpdates;
	state->logCount = oracle->sioLogCount;
	memcpy(state->logKind, oracle->sioLogKind, sizeof(oracle->sioLogKind));
	memcpy(state->logValue, oracle->sioLogValue, sizeof(oracle->sioLogValue));
}

int32_t oracle_sio_tick(void* handle, int32_t cycles) {
	struct Oracle* oracle = handle;
	return mTimingTick(&oracle->gb.timing, cycles);
}

void oracle_sio_write_sb(void* handle, uint8_t value) {
	struct Oracle* oracle = handle;
	GBSIOWriteSB(&oracle->gb.sio, value);
}

void oracle_sio_write_sc(void* handle, uint8_t value) {
	struct Oracle* oracle = handle;
	GBSIOWriteSC(&oracle->gb.sio, value);
}

int32_t oracle_sio_next_event(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingNextEvent(&oracle->gb.timing);
}

int32_t oracle_sio_current_time(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingCurrentTime(&oracle->gb.timing);
}

/* ---- cheats ---- */

void* oracle_cheats_new(const uint8_t* memory, size_t size) {
	struct Oracle* oracle = OracleNew();
	if (!oracle) {
		return NULL;
	}
	oracle->cheatMemorySize = size;
	oracle->cheatMemory = calloc(size ? size : 1, 1);
	if (!oracle->cheatMemory) {
		free(oracle);
		return NULL;
	}
	if (memory) {
		memcpy(oracle->cheatMemory, memory, size);
	}
	oracle->cheatDevice = GBCheatDeviceCreate();
	if (!oracle->cheatDevice) {
		free(oracle->cheatMemory);
		free(oracle);
		return NULL;
	}
	oracle->cheatDevice->p = &oracle->cheatCore;
	return oracle;
}

void oracle_cheats_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	if (oracle->cheatDevice) {
		mCheatDeviceDestroy(oracle->cheatDevice);
	}
	free(oracle->cheatMemory);
	free(oracle);
}

static struct mCheatSet* OracleCheatSet(struct Oracle* oracle, int index) {
	if (index < 0 || (size_t) index >= mCheatSetsSize(&oracle->cheatDevice->cheats)) {
		return NULL;
	}
	return *mCheatSetsGetPointer(&oracle->cheatDevice->cheats, index);
}

int oracle_create_set(void* handle, const char* name) {
	struct Oracle* oracle = handle;
	struct mCheatSet* set = oracle->cheatDevice->createSet(oracle->cheatDevice, name);
	if (!set) {
		return -1;
	}
	mCheatAddSet(oracle->cheatDevice, set);
	return (int) (mCheatSetsSize(&oracle->cheatDevice->cheats) - 1);
}

int oracle_add_line(void* handle, int index, const char* line, int type) {
	struct Oracle* oracle = handle;
	struct mCheatSet* set = OracleCheatSet(oracle, index);
	if (!set) {
		return 0;
	}
	return mCheatAddLine(set, line, type) ? 1 : 0;
}

void oracle_set_enabled(void* handle, int index, int enabled) {
	struct Oracle* oracle = handle;
	struct mCheatSet* set = OracleCheatSet(oracle, index);
	if (set) {
		set->enabled = enabled != 0;
	}
}

size_t oracle_cheat_count(void* handle, int index) {
	struct Oracle* oracle = handle;
	struct mCheatSet* set = OracleCheatSet(oracle, index);
	return set ? mCheatListSize(&set->list) : 0;
}

int64_t oracle_cheat_field(void* handle, int index, size_t cheat, int field) {
	struct Oracle* oracle = handle;
	struct mCheatSet* set = OracleCheatSet(oracle, index);
	if (!set || cheat >= mCheatListSize(&set->list)) {
		return 0;
	}
	struct mCheat* entry = mCheatListGetPointer(&set->list, cheat);
	switch (field) {
	case 0:
		return entry->type;
	case 1:
		return entry->width;
	case 2:
		return entry->address;
	case 3:
		return entry->operand;
	case 4:
		return entry->repeat;
	case 5:
		return entry->negativeRepeat;
	case 6:
		return entry->addressOffset;
	case 7:
		return entry->operandOffset;
	default:
		return 0;
	}
}

size_t oracle_patch_count(void* handle, int index) {
	struct Oracle* oracle = handle;
	struct mCheatSet* set = OracleCheatSet(oracle, index);
	return set ? mCheatPatchListSize(&set->romPatches) : 0;
}

int64_t oracle_patch_field(void* handle, int index, size_t patch, int field) {
	struct Oracle* oracle = handle;
	struct mCheatSet* set = OracleCheatSet(oracle, index);
	if (!set || patch >= mCheatPatchListSize(&set->romPatches)) {
		return 0;
	}
	struct mCheatPatch* entry = mCheatPatchListGetPointer(&set->romPatches, patch);
	switch (field) {
	case 0:
		return entry->address;
	case 1:
		return entry->segment;
	case 2:
		return entry->value;
	case 3:
		return entry->width;
	case 4:
		return entry->applied;
	case 5:
		return entry->checkValue;
	case 6:
		return entry->check;
	default:
		return 0;
	}
}

void oracle_refresh(void* handle, int index) {
	struct Oracle* oracle = handle;
	struct mCheatSet* set = OracleCheatSet(oracle, index);
	if (set) {
		mCheatRefresh(oracle->cheatDevice, set);
	}
}

void oracle_cheat_memory(void* handle, uint8_t* out, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < oracle->cheatMemorySize ? size : oracle->cheatMemorySize;
	memcpy(out, oracle->cheatMemory, copy);
}
