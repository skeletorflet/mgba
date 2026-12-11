/* Test oracle for the top-level GBA savestate serializer.
 *
 * Compiles the unmodified src/gba/serialize.c. The subunit serializers it calls live in other
 * translation units; here they are deterministic slot writers so both implementations can be
 * compared byte for byte. The fake machine supplies the scheduler, the CPU memory-map seam and a
 * logging stub.
 */

#include <mgba/core/timing.h>
#include <mgba/internal/arm/arm.h>
#include <mgba/internal/arm/macros.h>
#include <mgba/internal/gba/audio.h>
#include <mgba/internal/gba/cart/matrix.h>
#include <mgba/internal/gba/cart/unlicensed.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/savedata.h>
#include <mgba/internal/gba/serialize.h>
#include <mgba/internal/gba/video.h>

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_ACTIVE_SIZE 0x20000
#define ORACLE_CALL_MAX 16

#define ORACLE_AUDIO 0x130
#define ORACLE_VIDEO 0x1F0
#define ORACLE_TIMERS 0x200
#define ORACLE_DMA 0x250
#define ORACLE_HARDWARE 0x290
#define ORACLE_MATRIX 0x2D0
#define ORACLE_SAVEDATA 0x2E0
#define ORACLE_CARTRIDGE 0x328
#define ORACLE_SAMPLES 0x370
#define ORACLE_BUS 0x3D0
#define ORACLE_IO 0x400
#define ORACLE_PALETTE 0x800
#define ORACLE_VRAM_END 0x19000
#define ORACLE_IWRAM 0x19000
#define ORACLE_WRAM 0x21000
#define ORACLE_STATE_SIZE 0x61000

enum OracleCall {
	ORACLE_CALL_MEMORY = 1,
	ORACLE_CALL_IO = 2,
	ORACLE_CALL_UNL_CART = 3,
	ORACLE_CALL_VIDEO = 4,
	ORACLE_CALL_AUDIO = 5,
	ORACLE_CALL_SAVEDATA = 6,
	ORACLE_CALL_MATRIX = 7,
};

struct OracleConfig {
	uint32_t bios_checksum;
	uint32_t rom_crc32;
	uint32_t master_cycles;
	uint64_t global_cycles;
	int32_t relative_cycles;
	int32_t irq_delay;
	int32_t irq_scheduled;
	int32_t rom_present;
	uint32_t unl_type;
	uint32_t rom_id;
	uint8_t title[12];
	uint64_t rom_size;
	int32_t gprs[16];
	uint32_t cpsr;
	uint32_t spsr;
	int32_t cycles;
	int32_t next_event;
	int32_t banked_registers[6][7];
	int32_t banked_spsrs[6];
	uint32_t prefetch[2];
	uint32_t bios_prefetch;
	uint32_t last_prefetched_pc;
	int32_t halted;
	uint32_t postflg;
	int32_t cpu_blocked;
	uint32_t keys_last;
	uint32_t bios_stall;
	uint32_t matrix_size;
	uint32_t active_mask;
	uint32_t active_seed;
};

struct OracleView {
	int32_t load_ok;
	int32_t timing_clears;
	int32_t timing_interrupts;
	int32_t irq_scheduled;
	int32_t irq_when;
	int32_t scheduled_delay;
	uint32_t active_region_pc;
	int32_t active_region_calls;
	int32_t serialize_calls[ORACLE_CALL_MAX];
	int32_t serialize_count;
	int32_t deserialize_calls[ORACLE_CALL_MAX];
	int32_t deserialize_count;
	uint32_t deserialize_values[8];
	int32_t halted;
	uint32_t postflg;
	int32_t cpu_blocked;
	uint32_t keys_last;
	uint32_t bios_stall;
	uint32_t bios_prefetch;
	uint32_t last_prefetched_pc;
	uint32_t master_cycles;
	uint64_t global_cycles;
	int32_t privilege_mode;
	int32_t execution_mode;
	uint32_t prefetch[2];
	int32_t gprs[16];
	uint32_t cpsr;
	uint32_t spsr;
	int32_t cycles;
	int32_t next_event;
	int32_t banked_registers[6][7];
	int32_t banked_spsrs[6];
};

struct OracleLayout {
	size_t size;
	size_t version_magic;
	size_t bios_checksum;
	size_t rom_crc32;
	size_t master_cycles;
	size_t title;
	size_t id;
	size_t gprs;
	size_t cpsr;
	size_t spsr;
	size_t cpu_cycles;
	size_t cpu_next_event;
	size_t banked_registers;
	size_t banked_spsrs;
	size_t audio;
	size_t video;
	size_t timers;
	size_t dma;
	size_t hardware;
	size_t matrix;
	size_t savedata;
	size_t bios_prefetch;
	size_t cpu_prefetch;
	size_t reserved_cpu;
	size_t global_cycles;
	size_t last_prefetched_pc;
	size_t misc_flags;
	size_t next_irq;
	size_t bios_stall;
	size_t cartridge;
	size_t samples;
	size_t current_samples;
	size_t bus;
	size_t reserved;
	size_t io;
	size_t pram;
	size_t oam;
	size_t vram;
	size_t iwram;
	size_t wram;
};

struct Oracle {
	struct GBA gba;
	struct ARMCore cpu;
	struct GBACartridge cart;
	uint8_t active[ORACLE_ACTIVE_SIZE];
	int32_t relative_cycles;
	uint32_t active_mask;
	uint32_t active_seed;
	int32_t irq_delay;
	int32_t irq_scheduled;
	int32_t irq_when;
	int32_t scheduled_delay;
	int32_t load_ok;
	int32_t timing_clears;
	int32_t timing_interrupts;
	int32_t active_region_calls;
	uint32_t active_region_pc;
	uint32_t deserialize_values[8];
	int32_t serialize_calls[ORACLE_CALL_MAX];
	int32_t serialize_count;
	int32_t deserialize_calls[ORACLE_CALL_MAX];
	int32_t deserialize_count;
};

/* ------------------------------------------------------------------------- */
/* Logging stubs.                                                             */

int _mLOG_CAT_GBA_STATE;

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
/* Timing: one IRQ event, relative to the master clock.                       */

void mTimingClear(struct mTiming* timing) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) timing - (offsetof(struct Oracle, gba) + offsetof(struct GBA, timing)));
	timing->root = NULL;
	timing->reroot = NULL;
	timing->masterCycles = 0;
	timing->globalCycles = 0;
	++oracle->timing_clears;
	oracle->irq_scheduled = 0;
}

void mTimingInterrupt(struct mTiming* timing) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) timing - (offsetof(struct Oracle, gba) + offsetof(struct GBA, timing)));
	++oracle->timing_interrupts;
	if (!timing->root) {
		return;
	}
	timing->reroot = timing->root;
	timing->root = NULL;
}

void mTimingSchedule(struct mTiming* timing, struct mTimingEvent* event, int32_t when) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) timing - (offsetof(struct Oracle, gba) + offsetof(struct GBA, timing)));
	int32_t relative = when + *timing->relativeCycles;
	event->when = (uint32_t) relative + timing->masterCycles;
	event->next = (struct mTimingEvent*) 1;
	oracle->scheduled_delay = when;
	oracle->irq_when = (int32_t) event->when;
	oracle->irq_scheduled = 1;
}

bool mTimingIsScheduled(const struct mTiming* timing, const struct mTimingEvent* event) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) timing - (offsetof(struct Oracle, gba) + offsetof(struct GBA, timing)));
	(void) event;
	return oracle->irq_scheduled != 0;
}

int32_t mTimingCurrentTime(const struct mTiming* timing) {
	return (int32_t) (timing->masterCycles + (uint32_t) *timing->relativeCycles);
}

/* ------------------------------------------------------------------------- */
/* CPU memory-map seam.                                                       */

static void oracleSetActiveRegion(struct ARMCore* cpu, uint32_t address) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) cpu - offsetof(struct Oracle, cpu));
	oracle->active_region_pc = address;
	++oracle->active_region_calls;
	cpu->memory.activeRegion = (const uint32_t*) oracle->active;
}

/* ------------------------------------------------------------------------- */
/* Deterministic slot writers.                                                */

static void oracleRecord(int32_t* calls, int32_t* count, enum OracleCall call) {
	if (*count < ORACLE_CALL_MAX) {
		calls[*count] = call;
	}
	++*count;
}

static struct Oracle* oracleFromMemory(const struct GBAMemory* memory) {
	return (struct Oracle*) ((uint8_t*) memory - (offsetof(struct Oracle, gba) + offsetof(struct GBA, memory)));
}

static void oracleFill(struct GBASerializedState* state, size_t offset, size_t length, uint8_t seed) {
	uint8_t* bytes = (uint8_t*) state;
	size_t i;
	for (i = 0; i < length; ++i) {
		bytes[offset + i] = (uint8_t) (seed + i);
	}
}

void GBAMemorySerialize(const struct GBAMemory* memory, struct GBASerializedState* state) {
	struct Oracle* oracle = oracleFromMemory(memory);
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_MEMORY);
	oracleFill(state, ORACLE_IWRAM, 0x8000, 0x11);
	oracleFill(state, ORACLE_WRAM, 0x40000, 0x22);
}

void GBAIOSerialize(struct GBA* gba, struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) gba;
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_IO);
	oracleFill(state, ORACLE_TIMERS, 0x50, 0x55);
	oracleFill(state, ORACLE_DMA, 0x40, 0x66);
	oracleFill(state, ORACLE_HARDWARE, 0x40, 0x44);
	oracleFill(state, ORACLE_BUS, 0x18, 0x77);
	oracleFill(state, ORACLE_IO, 0x400, 0x33);
}

void GBAUnlCartSerialize(const struct GBA* gba, struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) gba;
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_UNL_CART);
	oracleFill(state, ORACLE_CARTRIDGE, 0x48, 0x88);
	state->hw.unlCartFlags = 0x9999;
}

void GBAVideoSerialize(const struct GBAVideo* video, struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) video - (offsetof(struct Oracle, gba) + offsetof(struct GBA, video)));
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_VIDEO);
	oracleFill(state, ORACLE_VIDEO, 0x10, 0xAA);
	oracleFill(state, ORACLE_PALETTE, ORACLE_VRAM_END - ORACLE_PALETTE, 0xBB);
}

void GBAAudioSerialize(const struct GBAAudio* audio, struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) audio - (offsetof(struct Oracle, gba) + offsetof(struct GBA, audio)));
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_AUDIO);
	oracleFill(state, ORACLE_AUDIO, 0xC0, 0xCC);
	oracleFill(state, ORACLE_SAMPLES, 0x60, 0xDD);
}

void GBASavedataSerialize(const struct GBASavedata* savedata, struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) savedata - (offsetof(struct Oracle, gba) + offsetof(struct GBA, memory) + offsetof(struct GBAMemory, savedata)));
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_SAVEDATA);
	oracleFill(state, ORACLE_SAVEDATA, 0x14, 0xEE);
}

void GBAMatrixSerialize(const struct GBA* gba, struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) gba;
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_MATRIX);
	oracleFill(state, ORACLE_MATRIX, 0x10, 0xFE);
}

/* ------------------------------------------------------------------------- */
/* Deserializer hooks, recording the order and the first word of each slot.   */

static uint32_t oracleSlot(const struct GBASerializedState* state, size_t offset) {
	uint32_t value;
	LOAD_32(value, 0, (const uint8_t*) state + offset);
	return value;
}

void GBAMemoryDeserialize(struct GBAMemory* memory, const struct GBASerializedState* state) {
	struct Oracle* oracle = oracleFromMemory(memory);
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_MEMORY);
	oracle->deserialize_values[ORACLE_CALL_MEMORY] = oracleSlot(state, ORACLE_IWRAM);
}

void GBAIODeserialize(struct GBA* gba, const struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) gba;
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_IO);
	oracle->deserialize_values[ORACLE_CALL_IO] = oracleSlot(state, ORACLE_IO);
}

void GBAUnlCartDeserialize(struct GBA* gba, const struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) gba;
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_UNL_CART);
	oracle->deserialize_values[ORACLE_CALL_UNL_CART] = oracleSlot(state, ORACLE_CARTRIDGE);
}

void GBAVideoDeserialize(struct GBAVideo* video, const struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) video - (offsetof(struct Oracle, gba) + offsetof(struct GBA, video)));
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_VIDEO);
	oracle->deserialize_values[ORACLE_CALL_VIDEO] = oracleSlot(state, ORACLE_VIDEO);
}

void GBAAudioDeserialize(struct GBAAudio* audio, const struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) audio - (offsetof(struct Oracle, gba) + offsetof(struct GBA, audio)));
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_AUDIO);
	oracle->deserialize_values[ORACLE_CALL_AUDIO] = oracleSlot(state, ORACLE_AUDIO);
}

void GBASavedataDeserialize(struct GBASavedata* savedata, const struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) ((uint8_t*) savedata - (offsetof(struct Oracle, gba) + offsetof(struct GBA, memory) + offsetof(struct GBAMemory, savedata)));
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_SAVEDATA);
	oracle->deserialize_values[ORACLE_CALL_SAVEDATA] = oracleSlot(state, ORACLE_SAVEDATA);
}

void GBAMatrixDeserialize(struct GBA* gba, const struct GBASerializedState* state) {
	struct Oracle* oracle = (struct Oracle*) gba;
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_MATRIX);
	oracle->deserialize_values[ORACLE_CALL_MATRIX] = oracleSlot(state, ORACLE_MATRIX);
}

/* ------------------------------------------------------------------------- */
/* Oracle API.                                                               */

uint32_t oracle_savestate_magic(void) {
	return GBASavestateMagic;
}

uint32_t oracle_savestate_version(void) {
	return GBASavestateVersion;
}

size_t oracle_state_size(void) {
	return sizeof(struct GBASerializedState);
}

void* oracle_state_new(void) {
	return calloc(1, sizeof(struct GBASerializedState));
}

void oracle_state_free(void* state) {
	free(state);
}

void oracle_state_fill(void* state, uint8_t value) {
	memset(state, value, sizeof(struct GBASerializedState));
}

uint8_t* oracle_state_bytes(void* state) {
	return state;
}

void* oracle_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	oracle->gba.cpu = &oracle->cpu;
	oracle->cpu.memory.setActiveRegion = oracleSetActiveRegion;
	oracle->cpu.memory.activeRegion = (const uint32_t*) oracle->active;
	oracle->gba.timing.relativeCycles = &oracle->relative_cycles;
	oracle->gba.memory.rom = NULL;
	oracle->gba.memory.unl.type = GBA_UNL_CART_NONE;
	return oracle;
}

void oracle_free(void* handle) {
	free(handle);
}

void oracle_reset_log(void* handle) {
	struct Oracle* oracle = handle;
	oracle->serialize_count = 0;
	oracle->deserialize_count = 0;
	oracle->timing_clears = 0;
	oracle->timing_interrupts = 0;
	oracle->active_region_calls = 0;
	oracle->active_region_pc = 0;
	oracle->load_ok = 0;
	oracle->scheduled_delay = 0;
	oracle->irq_when = 0;
	memset(oracle->serialize_calls, 0, sizeof(oracle->serialize_calls));
	memset(oracle->deserialize_calls, 0, sizeof(oracle->deserialize_calls));
	memset(oracle->deserialize_values, 0, sizeof(oracle->deserialize_values));
}

void oracle_configure(void* handle, const struct OracleConfig* config) {
	struct Oracle* oracle = handle;
	size_t i;
	struct GBA* gba = &oracle->gba;

	oracle_reset_log(oracle);

	gba->biosChecksum = config->bios_checksum;
	gba->romCrc32 = config->rom_crc32;
	gba->timing.masterCycles = config->master_cycles;
	gba->timing.globalCycles = config->global_cycles;
	oracle->relative_cycles = config->relative_cycles;
	oracle->irq_delay = config->irq_delay;
	oracle->irq_scheduled = config->irq_scheduled;
	gba->irqEvent.when = config->master_cycles + (uint32_t) config->relative_cycles + (uint32_t) config->irq_delay;

	memset(&oracle->cart, 0, sizeof(oracle->cart));
	memcpy(oracle->cart.title, config->title, sizeof(oracle->cart.title));
	oracle->cart.id = config->rom_id;
	gba->memory.rom = config->rom_present ? (uint32_t*) &oracle->cart : NULL;
	gba->memory.romSize = (size_t) config->rom_size;
	gba->memory.unl.type = (enum GBAUnlCartType) config->unl_type;
	gba->memory.unl.multi.rom = config->rom_present ? (uint32_t*) &oracle->cart : NULL;
	gba->memory.unl.multi.fullSize = (size_t) config->rom_size;
	gba->memory.matrix.size = config->matrix_size;

	memcpy(gba->cpu->gprs, config->gprs, sizeof(config->gprs));
	gba->cpu->cpsr.packed = (int32_t) config->cpsr;
	gba->cpu->spsr.packed = (int32_t) config->spsr;
	gba->cpu->cycles = config->cycles;
	gba->cpu->nextEvent = config->next_event;
	memcpy(gba->cpu->bankedRegisters, config->banked_registers, sizeof(config->banked_registers));
	memcpy(gba->cpu->bankedSPSRs, config->banked_spsrs, sizeof(config->banked_spsrs));
	gba->cpu->prefetch[0] = config->prefetch[0];
	gba->cpu->prefetch[1] = config->prefetch[1];
	gba->cpu->halted = config->halted;
	gba->cpu->privilegeMode = (enum PrivilegeMode) 0;
	gba->cpu->executionMode = MODE_ARM;

	gba->memory.biosPrefetch = config->bios_prefetch;
	gba->memory.lastPrefetchedPc = config->last_prefetched_pc;
	gba->memory.io[GBA_REG(POSTFLG)] = (uint16_t) config->postflg;
	gba->cpuBlocked = config->cpu_blocked;
	gba->keysLast = (uint16_t) config->keys_last;
	gba->biosStall = config->bios_stall;

	oracle->active_mask = config->active_mask;
	oracle->active_seed = config->active_seed;
	oracle->cpu.memory.activeMask = config->active_mask;
	oracle->cpu.memory.activeRegion = (const uint32_t*) oracle->active;
	for (i = 0; i < ORACLE_ACTIVE_SIZE; ++i) {
		oracle->active[i] = (uint8_t) (config->active_seed + i);
	}
}

void oracle_serialize(void* handle, void* state) {
	struct Oracle* oracle = handle;
	GBASerialize(&oracle->gba, state);
}

int oracle_deserialize(void* handle, const void* bytes, size_t length) {
	struct Oracle* oracle = handle;
	struct GBASerializedState* state = calloc(1, sizeof(*state));
	int result;
	if (length > sizeof(*state)) {
		length = sizeof(*state);
	}
	memcpy(state, bytes, length);
	result = GBADeserialize(&oracle->gba, state) ? 1 : 0;
	oracle->load_ok = result;
	free(state);
	return result;
}

void oracle_view(void* handle, struct OracleView* view) {
	struct Oracle* oracle = handle;
	const struct GBA* gba = &oracle->gba;
	memset(view, 0, sizeof(*view));
	view->load_ok = oracle->load_ok;
	view->timing_clears = oracle->timing_clears;
	view->timing_interrupts = oracle->timing_interrupts;
	view->irq_scheduled = oracle->irq_scheduled;
	view->irq_when = oracle->irq_when;
	view->scheduled_delay = oracle->scheduled_delay;
	view->active_region_pc = oracle->active_region_pc;
	view->active_region_calls = oracle->active_region_calls;
	memcpy(view->serialize_calls, oracle->serialize_calls, sizeof(view->serialize_calls));
	view->serialize_count = oracle->serialize_count;
	memcpy(view->deserialize_calls, oracle->deserialize_calls, sizeof(view->deserialize_calls));
	view->deserialize_count = oracle->deserialize_count;
	memcpy(view->deserialize_values, oracle->deserialize_values, sizeof(view->deserialize_values));
	view->halted = gba->cpu->halted;
	view->postflg = gba->memory.io[GBA_REG(POSTFLG)];
	view->cpu_blocked = gba->cpuBlocked;
	view->keys_last = gba->keysLast;
	view->bios_stall = gba->biosStall;
	view->bios_prefetch = gba->memory.biosPrefetch;
	view->last_prefetched_pc = gba->memory.lastPrefetchedPc;
	view->master_cycles = gba->timing.masterCycles;
	view->global_cycles = gba->timing.globalCycles;
	view->privilege_mode = gba->cpu->privilegeMode;
	view->execution_mode = gba->cpu->executionMode;
	view->prefetch[0] = gba->cpu->prefetch[0];
	view->prefetch[1] = gba->cpu->prefetch[1];
	memcpy(view->gprs, gba->cpu->gprs, sizeof(view->gprs));
	view->cpsr = (uint32_t) gba->cpu->cpsr.packed;
	view->spsr = (uint32_t) gba->cpu->spsr.packed;
	view->cycles = gba->cpu->cycles;
	view->next_event = gba->cpu->nextEvent;
	memcpy(view->banked_registers, gba->cpu->bankedRegisters, sizeof(view->banked_registers));
	memcpy(view->banked_spsrs, gba->cpu->bankedSPSRs, sizeof(view->banked_spsrs));
}

void oracle_layout(struct OracleLayout* layout) {
	memset(layout, 0, sizeof(*layout));
	layout->size = sizeof(struct GBASerializedState);
	layout->version_magic = offsetof(struct GBASerializedState, versionMagic);
	layout->bios_checksum = offsetof(struct GBASerializedState, biosChecksum);
	layout->rom_crc32 = offsetof(struct GBASerializedState, romCrc32);
	layout->master_cycles = offsetof(struct GBASerializedState, masterCycles);
	layout->title = offsetof(struct GBASerializedState, title);
	layout->id = offsetof(struct GBASerializedState, id);
	layout->gprs = offsetof(struct GBASerializedState, cpu.gprs);
	layout->cpsr = offsetof(struct GBASerializedState, cpu.cpsr);
	layout->spsr = offsetof(struct GBASerializedState, cpu.spsr);
	layout->cpu_cycles = offsetof(struct GBASerializedState, cpu.cycles);
	layout->cpu_next_event = offsetof(struct GBASerializedState, cpu.nextEvent);
	layout->banked_registers = offsetof(struct GBASerializedState, cpu.bankedRegisters);
	layout->banked_spsrs = offsetof(struct GBASerializedState, cpu.bankedSPSRs);
	layout->audio = offsetof(struct GBASerializedState, audio);
	layout->video = offsetof(struct GBASerializedState, video);
	layout->timers = offsetof(struct GBASerializedState, timers);
	layout->dma = offsetof(struct GBASerializedState, dma);
	layout->hardware = offsetof(struct GBASerializedState, hw);
	layout->matrix = offsetof(struct GBASerializedState, matrix);
	layout->savedata = offsetof(struct GBASerializedState, savedata);
	layout->bios_prefetch = offsetof(struct GBASerializedState, biosPrefetch);
	layout->cpu_prefetch = offsetof(struct GBASerializedState, cpuPrefetch);
	layout->reserved_cpu = offsetof(struct GBASerializedState, reservedCpu);
	layout->global_cycles = offsetof(struct GBASerializedState, globalCycles);
	layout->last_prefetched_pc = offsetof(struct GBASerializedState, lastPrefetchedPc);
	layout->misc_flags = offsetof(struct GBASerializedState, miscFlags);
	layout->next_irq = offsetof(struct GBASerializedState, nextIrq);
	layout->bios_stall = offsetof(struct GBASerializedState, biosStall);
	layout->cartridge = offsetof(struct GBASerializedState, matrix2);
	layout->samples = offsetof(struct GBASerializedState, samples);
	layout->current_samples = offsetof(struct GBASerializedState, currentSamples);
	layout->bus = offsetof(struct GBASerializedState, bus);
	layout->reserved = offsetof(struct GBASerializedState, reserved);
	layout->io = offsetof(struct GBASerializedState, io);
	layout->pram = offsetof(struct GBASerializedState, pram);
	layout->oam = offsetof(struct GBASerializedState, oam);
	layout->vram = offsetof(struct GBASerializedState, vram);
	layout->iwram = offsetof(struct GBASerializedState, iwram);
	layout->wram = offsetof(struct GBASerializedState, wram);
}
