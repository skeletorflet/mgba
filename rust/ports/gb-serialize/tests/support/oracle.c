/* Test oracle for the top-level GB savestate serializer.
 *
 * Compiles the unmodified src/gb/serialize.c. The subunit serializers it calls live in other
 * translation units; here they are deterministic slot writers so both implementations can be
 * compared byte for byte. The fake machine supplies the scheduler, the BIOS seams, the Super
 * Game Boy renderer buffers and a logging stub.
 */

#include <mgba/core/timing.h>
#include <mgba/internal/gb/audio.h>
#include <mgba/internal/gb/gb.h>
#include <mgba/internal/gb/io.h>
#include <mgba/internal/gb/memory.h>
#include <mgba/internal/gb/serialize.h>
#include <mgba/internal/gb/timer.h>
#include <mgba/internal/gb/video.h>
#include <mgba/internal/sm83/sm83.h>

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

const uint32_t DMG_SM83_FREQUENCY = 0x400000;

enum OracleCall {
	ORACLE_CALL_MEMORY = 1,
	ORACLE_CALL_IO = 2,
	ORACLE_CALL_VIDEO = 3,
	ORACLE_CALL_TIMER = 4,
	ORACLE_CALL_AUDIO = 5,
};

#define ORACLE_CALL_MAX 8

#define ORACLE_IO_OFFSET 0x300
#define ORACLE_HRAM_OFFSET 0x380
#define ORACLE_IE_OFFSET 0x3FF
#define ORACLE_VRAM_OFFSET 0x400
#define ORACLE_WRAM_OFFSET 0x4400

#define ORACLE_CONTAINER(field, ptr) \
	((struct Oracle*) ((uint8_t*) (ptr) - offsetof(struct Oracle, field)))

struct OracleConfig {
	uint32_t rom_crc32;
	uint32_t master_cycles;
	uint64_t global_cycles;
	int32_t rom_present;
	uint8_t title[16];
	uint8_t title_buggy[16];
	uint32_t model;

	uint8_t regs[8];
	uint16_t sp;
	uint16_t pc;
	uint16_t index;
	int32_t cycles;
	int32_t next_event;
	uint8_t bus;
	uint8_t execution_state;
	int32_t condition;
	int32_t irq_pending;
	int32_t halted;
	uint32_t double_speed;
	int32_t cpu_blocked;

	int32_t current_time;
	uint32_t ei_when;
	int32_t ei_scheduled;

	uint32_t sgb_command;
	int32_t sgb_bit;
	int32_t current_sgb_bits;
	int32_t sgb_buffer_index;
	uint32_t sgb_controllers;
	uint32_t sgb_current_controller;
	int32_t sgb_increment;
	int32_t sgb_render_mode;
	uint8_t sgb_packet[128];
	uint8_t sgb_in_progress[16];
	int32_t sgb_have_char;
	int32_t sgb_have_map;
	int32_t sgb_have_pal;
	int32_t sgb_have_atf;
	int32_t sgb_have_attr;
	uint32_t sgb_seed;

	uint32_t memory_seed;
	uint32_t io_seed;
	uint32_t video_seed;
	uint32_t timer_seed;
	uint32_t audio_seed;

	int32_t bios_present;
};

struct Oracle {
	struct GB gb;
	struct SM83Core cpu;
	struct GBVideoRenderer renderer;
	uint8_t rom[0x200];

	uint8_t sgb_char[0x2000];
	uint8_t sgb_map[0x1000];
	uint8_t sgb_pal[0x1000];
	uint8_t sgb_atf[0x1000];
	uint8_t sgb_attr[90 * 45];

	int32_t load_ok;
	int32_t timing_clears;
	int32_t timing_interrupts;
	int32_t ei_scheduled;
	uint32_t ei_when;
	int32_t current_time;

	int32_t serialize_calls[ORACLE_CALL_MAX];
	int32_t serialize_count;
	int32_t deserialize_calls[ORACLE_CALL_MAX];
	int32_t deserialize_count;
	uint32_t deserialize_values[8];

	int32_t bios_mapped;
	int32_t unmap_calls;
	int32_t map_calls;
	int32_t active_region_pc;
	int32_t active_region_calls;
	int32_t sgb_write_calls;
	uint8_t sgb_write_packet[16];

	uint32_t memory_seed;
	uint32_t io_seed;
	uint32_t video_seed;
	uint32_t timer_seed;
	uint32_t audio_seed;
};

struct OracleView {
	int32_t load_ok;
	int32_t timing_clears;
	int32_t timing_interrupts;
	int32_t ei_scheduled;
	uint32_t ei_when;

	int32_t serialize_calls[ORACLE_CALL_MAX];
	int32_t serialize_count;
	int32_t deserialize_calls[ORACLE_CALL_MAX];
	int32_t deserialize_count;
	uint32_t deserialize_values[8];

	uint32_t master_cycles;
	uint64_t global_cycles;
	int32_t model;
	int32_t audio_style;
	int32_t bios_mapped;
	int32_t unmap_calls;
	int32_t map_calls;

	uint8_t regs[8];
	uint16_t sp;
	uint16_t pc;
	uint16_t index;
	int32_t cycles;
	int32_t next_event;
	uint8_t bus;
	uint8_t execution_state;
	int32_t condition;
	int32_t irq_pending;
	int32_t halted;
	int32_t double_speed;
	int32_t cpu_blocked;
	int32_t t_multiplier;

	int32_t active_region_pc;
	int32_t active_region_calls;

	uint8_t sgb_command;
	uint8_t sgb_bits;
	uint32_t sgb_flags;
	int32_t sgb_current_bits;
	int32_t sgb_render_mode;
	int32_t sgb_buffer_index;
	int32_t sgb_controllers;
	int32_t sgb_current_controller;
	int32_t sgb_increment;
	uint8_t sgb_packet[128];
	uint8_t sgb_in_progress[16];

	int32_t sgb_have_char;
	int32_t sgb_have_map;
	int32_t sgb_have_pal;
	int32_t sgb_have_atf;
	int32_t sgb_have_attr;
	uint8_t sgb_char[0x2000];
	uint8_t sgb_map[0x1000];
	uint8_t sgb_pal[0x1000];
	uint8_t sgb_atf[0x1000];
	uint8_t sgb_attr[90];

	int32_t sgb_write_calls;
	uint8_t sgb_write_packet[16];
};

struct OracleLayout {
	size_t size;
	size_t version_magic;
	size_t rom_crc32;
	size_t model;
	size_t master_cycles;
	size_t title;
	size_t cpu_a;
	size_t cpu_sp;
	size_t cpu_pc;
	size_t cpu_cycles;
	size_t cpu_next_event;
	size_t cpu_index;
	size_t cpu_bus;
	size_t cpu_execution_state;
	size_t cpu_ei_pending;
	size_t cpu_flags;
	size_t audio;
	size_t video;
	size_t video_x;
	size_t video_ly;
	size_t video_flags;
	size_t video_bcp_index;
	size_t video_ocp_index;
	size_t timer;
	size_t memory;
	size_t memory_dma_dest;
	size_t memory_dma_remaining;
	size_t global_cycles;
	size_t cart_bus_pc;
	size_t reserved;
	size_t audio2;
	size_t oam;
	size_t io;
	size_t hram;
	size_t ie;
	size_t vram;
	size_t wram;
	size_t reserved2;
	size_t mbc_registers;
	size_t sgb;
	size_t sgb_attributes;
	size_t sgb_command;
	size_t sgb_bits;
	size_t sgb_flags;
	size_t sgb_in_progress_packet;
	size_t sgb_packet;
	size_t sgb_char_ram;
	size_t sgb_map_ram;
	size_t sgb_pal_ram;
	size_t sgb_atf_ram;
};

static void oracleFillState(struct GBSerializedState* state, size_t offset, size_t length, uint8_t seed) {
	uint8_t* bytes = (uint8_t*) state;
	size_t i;
	for (i = 0; i < length; ++i) {
		bytes[offset + i] = (uint8_t) (seed + i);
	}
}

static uint32_t oracleHashAccumulate(uint32_t hash, const void* data, size_t length) {
	const uint8_t* bytes = data;
	size_t i;
	for (i = 0; i < length; ++i) {
		hash = (hash ^ bytes[i]) * 0x01000193u;
	}
	return hash;
}

static void oracleRecord(int32_t* calls, int32_t* count, enum OracleCall call) {
	if (*count < ORACLE_CALL_MAX) {
		calls[*count] = call;
	}
	++*count;
}

static struct Oracle* oracleFromGB(const struct GB* gb) {
	return ORACLE_CONTAINER(gb, gb);
}

static struct Oracle* oracleFromVideo(const struct GBVideo* video) {
	return (struct Oracle*) ((uint8_t*) video - offsetof(struct Oracle, gb) - offsetof(struct GB, video));
}

static struct Oracle* oracleFromTimer(const struct GBTimer* timer) {
	return (struct Oracle*) ((uint8_t*) timer - offsetof(struct Oracle, gb) - offsetof(struct GB, timer));
}

static struct Oracle* oracleFromAudio(const struct GBAudio* audio) {
	return (struct Oracle*) ((uint8_t*) audio - offsetof(struct Oracle, gb) - offsetof(struct GB, audio));
}

/* Subunit serializers: deterministic slot writers. */

void GBMemorySerialize(const struct GB* gb, struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromGB(gb);
	uint8_t seed = (uint8_t) oracle->memory_seed;
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_MEMORY);
	oracleFillState(state, offsetof(struct GBSerializedState, memory), sizeof(state->memory), seed);
	oracleFillState(state, offsetof(struct GBSerializedState, hram), GB_SIZE_HRAM, seed + 1);
	oracleFillState(state, offsetof(struct GBSerializedState, wram), GB_SIZE_WORKING_RAM, seed + 2);
	oracleFillState(state, offsetof(struct GBSerializedState, huc3Registers), sizeof(state->huc3Registers), seed + 3);
	state->cartBusPc = (uint16_t) (seed | 0x0101u);
	state->memory.dmaDest = 0;
	state->memory.dmaRemaining = 0;
}

void GBIOSerialize(const struct GB* gb, struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromGB(gb);
	uint8_t seed = (uint8_t) oracle->io_seed;
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_IO);
	oracleFillState(state, offsetof(struct GBSerializedState, io), GB_SIZE_IO, seed);
	state->io[GB_REG_BANK] = 0;
	state->ie = (uint8_t) (seed ^ 0x5A);
}

void GBVideoSerialize(const struct GBVideo* video, struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromVideo(video);
	uint8_t seed = (uint8_t) oracle->video_seed;
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_VIDEO);
	oracleFillState(state, offsetof(struct GBSerializedState, video), sizeof(state->video), seed);
	oracleFillState(state, offsetof(struct GBSerializedState, oam), GB_SIZE_OAM, seed + 1);
	oracleFillState(state, offsetof(struct GBSerializedState, vram), GB_SIZE_VRAM, seed + 2);
	state->video.x = 0;
	state->video.ly = 0;
	state->video.flags = 0;
	state->video.bcpIndex = (uint16_t) (seed & 0x3F);
	state->video.ocpIndex = (uint16_t) ((seed >> 1) & 0x3F);
}

void GBTimerSerialize(const struct GBTimer* timer, struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromTimer(timer);
	uint8_t seed = (uint8_t) oracle->timer_seed;
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_TIMER);
	oracleFillState(state, offsetof(struct GBSerializedState, timer), sizeof(state->timer), seed);
}

void GBAudioSerialize(const struct GBAudio* audio, struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromAudio(audio);
	uint8_t seed = (uint8_t) oracle->audio_seed;
	oracleRecord(oracle->serialize_calls, &oracle->serialize_count, ORACLE_CALL_AUDIO);
	oracleFillState(state, offsetof(struct GBSerializedState, audio), sizeof(state->audio), seed);
	oracleFillState(state, offsetof(struct GBSerializedState, audio2), sizeof(state->audio2), seed + 1);
}

/* Subunit deserializers: record the order and the bytes handed over. */

void GBMemoryDeserialize(struct GB* gb, const struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromGB(gb);
	uint32_t hash = 2166136261u;
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_MEMORY);
	hash = oracleHashAccumulate(hash, &state->memory, sizeof(state->memory));
	hash = oracleHashAccumulate(hash, &state->cartBusPc, sizeof(state->cartBusPc));
	hash = oracleHashAccumulate(hash, state->hram, GB_SIZE_HRAM);
	hash = oracleHashAccumulate(hash, state->wram, GB_SIZE_WORKING_RAM);
	hash = oracleHashAccumulate(hash, state->huc3Registers, sizeof(state->huc3Registers));
	if (oracle->deserialize_count <= ORACLE_CALL_MAX) {
		oracle->deserialize_values[oracle->deserialize_count - 1] = hash;
	}
}

void GBIODeserialize(struct GB* gb, const struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromGB(gb);
	uint32_t hash = 2166136261u;
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_IO);
	memcpy(gb->memory.io, state->io, GB_SIZE_IO);
	gb->memory.ie = state->ie;
	hash = oracleHashAccumulate(hash, state->io, GB_SIZE_IO);
	hash = oracleHashAccumulate(hash, &state->ie, sizeof(state->ie));
	if (oracle->deserialize_count <= ORACLE_CALL_MAX) {
		oracle->deserialize_values[oracle->deserialize_count - 1] = hash;
	}
}

void GBVideoDeserialize(struct GBVideo* video, const struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromVideo(video);
	uint32_t hash = 2166136261u;
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_VIDEO);
	hash = oracleHashAccumulate(hash, &state->video, sizeof(state->video));
	hash = oracleHashAccumulate(hash, state->oam, GB_SIZE_OAM);
	hash = oracleHashAccumulate(hash, state->vram, GB_SIZE_VRAM);
	if (oracle->deserialize_count <= ORACLE_CALL_MAX) {
		oracle->deserialize_values[oracle->deserialize_count - 1] = hash;
	}
}

void GBTimerDeserialize(struct GBTimer* timer, const struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromTimer(timer);
	uint32_t hash = 2166136261u;
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_TIMER);
	hash = oracleHashAccumulate(hash, &state->timer, sizeof(state->timer));
	if (oracle->deserialize_count <= ORACLE_CALL_MAX) {
		oracle->deserialize_values[oracle->deserialize_count - 1] = hash;
	}
}

void GBAudioDeserialize(struct GBAudio* audio, const struct GBSerializedState* state) {
	struct Oracle* oracle = oracleFromAudio(audio);
	uint32_t hash = 2166136261u;
	oracleRecord(oracle->deserialize_calls, &oracle->deserialize_count, ORACLE_CALL_AUDIO);
	hash = oracleHashAccumulate(hash, &state->audio, sizeof(state->audio));
	hash = oracleHashAccumulate(hash, &state->audio2, sizeof(state->audio2));
	if (oracle->deserialize_count <= ORACLE_CALL_MAX) {
		oracle->deserialize_values[oracle->deserialize_count - 1] = hash;
	}
}

/* BIOS seams. */

void GBUnmapBIOS(struct GB* gb) {
	struct Oracle* oracle = oracleFromGB(gb);
	++oracle->unmap_calls;
	oracle->bios_mapped = 0;
}

void GBMapBIOS(struct GB* gb) {
	struct Oracle* oracle = oracleFromGB(gb);
	++oracle->map_calls;
	oracle->bios_mapped = 1;
}

/* Video seam used at the end of the SGB restore. */

void GBVideoWriteSGBPacket(struct GBVideo* video, uint8_t* data) {
	struct Oracle* oracle = oracleFromVideo(video);
	++oracle->sgb_write_calls;
	if (oracle->sgb_write_calls == 1) {
		memcpy(oracle->sgb_write_packet, data, sizeof(oracle->sgb_write_packet));
	}
}

/* Scheduler seams. */

int32_t mTimingCurrentTime(const struct mTiming* timing) {
	struct Oracle* oracle = ORACLE_CONTAINER(gb.timing, timing);
	return oracle->current_time;
}

bool mTimingIsScheduled(const struct mTiming* timing, const struct mTimingEvent* event) {
	struct Oracle* oracle = ORACLE_CONTAINER(gb.timing, timing);
	if (event == &oracle->gb.eiPending) {
		return oracle->ei_scheduled != 0;
	}
	return false;
}

void mTimingSchedule(struct mTiming* timing, struct mTimingEvent* event, int32_t when) {
	struct Oracle* oracle = ORACLE_CONTAINER(gb.timing, timing);
	event->when = (uint32_t) when + (uint32_t) oracle->current_time;
	if (event == &oracle->gb.eiPending) {
		oracle->ei_scheduled = 1;
		oracle->ei_when = event->when;
	}
}

void mTimingClear(struct mTiming* timing) {
	struct Oracle* oracle = ORACLE_CONTAINER(gb.timing, timing);
	++oracle->timing_clears;
	timing->root = NULL;
	timing->reroot = NULL;
}

void mTimingInterrupt(struct mTiming* timing) {
	struct Oracle* oracle = ORACLE_CONTAINER(gb.timing, timing);
	++oracle->timing_interrupts;
}

/* CPU memory-map seam. */

static void oracleSetActiveRegion(struct SM83Core* cpu, uint16_t address) {
	struct Oracle* oracle = ORACLE_CONTAINER(cpu, cpu);
	oracle->active_region_pc = address;
	++oracle->active_region_calls;
	cpu->memory.activeRegion = NULL;
	cpu->memory.activeMask = 0;
	cpu->memory.activeRegionEnd = 0;
}

/* Logging seams. */

const char* GBModelToName(enum GBModel model) {
	(void) model;
	return "DMG";
}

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

/* Anonymous allocation seam for SGB renderer memory. */

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size);
}

/* Oracle API. */

static void oracleReleaseSgb(struct Oracle* oracle) {
	if (oracle->renderer.sgbCharRam && oracle->renderer.sgbCharRam != oracle->sgb_char) {
		free(oracle->renderer.sgbCharRam);
	}
	if (oracle->renderer.sgbMapRam && oracle->renderer.sgbMapRam != oracle->sgb_map) {
		free(oracle->renderer.sgbMapRam);
	}
	if (oracle->renderer.sgbPalRam && oracle->renderer.sgbPalRam != oracle->sgb_pal) {
		free(oracle->renderer.sgbPalRam);
	}
	if (oracle->renderer.sgbAttributeFiles && oracle->renderer.sgbAttributeFiles != oracle->sgb_atf) {
		free(oracle->renderer.sgbAttributeFiles);
	}
	if (oracle->renderer.sgbAttributes && oracle->renderer.sgbAttributes != oracle->sgb_attr) {
		free(oracle->renderer.sgbAttributes);
	}
	oracle->renderer.sgbCharRam = NULL;
	oracle->renderer.sgbMapRam = NULL;
	oracle->renderer.sgbPalRam = NULL;
	oracle->renderer.sgbAttributeFiles = NULL;
	oracle->renderer.sgbAttributes = NULL;
}

void* oracle_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->gb.cpu = &oracle->cpu;
	oracle->cpu.master = &oracle->gb.d;
	oracle->cpu.memory.setActiveRegion = oracleSetActiveRegion;
	oracle->gb.video.p = &oracle->gb;
	oracle->gb.video.renderer = &oracle->renderer;
	oracle->gb.audio.p = &oracle->gb;
	oracle->gb.audio.timing = &oracle->gb.timing;
	oracle->gb.timer.p = &oracle->gb;
	oracle->gb.timing.relativeCycles = &oracle->cpu.cycles;
	oracle->gb.timing.nextEvent = &oracle->cpu.nextEvent;
	oracle->gb.biosVf = (struct VFile*) &oracle->rom;
	oracle->gb.memory.rom = NULL;
	oracle->bios_mapped = 1;
	return oracle;
}

void oracle_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	oracleReleaseSgb(oracle);
	free(oracle);
}

uint32_t oracle_savestate_magic(void) {
	return GBSavestateMagic;
}

uint32_t oracle_savestate_version(void) {
	return GBSavestateVersion;
}

size_t oracle_state_size(void) {
	return sizeof(struct GBSerializedState);
}

void* oracle_state_new(void) {
	return calloc(1, sizeof(struct GBSerializedState));
}

void oracle_state_free(void* state) {
	free(state);
}

void oracle_state_fill(void* state, uint8_t value) {
	memset(state, value, sizeof(struct GBSerializedState));
}

uint8_t* oracle_state_bytes(void* state) {
	return state;
}

static void oracleFillSgbRam(uint8_t* buffer, size_t length, uint32_t seed) {
	size_t i;
	for (i = 0; i < length; ++i) {
		buffer[i] = (uint8_t) (seed + i);
	}
}

void oracle_configure(void* handle, const struct OracleConfig* config) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	int i;

	oracleReleaseSgb(oracle);

	oracle->load_ok = 0;
	oracle->timing_clears = 0;
	oracle->timing_interrupts = 0;
	oracle->ei_scheduled = config->ei_scheduled;
	oracle->ei_when = config->ei_when;
	oracle->current_time = config->current_time;
	oracle->serialize_count = 0;
	oracle->deserialize_count = 0;
	for (i = 0; i < ORACLE_CALL_MAX; ++i) {
		oracle->serialize_calls[i] = 0;
		oracle->deserialize_calls[i] = 0;
	}
	for (i = 0; i < 8; ++i) {
		oracle->deserialize_values[i] = 0;
	}
	oracle->bios_mapped = 1;
	oracle->unmap_calls = 0;
	oracle->map_calls = 0;
	oracle->active_region_pc = 0;
	oracle->active_region_calls = 0;
	oracle->sgb_write_calls = 0;
	memset(oracle->sgb_write_packet, 0, sizeof(oracle->sgb_write_packet));

	oracle->memory_seed = config->memory_seed;
	oracle->io_seed = config->io_seed;
	oracle->video_seed = config->video_seed;
	oracle->timer_seed = config->timer_seed;
	oracle->audio_seed = config->audio_seed;

	memset(oracle->rom, 0, sizeof(oracle->rom));
	memcpy(oracle->rom + 0x34, config->title_buggy, 16);
	memcpy(oracle->rom + 0x134, config->title, 16);
	gb->memory.rom = config->rom_present ? oracle->rom : NULL;

	gb->romCrc32 = config->rom_crc32;
	gb->timing.masterCycles = config->master_cycles;
	gb->timing.globalCycles = config->global_cycles;
	gb->timing.root = NULL;
	gb->timing.reroot = NULL;
	gb->model = (enum GBModel) config->model;

	oracle->cpu.a = config->regs[0];
	oracle->cpu.f.packed = config->regs[1];
	oracle->cpu.b = config->regs[2];
	oracle->cpu.c = config->regs[3];
	oracle->cpu.d = config->regs[4];
	oracle->cpu.e = config->regs[5];
	oracle->cpu.h = config->regs[6];
	oracle->cpu.l = config->regs[7];
	oracle->cpu.sp = config->sp;
	oracle->cpu.pc = config->pc;
	oracle->cpu.index = config->index;
	oracle->cpu.cycles = config->cycles;
	oracle->cpu.nextEvent = config->next_event;
	oracle->cpu.bus = config->bus;
	oracle->cpu.executionState = (enum SM83ExecutionState) config->execution_state;
	oracle->cpu.condition = config->condition != 0;
	oracle->cpu.irqPending = config->irq_pending != 0;
	oracle->cpu.halted = config->halted != 0;
	oracle->cpu.tMultiplier = 2 - (int) config->double_speed;
	gb->doubleSpeed = config->double_speed;
	gb->cpuBlocked = config->cpu_blocked != 0;

	gb->eiPending.when = config->ei_when;
	gb->eiPending.callback = NULL;
	gb->eiPending.context = NULL;
	gb->eiPending.next = NULL;

	gb->biosVf = config->bios_present ? (struct VFile*) &oracle->rom : NULL;

	/* Audio style follows the configured model on a freshly configured machine. */
	gb->audio.style = gb->model < GB_MODEL_CGB ? GB_AUDIO_DMG : GB_AUDIO_CGB;

	gb->video.sgbCommandHeader = (uint8_t) config->sgb_command;
	gb->video.sgbBufferIndex = config->sgb_buffer_index;
	memcpy(gb->video.sgbPacketBuffer, config->sgb_packet, sizeof(gb->video.sgbPacketBuffer));
	gb->currentSgbBits = config->current_sgb_bits;
	gb->sgbBit = config->sgb_bit;
	gb->sgbControllers = (uint8_t) config->sgb_controllers;
	gb->sgbCurrentController = (uint8_t) config->sgb_current_controller;
	gb->sgbIncrement = config->sgb_increment != 0;
	memcpy(gb->sgbPacket, config->sgb_in_progress, sizeof(gb->sgbPacket));
	oracle->renderer.sgbRenderMode = config->sgb_render_mode;

	oracleFillSgbRam(oracle->sgb_char, sizeof(oracle->sgb_char), config->sgb_seed);
	oracleFillSgbRam(oracle->sgb_map, sizeof(oracle->sgb_map), config->sgb_seed + 1);
	oracleFillSgbRam(oracle->sgb_pal, sizeof(oracle->sgb_pal), config->sgb_seed + 2);
	oracleFillSgbRam(oracle->sgb_atf, sizeof(oracle->sgb_atf), config->sgb_seed + 3);
	oracleFillSgbRam(oracle->sgb_attr, sizeof(oracle->sgb_attr), config->sgb_seed + 4);
	oracle->renderer.sgbCharRam = config->sgb_have_char ? oracle->sgb_char : NULL;
	oracle->renderer.sgbMapRam = config->sgb_have_map ? oracle->sgb_map : NULL;
	oracle->renderer.sgbPalRam = config->sgb_have_pal ? oracle->sgb_pal : NULL;
	oracle->renderer.sgbAttributeFiles = config->sgb_have_atf ? oracle->sgb_atf : NULL;
	oracle->renderer.sgbAttributes = config->sgb_have_attr ? oracle->sgb_attr : NULL;
}

void oracle_serialize(void* handle, void* state) {
	struct Oracle* oracle = handle;
	GBSerialize(&oracle->gb, state);
}

void oracle_serialize_current(void* handle, void* state) {
	struct Oracle* oracle = handle;
	GBSerialize(&oracle->gb, state);
}

int32_t oracle_deserialize(void* handle, const void* bytes, size_t length) {
	struct Oracle* oracle = handle;
	struct GBSerializedState* state = calloc(1, sizeof(*state));
	bool result;
	if (!state) {
		return 0;
	}
	if (length > sizeof(*state)) {
		length = sizeof(*state);
	}
	memcpy(state, bytes, length);
	result = GBDeserialize(&oracle->gb, state);
	oracle->load_ok = result ? 1 : 0;
	free(state);
	return result ? 1 : 0;
}

void oracle_view(void* handle, struct OracleView* view) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	const struct GBVideoRenderer* renderer = &oracle->renderer;

	memset(view, 0, sizeof(*view));
	view->load_ok = oracle->load_ok;
	view->timing_clears = oracle->timing_clears;
	view->timing_interrupts = oracle->timing_interrupts;
	view->ei_scheduled = oracle->ei_scheduled;
	view->ei_when = oracle->ei_when;

	memcpy(view->serialize_calls, oracle->serialize_calls, sizeof(view->serialize_calls));
	view->serialize_count = oracle->serialize_count;
	memcpy(view->deserialize_calls, oracle->deserialize_calls, sizeof(view->deserialize_calls));
	view->deserialize_count = oracle->deserialize_count;
	memcpy(view->deserialize_values, oracle->deserialize_values, sizeof(view->deserialize_values));

	view->master_cycles = gb->timing.masterCycles;
	view->global_cycles = gb->timing.globalCycles;
	view->model = (int32_t) gb->model;
	view->audio_style = (int32_t) gb->audio.style;
	view->bios_mapped = oracle->bios_mapped;
	view->unmap_calls = oracle->unmap_calls;
	view->map_calls = oracle->map_calls;

	view->regs[0] = gb->cpu->a;
	view->regs[1] = gb->cpu->f.packed;
	view->regs[2] = gb->cpu->b;
	view->regs[3] = gb->cpu->c;
	view->regs[4] = gb->cpu->d;
	view->regs[5] = gb->cpu->e;
	view->regs[6] = gb->cpu->h;
	view->regs[7] = gb->cpu->l;
	view->sp = gb->cpu->sp;
	view->pc = gb->cpu->pc;
	view->index = gb->cpu->index;
	view->cycles = gb->cpu->cycles;
	view->next_event = gb->cpu->nextEvent;
	view->bus = gb->cpu->bus;
	view->execution_state = (uint8_t) gb->cpu->executionState;
	view->condition = gb->cpu->condition ? 1 : 0;
	view->irq_pending = gb->cpu->irqPending ? 1 : 0;
	view->halted = gb->cpu->halted ? 1 : 0;
	view->double_speed = (int32_t) gb->doubleSpeed;
	view->cpu_blocked = gb->cpuBlocked ? 1 : 0;
	view->t_multiplier = gb->cpu->tMultiplier;

	view->active_region_pc = oracle->active_region_pc;
	view->active_region_calls = oracle->active_region_calls;

	view->sgb_command = gb->video.sgbCommandHeader;
	view->sgb_bits = (uint8_t) gb->sgbBit;
	view->sgb_current_bits = gb->currentSgbBits;
	view->sgb_render_mode = renderer->sgbRenderMode;
	view->sgb_buffer_index = gb->video.sgbBufferIndex;
	view->sgb_controllers = gb->sgbControllers;
	view->sgb_current_controller = gb->sgbCurrentController;
	view->sgb_increment = gb->sgbIncrement ? 1 : 0;
	{
		uint32_t sgbFlags = 0;
		sgbFlags = GBSerializedSGBFlagsSetP1Bits(sgbFlags, gb->currentSgbBits);
		sgbFlags = GBSerializedSGBFlagsSetRenderMode(sgbFlags, renderer->sgbRenderMode);
		sgbFlags = GBSerializedSGBFlagsSetBufferIndex(sgbFlags, gb->video.sgbBufferIndex);
		sgbFlags = GBSerializedSGBFlagsSetReqControllers(sgbFlags, gb->sgbControllers);
		sgbFlags = GBSerializedSGBFlagsSetIncrement(sgbFlags, gb->sgbIncrement);
		sgbFlags = GBSerializedSGBFlagsSetCurrentController(sgbFlags, gb->sgbCurrentController);
		view->sgb_flags = sgbFlags;
	}
	memcpy(view->sgb_packet, gb->video.sgbPacketBuffer, sizeof(view->sgb_packet));
	memcpy(view->sgb_in_progress, gb->sgbPacket, sizeof(view->sgb_in_progress));

	view->sgb_have_char = renderer->sgbCharRam != NULL;
	view->sgb_have_map = renderer->sgbMapRam != NULL;
	view->sgb_have_pal = renderer->sgbPalRam != NULL;
	view->sgb_have_atf = renderer->sgbAttributeFiles != NULL;
	view->sgb_have_attr = renderer->sgbAttributes != NULL;
	if (renderer->sgbCharRam) {
		memcpy(view->sgb_char, renderer->sgbCharRam, sizeof(view->sgb_char));
	}
	if (renderer->sgbMapRam) {
		memcpy(view->sgb_map, renderer->sgbMapRam, sizeof(view->sgb_map));
	}
	if (renderer->sgbPalRam) {
		memcpy(view->sgb_pal, renderer->sgbPalRam, sizeof(view->sgb_pal));
	}
	if (renderer->sgbAttributeFiles) {
		memcpy(view->sgb_atf, renderer->sgbAttributeFiles, sizeof(view->sgb_atf));
	}
	if (renderer->sgbAttributes) {
		memcpy(view->sgb_attr, renderer->sgbAttributes, sizeof(view->sgb_attr));
	}

	view->sgb_write_calls = oracle->sgb_write_calls;
	memcpy(view->sgb_write_packet, oracle->sgb_write_packet, sizeof(view->sgb_write_packet));
}

void oracle_layout(struct OracleLayout* layout) {
	memset(layout, 0, sizeof(*layout));
	layout->size = sizeof(struct GBSerializedState);
	layout->version_magic = offsetof(struct GBSerializedState, versionMagic);
	layout->rom_crc32 = offsetof(struct GBSerializedState, romCrc32);
	layout->model = offsetof(struct GBSerializedState, model);
	layout->master_cycles = offsetof(struct GBSerializedState, masterCycles);
	layout->title = offsetof(struct GBSerializedState, title);
	layout->cpu_a = offsetof(struct GBSerializedState, cpu.a);
	layout->cpu_sp = offsetof(struct GBSerializedState, cpu.sp);
	layout->cpu_pc = offsetof(struct GBSerializedState, cpu.pc);
	layout->cpu_cycles = offsetof(struct GBSerializedState, cpu.cycles);
	layout->cpu_next_event = offsetof(struct GBSerializedState, cpu.nextEvent);
	layout->cpu_index = offsetof(struct GBSerializedState, cpu.index);
	layout->cpu_bus = offsetof(struct GBSerializedState, cpu.bus);
	layout->cpu_execution_state = offsetof(struct GBSerializedState, cpu.executionState);
	layout->cpu_ei_pending = offsetof(struct GBSerializedState, cpu.eiPending);
	layout->cpu_flags = offsetof(struct GBSerializedState, cpu.flags);
	layout->audio = offsetof(struct GBSerializedState, audio);
	layout->video = offsetof(struct GBSerializedState, video);
	layout->video_x = offsetof(struct GBSerializedState, video.x);
	layout->video_ly = offsetof(struct GBSerializedState, video.ly);
	layout->video_flags = offsetof(struct GBSerializedState, video.flags);
	layout->video_bcp_index = offsetof(struct GBSerializedState, video.bcpIndex);
	layout->video_ocp_index = offsetof(struct GBSerializedState, video.ocpIndex);
	layout->timer = offsetof(struct GBSerializedState, timer);
	layout->memory = offsetof(struct GBSerializedState, memory);
	layout->memory_dma_dest = offsetof(struct GBSerializedState, memory.dmaDest);
	layout->memory_dma_remaining = offsetof(struct GBSerializedState, memory.dmaRemaining);
	layout->global_cycles = offsetof(struct GBSerializedState, globalCycles);
	layout->cart_bus_pc = offsetof(struct GBSerializedState, cartBusPc);
	layout->reserved = offsetof(struct GBSerializedState, reserved);
	layout->audio2 = offsetof(struct GBSerializedState, audio2);
	layout->oam = offsetof(struct GBSerializedState, oam);
	layout->io = offsetof(struct GBSerializedState, io);
	layout->hram = offsetof(struct GBSerializedState, hram);
	layout->ie = offsetof(struct GBSerializedState, ie);
	layout->vram = offsetof(struct GBSerializedState, vram);
	layout->wram = offsetof(struct GBSerializedState, wram);
	layout->reserved2 = offsetof(struct GBSerializedState, reserved2);
	layout->mbc_registers = offsetof(struct GBSerializedState, huc3Registers);
	layout->sgb = offsetof(struct GBSerializedState, sgb);
	layout->sgb_attributes = offsetof(struct GBSerializedState, sgb.attributes);
	layout->sgb_command = offsetof(struct GBSerializedState, sgb.command);
	layout->sgb_bits = offsetof(struct GBSerializedState, sgb.bits);
	layout->sgb_flags = offsetof(struct GBSerializedState, sgb.flags);
	layout->sgb_in_progress_packet = offsetof(struct GBSerializedState, sgb.inProgressPacket);
	layout->sgb_packet = offsetof(struct GBSerializedState, sgb.packet);
	layout->sgb_char_ram = offsetof(struct GBSerializedState, sgb.charRam);
	layout->sgb_map_ram = offsetof(struct GBSerializedState, sgb.mapRam);
	layout->sgb_pal_ram = offsetof(struct GBSerializedState, sgb.palRam);
	layout->sgb_atf_ram = offsetof(struct GBSerializedState, sgb.atfRam);
}
