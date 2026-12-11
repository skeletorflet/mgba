/* Differential-test oracle for the GB memory port.
 *
 * `src/gb/memory.c` is compiled unmodified and linked against this file. The oracle provides:
 *
 *  - a zeroed `struct GB` plus an `SM83Core`, wired the way GBCreate wires them, with the real
 *    mTiming scheduler from src/core/timing.c;
 *  - flat ROM, boot ROM, SRAM, VRAM and OAM buffers, and a logging renderer;
 *  - a deterministic `GBIORead`/`GBIOWrite` pair covering the subset of io.c the bus observes
 *    (IE, IF, DMA, HDMA5, SVBK; every other register is stored verbatim);
 *  - logging `mbcRead`/`mbcWrite` hooks and the `GBMBC*` symbols memory.c references;
 *  - `anonymousMemoryMap`/`mappedMemoryFree`, `mLog`, `GBUpdateIRQs`.
 *
 * `struct Oracle` embeds `struct GB` so `cpu->master`, which memory.c casts straight back to
 * `struct GB*`, also reaches the surrounding oracle state.
 */

#include <mgba/core/log.h>
#include <mgba/core/timing.h>
#include <mgba/gb/interface.h>
#include <mgba/internal/gb/gb.h>
#include <mgba/internal/gb/io.h>
#include <mgba/internal/gb/mbc.h>
#include <mgba/internal/gb/memory.h>
#include <mgba/internal/gb/video.h>
#include <mgba/internal/sm83/sm83.h>

#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_ROM_SIZE 0x800000
#define ORACLE_BOOT_SIZE 0x4000
#define ORACLE_VRAM_SIZE 0x4000
#define ORACLE_SRAM_SIZE 0x20000

struct Oracle {
	struct GB gb;
	struct SM83Core cpu;
	struct GBVideoRenderer renderer;

	int32_t relativeCycles;
	int32_t nextEvent;

	uint8_t* rom;
	uint8_t* boot;
	uint8_t* vram;
	uint8_t* sram;
	uint8_t blocked[1];

	uint32_t mbcWriteCount;
	uint32_t mbcReadCount;
	uint16_t lastMbcWriteAddr;
	uint8_t lastMbcWriteValue;
	uint16_t lastMbcReadAddr;

	uint32_t vramWriteCount;
	uint32_t oamWriteCount;
	uint16_t lastVramWrite;
	uint16_t lastOamWrite;

	uint32_t makeWritableCount;
	uint32_t irqUpdates;
};

#define ORACLE_OF_GB(gb) ((struct Oracle*) (gb))

static struct Oracle* OracleOfRenderer(struct GBVideoRenderer* renderer) {
	return (struct Oracle*) ((uintptr_t) renderer - offsetof(struct Oracle, renderer));
}

/* ---- logging / allocator / IRQ ---- */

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

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size);
}

void mappedMemoryFree(void* memory, size_t size) {
	(void) size;
	free(memory);
}

void GBUpdateIRQs(struct GB* gb) {
	++ORACLE_OF_GB(gb)->irqUpdates;
}

/* ---- renderer ---- */

static void OracleWriteVRAM(struct GBVideoRenderer* renderer, uint16_t address) {
	struct Oracle* oracle = OracleOfRenderer(renderer);
	++oracle->vramWriteCount;
	oracle->lastVramWrite = address;
}

static void OracleWriteOAM(struct GBVideoRenderer* renderer, uint16_t oam) {
	struct Oracle* oracle = OracleOfRenderer(renderer);
	++oracle->oamWriteCount;
	oracle->lastOamWrite = oam;
}

/* ---- deterministic MBC hooks ---- */

static uint8_t OracleMBCRead(struct GBMemory* memory, uint16_t address) {
	struct GB* gb = (struct GB*) ((uintptr_t) memory - offsetof(struct GB, memory));
	struct Oracle* oracle = ORACLE_OF_GB(gb);
	++oracle->mbcReadCount;
	oracle->lastMbcReadAddr = address;
	return (uint8_t) ((address >> 8) ^ 0xA5);
}

static void OracleMBCWrite(struct GB* gb, uint16_t address, uint8_t value) {
	struct Oracle* oracle = ORACLE_OF_GB(gb);
	++oracle->mbcWriteCount;
	oracle->lastMbcWriteAddr = address;
	oracle->lastMbcWriteValue = value;
}

void GBMBCReset(struct GB* gb) {
	struct GBMemory* memory = &gb->memory;
	memory->currentBank0 = 0;
	memory->romBank = memory->rom ? &memory->rom[GB_SIZE_CART_BANK0] : memory->rom;
	memory->cartBus = 0xFF;
	memory->cartBusPc = 0;
	memory->cartBusDecay = 1;
	memory->currentBank = 1;
	memory->sramCurrentBank = 0;
	memory->sramAccess = false;
	memory->rtcAccess = false;
	memory->activeRtcReg = 0;
	memory->rtcLatched = false;
	memory->rtcLastLatch = 0;
	memory->mbcReadBank0 = false;
	memory->mbcReadBank1 = false;
	memory->mbcReadHigh = false;
	memory->mbcWriteHigh = false;
	memset(memory->rtcRegs, 0, sizeof(memory->rtcRegs));
	memory->sramBank = memory->sram;
	memory->mbcRead = NULL;
	memory->mbcWrite = OracleMBCWrite;
}

void GBMBCSwitchBank(struct GB* gb, int bank) {
	size_t start = (size_t) bank * GB_SIZE_CART_BANK0;
	if (!gb->memory.rom || start + GB_SIZE_CART_BANK0 > gb->memory.romSize) {
		return;
	}
	gb->memory.romBank = &gb->memory.rom[start];
	gb->memory.currentBank = bank;
}

void GBMBCSwitchBank0(struct GB* gb, int bank) {
	size_t start = (size_t) bank * GB_SIZE_CART_BANK0;
	if (!gb->memory.rom || start + GB_SIZE_CART_BANK0 > gb->memory.romSize) {
		return;
	}
	gb->memory.romBase = &gb->memory.rom[start];
	gb->memory.currentBank0 = bank;
}

void GBMBCSwitchHalfBank(struct GB* gb, int half, int bank) {
	size_t start = (size_t) bank * GB_SIZE_CART_HALFBANK;
	if (!gb->memory.rom || start + GB_SIZE_CART_HALFBANK > gb->memory.romSize) {
		return;
	}
	if (half) {
		gb->memory.romBank1 = &gb->memory.rom[start];
		gb->memory.currentBank1 = bank;
	} else {
		gb->memory.romBank = &gb->memory.rom[start];
		gb->memory.currentBank = bank;
	}
}

void GBMBCSwitchSramBank(struct GB* gb, int bank) {
	gb->memory.sramCurrentBank = bank;
	gb->memory.sramBank = gb->memory.sram ? &gb->memory.sram[(size_t) bank * GB_SIZE_EXTERNAL_RAM] : NULL;
}

void GBMBCSwitchSramHalfBank(struct GB* gb, int half, int bank) {
	if (half) {
		gb->memory.currentSramBank1 = bank;
		gb->memory.sramBank1 = gb->memory.sram ? &gb->memory.sram[(size_t) bank * GB_SIZE_CART_HALFBANK] : NULL;
	} else {
		GBMBCSwitchSramBank(gb, bank);
	}
}

/* ---- deterministic I/O page ---- */

void GBIOInit(struct GB* gb) {
	memset(gb->memory.io, 0, sizeof(gb->memory.io));
}

uint8_t GBIORead(struct GB* gb, unsigned address) {
	if (address == GB_REG_IE) {
		return gb->memory.ie;
	}
	if (address >= GB_SIZE_IO) {
		return 0xFF;
	}
	uint8_t value = gb->memory.io[address];
	if (address == GB_REG_IF) {
		value |= 0xE0;
	}
	return value;
}

void GBIOWrite(struct GB* gb, unsigned address, uint8_t value) {
	if (address == GB_REG_IE) {
		gb->memory.ie = value;
		GBUpdateIRQs(gb);
		return;
	}
	if (address >= GB_SIZE_IO) {
		return;
	}
	if (gb->model < GB_MODEL_CGB && address >= 0x4C) {
		return;
	}
	switch (address) {
	case GB_REG_DMA:
		GBMemoryDMA(gb, value << 8);
		break;
	case GB_REG_HDMA5:
		value = GBMemoryWriteHDMA5(gb, value);
		break;
	case GB_REG_SVBK:
		GBMemorySwitchWramBank(&gb->memory, value);
		value &= 7;
		break;
	case GB_REG_IF:
		gb->memory.io[address] = value | 0xE0;
		GBUpdateIRQs(gb);
		return;
	default:
		break;
	}
	gb->memory.io[address] = value;
}

/* ---- construction ---- */

void* oracle_memory_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->rom = calloc(ORACLE_ROM_SIZE, 1);
	oracle->boot = calloc(ORACLE_BOOT_SIZE, 1);
	oracle->vram = calloc(ORACLE_VRAM_SIZE, 1);
	oracle->sram = calloc(ORACLE_SRAM_SIZE, 1);
	if (!oracle->rom || !oracle->boot || !oracle->vram || !oracle->sram) {
		free(oracle->rom);
		free(oracle->boot);
		free(oracle->vram);
		free(oracle->sram);
		free(oracle);
		return NULL;
	}
	oracle->blocked[0] = 0xFF;

	struct GB* gb = &oracle->gb;
	struct SM83Core* cpu = &oracle->cpu;
	gb->cpu = cpu;
	gb->model = GB_MODEL_DMG;
	gb->video.renderer = &oracle->renderer;
	oracle->renderer.writeVRAM = OracleWriteVRAM;
	oracle->renderer.writeOAM = OracleWriteOAM;
	gb->video.vram = oracle->vram;
	gb->video.vramBank = oracle->vram;
	gb->video.vramCurrentBank = 0;
	cpu->master = (struct mCPUComponent*) gb;
	cpu->executionState = SM83_CORE_FETCH;
	mTimingInit(&gb->timing, &oracle->relativeCycles, &oracle->nextEvent);
	oracle->nextEvent = INT32_MAX;

	GBMemoryInit(gb);
	gb->memory.rom = oracle->rom;
	gb->memory.romBase = oracle->rom;
	gb->memory.romBank = oracle->rom;
	gb->memory.romBank1 = oracle->rom;
	gb->memory.mbcWrite = OracleMBCWrite;
	/* Installs the DMA/HDMA callbacks and priorities. */
	GBMemoryReset(gb);
	return oracle;
}

void oracle_memory_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	free(oracle->gb.memory.wram);
	free(oracle->rom);
	free(oracle->boot);
	free(oracle->vram);
	free(oracle->sram);
	free(oracle);
}

struct OracleMemSeed {
	int32_t model;
	uint32_t double_speed;
	uint16_t pc;
	int32_t t_multiplier;

	uint32_t rom_size;
	uint32_t rom_base_off;
	uint32_t rom_bank_off;
	uint32_t rom_bank1_off;
	uint32_t boot_mapped;

	uint32_t sram_size;
	int32_t sram_current_bank;
	uint8_t sram_access;
	uint8_t direct_sram_access;

	int32_t mbc_type;
	uint8_t mbc_read_bank0;
	uint8_t mbc_read_bank1;
	uint8_t mbc_read_high;
	uint8_t mbc_write_high;
	uint8_t has_mbc_read;
	uint8_t nt_new_split;
	int32_t current_bank;
	int32_t cart_bus_decay;

	int32_t video_mode;
	int32_t vram_current_bank;

	uint8_t rtc_access;
	int32_t active_rtc_reg;

	uint16_t cart_bus_pc;
	uint8_t cart_bus;
	int32_t wram_current_bank;
	uint8_t ime;
	uint8_t ie;

	uint16_t dma_source;
	uint16_t dma_dest;
	int32_t dma_remaining;
	uint16_t hdma_source;
	uint16_t hdma_dest;
	int32_t hdma_remaining;
	uint8_t is_hdma;

	int32_t active_kind;
	uint16_t active_mask;
	uint16_t active_region_end;
	uint8_t cart_load;

	int32_t dma_in;
	int32_t hdma_in;
	uint8_t dma_scheduled;
	uint8_t hdma_scheduled;
	uint32_t master_cycles;
	int32_t relative_cycles;

	uint8_t sram_dirty;
	int32_t cpu_blocked;
	int32_t access_source;
};

void oracle_memory_apply(void* handle, const struct OracleMemSeed* seed) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct SM83Core* cpu = &oracle->cpu;

	gb->model = (enum GBModel) seed->model;
	gb->doubleSpeed = seed->double_speed;
	cpu->pc = seed->pc;
	cpu->tMultiplier = seed->t_multiplier;

	gb->memory.romSize = seed->rom_size;
	gb->memory.rom = oracle->rom;
	gb->memory.romBase = seed->boot_mapped ? oracle->boot : oracle->rom + seed->rom_base_off;
	gb->memory.romBank = oracle->rom + seed->rom_bank_off;
	gb->memory.romBank1 = oracle->rom + seed->rom_bank1_off;

	gb->sramSize = seed->sram_size;
	gb->memory.sram = seed->sram_size ? oracle->sram : NULL;
	gb->memory.sramCurrentBank = seed->sram_current_bank;
	gb->memory.sramBank = gb->memory.sram ? &gb->memory.sram[(size_t) seed->sram_current_bank * GB_SIZE_EXTERNAL_RAM] : NULL;
	gb->memory.sramAccess = seed->sram_access != 0;
	gb->memory.directSramAccess = seed->direct_sram_access != 0;

	gb->memory.mbcType = (enum GBMemoryBankControllerType) seed->mbc_type;
	gb->memory.mbcRead = seed->has_mbc_read ? OracleMBCRead : NULL;
	gb->memory.mbcWrite = OracleMBCWrite;
	gb->memory.mbcReadBank0 = seed->mbc_read_bank0 != 0;
	gb->memory.mbcReadBank1 = seed->mbc_read_bank1 != 0;
	gb->memory.mbcReadHigh = seed->mbc_read_high != 0;
	gb->memory.mbcWriteHigh = seed->mbc_write_high != 0;
	gb->memory.mbcState.ntNew.splitMode = seed->nt_new_split != 0;
	gb->memory.currentBank = seed->current_bank;
	gb->memory.cartBusDecay = seed->cart_bus_decay;

	gb->video.mode = seed->video_mode;
	gb->video.vram = oracle->vram;
	gb->video.vramCurrentBank = seed->vram_current_bank;
	gb->video.vramBank = &oracle->vram[(size_t) seed->vram_current_bank * GB_SIZE_VRAM_BANK0];

	gb->memory.rtcAccess = seed->rtc_access != 0;
	gb->memory.activeRtcReg = seed->active_rtc_reg;

	gb->memory.cartBusPc = seed->cart_bus_pc;
	gb->memory.cartBus = seed->cart_bus;
	GBMemorySwitchWramBank(&gb->memory, seed->wram_current_bank);
	gb->memory.ime = seed->ime != 0;
	gb->memory.ie = seed->ie;

	gb->memory.dmaSource = seed->dma_source;
	gb->memory.dmaDest = seed->dma_dest;
	gb->memory.dmaRemaining = seed->dma_remaining;
	gb->memory.hdmaSource = seed->hdma_source;
	gb->memory.hdmaDest = seed->hdma_dest;
	gb->memory.hdmaRemaining = seed->hdma_remaining;
	gb->memory.isHdma = seed->is_hdma != 0;

	gb->sramDirty = seed->sram_dirty;
	gb->cpuBlocked = seed->cpu_blocked != 0;
	cpu->memory.accessSource = (enum mMemoryAccessSource) seed->access_source;

	/* Active region: force the cached loader through GBSetActiveRegion first. */
	bool bank0 = gb->memory.mbcReadBank0;
	bool bank1 = gb->memory.mbcReadBank1;
	if (seed->cart_load) {
		gb->memory.mbcReadBank0 = false;
		gb->memory.mbcReadBank1 = false;
		cpu->memory.setActiveRegion(cpu, 0);
	} else {
		cpu->memory.cpuLoad8 = GBLoad8;
	}
	gb->memory.mbcReadBank0 = bank0;
	gb->memory.mbcReadBank1 = bank1;
	switch (seed->active_kind) {
	case 0:
		cpu->memory.activeRegion = gb->memory.romBase;
		break;
	case 1:
		cpu->memory.activeRegion = gb->memory.romBank;
		break;
	case 2:
		cpu->memory.activeRegion = gb->memory.romBank1;
		break;
	case 3:
		cpu->memory.activeRegion = oracle->blocked;
		break;
	default:
		cpu->memory.activeRegion = NULL;
		break;
	}
	cpu->memory.activeMask = seed->active_mask;
	cpu->memory.activeRegionEnd = seed->active_region_end;

	/* Scheduler state. */
	gb->timing.masterCycles = seed->master_cycles;
	oracle->relativeCycles = seed->relative_cycles;
	oracle->nextEvent = INT32_MAX;
	gb->memory.dmaEvent.priority = 0x40;
	gb->memory.hdmaEvent.priority = 0x41;
	mTimingDeschedule(&gb->timing, &gb->memory.dmaEvent);
	mTimingDeschedule(&gb->timing, &gb->memory.hdmaEvent);
	int32_t base = (int32_t) seed->master_cycles + seed->relative_cycles;
	gb->memory.dmaEvent.when = (uint32_t) (base + seed->dma_in);
	gb->memory.hdmaEvent.when = (uint32_t) (base + seed->hdma_in);
	if (seed->dma_scheduled) {
		mTimingSchedule(&gb->timing, &gb->memory.dmaEvent, seed->dma_in);
	}
	if (seed->hdma_scheduled) {
		mTimingSchedule(&gb->timing, &gb->memory.hdmaEvent, seed->hdma_in);
	}
}

void oracle_memory_set_wram(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < GB_SIZE_WORKING_RAM ? size : GB_SIZE_WORKING_RAM;
	memcpy(oracle->gb.memory.wram, data, copy);
}

void oracle_memory_set_io(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < GB_SIZE_IO ? size : GB_SIZE_IO;
	memcpy(oracle->gb.memory.io, data, copy);
}

void oracle_memory_set_hram(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < GB_SIZE_HRAM ? size : GB_SIZE_HRAM;
	memcpy(oracle->gb.memory.hram, data, copy);
}

void oracle_memory_set_rtc(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < 5 ? size : 5;
	memcpy(oracle->gb.memory.rtcRegs, data, copy);
}

void oracle_memory_set_rom(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < ORACLE_ROM_SIZE ? size : ORACLE_ROM_SIZE;
	memcpy(oracle->rom, data, copy);
}

void oracle_memory_set_boot(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < ORACLE_BOOT_SIZE ? size : ORACLE_BOOT_SIZE;
	memcpy(oracle->boot, data, copy);
}

void oracle_memory_set_vram(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < ORACLE_VRAM_SIZE ? size : ORACLE_VRAM_SIZE;
	memcpy(oracle->vram, data, copy);
}

void oracle_memory_set_sram(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < ORACLE_SRAM_SIZE ? size : ORACLE_SRAM_SIZE;
	memcpy(oracle->sram, data, copy);
}

void oracle_memory_set_oam(void* handle, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	size_t copy = size < GB_SIZE_OAM ? size : GB_SIZE_OAM;
	memcpy(oracle->gb.video.oam.raw, data, copy);
}

/* ---- operations ---- */

uint8_t oracle_memory_load8(void* handle, uint16_t address) {
	struct Oracle* oracle = handle;
	return GBLoad8(&oracle->cpu, address);
}

void oracle_memory_store8(void* handle, uint16_t address, uint8_t value) {
	struct Oracle* oracle = handle;
	GBStore8(&oracle->cpu, address, (int8_t) value);
}

uint8_t oracle_memory_cpu_load8(void* handle, uint16_t address) {
	struct Oracle* oracle = handle;
	return oracle->cpu.memory.cpuLoad8(&oracle->cpu, address);
}

void oracle_memory_set_active_region(void* handle, uint16_t address) {
	struct Oracle* oracle = handle;
	oracle->cpu.memory.setActiveRegion(&oracle->cpu, address);
}

int32_t oracle_memory_current_segment(void* handle, uint16_t address) {
	struct Oracle* oracle = handle;
	return GBCurrentSegment(&oracle->cpu, address);
}

uint8_t oracle_memory_view8(void* handle, uint16_t address, int32_t segment) {
	struct Oracle* oracle = handle;
	return GBView8(&oracle->cpu, address, segment);
}

int32_t oracle_memory_patch8(void* handle, uint16_t address, int8_t value, int32_t segment) {
	struct Oracle* oracle = handle;
	int8_t old = 0;
	GBPatch8(&oracle->cpu, address, value, &old, segment);
	return old;
}

void oracle_memory_dma(void* handle, uint16_t base) {
	struct Oracle* oracle = handle;
	GBMemoryDMA(&oracle->gb, base);
}

uint8_t oracle_memory_write_hdma5(void* handle, uint8_t value) {
	struct Oracle* oracle = handle;
	return GBMemoryWriteHDMA5(&oracle->gb, value);
}

void oracle_memory_switch_wram_bank(void* handle, int32_t bank) {
	struct Oracle* oracle = handle;
	GBMemorySwitchWramBank(&oracle->gb.memory, bank);
}

void oracle_memory_reset(void* handle) {
	struct Oracle* oracle = handle;
	GBMemoryReset(&oracle->gb);
}

int32_t oracle_memory_tick(void* handle, int32_t cycles) {
	struct Oracle* oracle = handle;
	return mTimingTick(&oracle->gb.timing, cycles);
}

int32_t oracle_memory_next_event(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingNextEvent(&oracle->gb.timing);
}

/* ---- snapshots ---- */

struct OracleMemSnapshot {
	int32_t model;
	uint32_t double_speed;
	uint16_t pc;
	int32_t t_multiplier;
	uint32_t rom_size;
	uint32_t sram_size;
	uint16_t cart_bus_pc;
	uint8_t cart_bus;
	int32_t wram_current_bank;
	int32_t current_bank;
	int32_t sram_current_bank;
	uint8_t ie;
	uint8_t ime;
	uint16_t dma_source;
	uint16_t dma_dest;
	int32_t dma_remaining;
	uint16_t hdma_source;
	uint16_t hdma_dest;
	int32_t hdma_remaining;
	uint8_t is_hdma;
	int32_t active_kind;
	uint16_t active_mask;
	uint16_t active_region_end;
	uint8_t cart_load;
	uint32_t dma_when;
	uint32_t hdma_when;
	uint8_t dma_scheduled;
	uint8_t hdma_scheduled;
	uint32_t dma_priority;
	uint32_t hdma_priority;
	uint32_t master_cycles;
	int32_t relative_cycles;
	int32_t next_event;
	int32_t sram_dirty;
	uint8_t cpu_blocked;
	int32_t access_source;
	int32_t mbc_type;
	int32_t cart_bus_decay;
	uint8_t mbc_read_bank0;
	uint8_t mbc_read_bank1;
	uint8_t mbc_read_high;
	uint8_t mbc_write_high;
	uint8_t sram_access;
	uint8_t direct_sram_access;
	uint8_t rtc_access;
	int32_t active_rtc_reg;
	uint8_t io[GB_SIZE_IO];
	uint8_t hram[GB_SIZE_HRAM];
	uint8_t rtc_regs[5];
	int32_t video_mode;
	int32_t vram_current_bank;
	uint32_t mbc_write_count;
	uint32_t mbc_read_count;
	uint32_t vram_write_count;
	uint32_t oam_write_count;
	uint32_t make_writable_count;
	uint32_t irq_updates;
	uint16_t last_mbc_write_addr;
	uint16_t last_mbc_read_addr;
	uint16_t last_vram_write;
	uint16_t last_oam_write;
	uint8_t last_mbc_write_value;
};

void oracle_memory_snapshot(void* handle, struct OracleMemSnapshot* out) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct SM83Core* cpu = &oracle->cpu;
	memset(out, 0, sizeof(*out));

	out->model = gb->model;
	out->double_speed = gb->doubleSpeed;
	out->pc = cpu->pc;
	out->t_multiplier = cpu->tMultiplier;
	out->rom_size = (uint32_t) gb->memory.romSize;
	out->sram_size = gb->sramSize;
	out->cart_bus_pc = gb->memory.cartBusPc;
	out->cart_bus = gb->memory.cartBus;
	out->wram_current_bank = gb->memory.wramCurrentBank;
	out->current_bank = gb->memory.currentBank;
	out->sram_current_bank = gb->memory.sramCurrentBank;
	out->ie = gb->memory.ie;
	out->ime = gb->memory.ime;
	out->dma_source = gb->memory.dmaSource;
	out->dma_dest = gb->memory.dmaDest;
	out->dma_remaining = gb->memory.dmaRemaining;
	out->hdma_source = gb->memory.hdmaSource;
	out->hdma_dest = gb->memory.hdmaDest;
	out->hdma_remaining = gb->memory.hdmaRemaining;
	out->is_hdma = gb->memory.isHdma;

	const uint8_t* region = cpu->memory.activeRegion;
	if (!region) {
		out->active_kind = 4;
	} else if (region == gb->memory.romBase) {
		out->active_kind = 0;
	} else if (region == gb->memory.romBank) {
		out->active_kind = 1;
	} else if (region == gb->memory.romBank1) {
		out->active_kind = 2;
	} else {
		out->active_kind = 3;
	}
	out->active_mask = cpu->memory.activeMask;
	out->active_region_end = cpu->memory.activeRegionEnd;
	out->cart_load = cpu->memory.cpuLoad8 != GBLoad8;

	out->dma_when = gb->memory.dmaEvent.when;
	out->hdma_when = gb->memory.hdmaEvent.when;
	out->dma_scheduled = mTimingIsScheduled(&gb->timing, &gb->memory.dmaEvent);
	out->hdma_scheduled = mTimingIsScheduled(&gb->timing, &gb->memory.hdmaEvent);
	out->dma_priority = gb->memory.dmaEvent.priority;
	out->hdma_priority = gb->memory.hdmaEvent.priority;
	out->master_cycles = gb->timing.masterCycles;
	out->relative_cycles = *gb->timing.relativeCycles;
	out->next_event = mTimingNextEvent(&gb->timing);

	out->sram_dirty = gb->sramDirty;
	out->cpu_blocked = gb->cpuBlocked;
	out->access_source = cpu->memory.accessSource;
	out->mbc_type = gb->memory.mbcType;
	out->cart_bus_decay = gb->memory.cartBusDecay;
	out->mbc_read_bank0 = gb->memory.mbcReadBank0;
	out->mbc_read_bank1 = gb->memory.mbcReadBank1;
	out->mbc_read_high = gb->memory.mbcReadHigh;
	out->mbc_write_high = gb->memory.mbcWriteHigh;
	out->sram_access = gb->memory.sramAccess;
	out->direct_sram_access = gb->memory.directSramAccess;
	out->rtc_access = gb->memory.rtcAccess;
	out->active_rtc_reg = gb->memory.activeRtcReg;
	memcpy(out->io, gb->memory.io, GB_SIZE_IO);
	memcpy(out->hram, gb->memory.hram, GB_SIZE_HRAM);
	memcpy(out->rtc_regs, gb->memory.rtcRegs, sizeof(out->rtc_regs));

	out->video_mode = gb->video.mode;
	out->vram_current_bank = gb->video.vramCurrentBank;

	out->mbc_write_count = oracle->mbcWriteCount;
	out->mbc_read_count = oracle->mbcReadCount;
	out->vram_write_count = oracle->vramWriteCount;
	out->oam_write_count = oracle->oamWriteCount;
	out->make_writable_count = oracle->makeWritableCount;
	out->irq_updates = oracle->irqUpdates;
	out->last_mbc_write_addr = oracle->lastMbcWriteAddr;
	out->last_mbc_read_addr = oracle->lastMbcReadAddr;
	out->last_vram_write = oracle->lastVramWrite;
	out->last_oam_write = oracle->lastOamWrite;
	out->last_mbc_write_value = oracle->lastMbcWriteValue;
}

const uint8_t* oracle_memory_wram(void* handle) {
	return ((struct Oracle*) handle)->gb.memory.wram;
}

const uint8_t* oracle_memory_vram(void* handle) {
	return ((struct Oracle*) handle)->gb.video.vram;
}

const uint8_t* oracle_memory_oam(void* handle) {
	return ((struct Oracle*) handle)->gb.video.oam.raw;
}

const uint8_t* oracle_memory_sram(void* handle) {
	return ((struct Oracle*) handle)->gb.memory.sram;
}

const uint8_t* oracle_memory_rom(void* handle) {
	return ((struct Oracle*) handle)->rom;
}

const uint8_t* oracle_memory_boot(void* handle) {
	return ((struct Oracle*) handle)->boot;
}

void oracle_memory_reset_logs(void* handle) {
	struct Oracle* oracle = handle;
	oracle->mbcWriteCount = 0;
	oracle->mbcReadCount = 0;
	oracle->vramWriteCount = 0;
	oracle->oamWriteCount = 0;
	oracle->makeWritableCount = 0;
	oracle->irqUpdates = 0;
	oracle->lastMbcWriteAddr = 0;
	oracle->lastMbcWriteValue = 0;
	oracle->lastMbcReadAddr = 0;
	oracle->lastVramWrite = 0;
	oracle->lastOamWrite = 0;
}
