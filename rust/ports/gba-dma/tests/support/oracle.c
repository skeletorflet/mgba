/* Test oracle for the GBA DMA port.
 *
 * Compiles the unmodified src/gba/dma.c and supplies the emulator core pieces it talks to:
 * memory map callbacks backed by flat region buffers, a minimal timing scheduler, IRQ raising
 * and EEPROM hooks. Each piece is deterministic so the Rust port can mirror it exactly. */

#include <mgba/core/cpu.h>
#include <mgba/core/timing.h>
#include <mgba/internal/arm/arm.h>
#include <mgba/internal/arm/macros.h>
#include <mgba/internal/gba/dma.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/serialize.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_EWRAM_SIZE 0x40000
#define ORACLE_IWRAM_SIZE 0x08000
#define ORACLE_IO_SIZE 0x00400
#define ORACLE_PRAM_SIZE 0x00400
#define ORACLE_VRAM_SIZE 0x18000
#define ORACLE_OAM_SIZE 0x00400
#define ORACLE_SRAM_SIZE 0x20000
#define ORACLE_BIOS_SIZE 0x04000
#define ORACLE_ROM_SIZE 0x200000

#define ORACLE_EWRAM_OFF 0x00000
#define ORACLE_IWRAM_OFF 0x40000
#define ORACLE_IO_OFF 0x48000
#define ORACLE_PRAM_OFF 0x48400
#define ORACLE_VRAM_OFF 0x48800
#define ORACLE_OAM_OFF 0x60800
#define ORACLE_SRAM_OFF 0x60C00
#define ORACLE_WRITABLE_SIZE 0x80C00
#define ORACLE_BIOS_OFF 0x80C00
#define ORACLE_ROM_OFF 0x84C00
#define ORACLE_IMAGE_SIZE 0x284C00

#define ORACLE_EEPROM_MAX 64

struct OracleDmaState {
	uint16_t reg[4];
	uint32_t source[4];
	uint32_t dest[4];
	int32_t count[4];
	uint32_t nextSource[4];
	uint32_t nextDest[4];
	int32_t nextCount[4];
	uint32_t when[4];
	int32_t cycles[4];
	uint32_t latch[4];
	int32_t sourceOffset[4];
	int32_t destOffset[4];
	int32_t activeDMA;
	uint32_t bus;
	uint32_t dmaPC;
	int32_t cpuBlocked;
	int32_t performingDMA;
	uint32_t irqCounts[16];
	uint32_t irqTotal;
	uint32_t irqCyclesLate;
	uint32_t eepromWriteCount;
	uint32_t eepromWrites[ORACLE_EEPROM_MAX];
	uint32_t eepromWriteSizes[ORACLE_EEPROM_MAX];
	int32_t savedataType;
	uint32_t eventPriority;
	int32_t scheduled;
	int32_t scheduledWhen;
	int32_t scheduledDelay;
	int32_t time;
	uint32_t dmaAccessCount;
	uint32_t eventsFired;
};

struct OracleDmaSave {
	uint32_t nextSource[4];
	uint32_t nextDest[4];
	int32_t nextCount[4];
	uint32_t when[4];
	uint16_t count[4];
	uint32_t transferRegister;
	uint32_t latches[3];
	uint32_t blockPC;
};

struct Oracle {
	struct GBA gba;
	struct ARMCore cpu;
	int32_t relativeCycles;

	uint8_t ewram[ORACLE_EWRAM_SIZE];
	uint8_t iwram[ORACLE_IWRAM_SIZE];
	uint8_t pram[ORACLE_PRAM_SIZE];
	uint8_t vram[ORACLE_VRAM_SIZE];
	uint8_t oam[ORACLE_OAM_SIZE];
	uint8_t sram[ORACLE_SRAM_SIZE];
	uint8_t bios[ORACLE_BIOS_SIZE];
	uint8_t rom[ORACLE_ROM_SIZE];

	uint32_t irqCounts[16];
	uint32_t irqTotal;
	uint32_t irqCyclesLate;
	uint32_t eepromWrites[ORACLE_EEPROM_MAX];
	uint32_t eepromWriteSizes[ORACLE_EEPROM_MAX];
	uint32_t eepromWriteCount;
	uint32_t dmaAccessCount;
	uint32_t eventsFired;

	struct GBASerializedState* state;
};

/* ------------------------------------------------------------------------- */
/* Logging stubs: dma.c only logs.                                            */

int _mLOG_CAT_GBA_MEM;
const uint32_t GBASavestateMagic = 0x01000000;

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
/* Timing: a single event is either scheduled or not.                         */

void mTimingSchedule(struct mTiming* timing, struct mTimingEvent* event, int32_t when) {
	event->when = timing->masterCycles + (uint32_t) *timing->relativeCycles + (uint32_t) when;
	event->next = (struct mTimingEvent*) 1;
}

void mTimingDeschedule(struct mTiming* timing, struct mTimingEvent* event) {
	UNUSED(timing);
	event->next = NULL;
}

int32_t mTimingCurrentTime(const struct mTiming* timing) {
	return (int32_t) (timing->masterCycles + (uint32_t) *timing->relativeCycles);
}

static void oracleAdvance(struct Oracle* oracle, int32_t cycles) {
	oracle->gba.timing.masterCycles += (uint32_t) cycles;
}

/* ------------------------------------------------------------------------- */
/* IRQ.                                                                       */

void GBARaiseIRQ(struct GBA* gba, enum GBAIRQ irq, uint32_t cyclesLate) {
	struct Oracle* oracle = (struct Oracle*) gba;
	gba->memory.io[GBA_REG(IF)] |= (uint16_t) (1 << irq);
	++oracle->irqCounts[irq];
	++oracle->irqTotal;
	oracle->irqCyclesLate += cyclesLate;
}

/* ------------------------------------------------------------------------- */
/* Savedata stubs: deterministic EEPROM behavior.                             */

uint16_t GBASavedataReadEEPROM(struct GBASavedata* savedata) {
	uint16_t value = (uint16_t) (0x5A00u + (savedata->readAddress & 0xFF));
	++savedata->readAddress;
	return value;
}

void GBASavedataInitEEPROM(struct GBASavedata* savedata) {
	savedata->type = GBA_SAVEDATA_EEPROM;
}

void GBASavedataWriteEEPROM(struct GBASavedata* savedata, uint16_t value, uint32_t writeSize) {
	struct Oracle* oracle = (struct Oracle*) savedata->p;
	if (oracle->eepromWriteCount < ORACLE_EEPROM_MAX) {
		oracle->eepromWriteSizes[oracle->eepromWriteCount] = writeSize;
		oracle->eepromWrites[oracle->eepromWriteCount] = value;
	}
	++oracle->eepromWriteCount;
}

/* ------------------------------------------------------------------------- */
/* Memory map callbacks.                                                      */

static struct Oracle* oracleFromCpu(struct ARMCore* cpu) {
	return (struct Oracle*) cpu->master;
}

static uint8_t* oracleRegion(struct Oracle* oracle, uint32_t address, uint32_t* mask) {
	switch (address >> 24) {
	case 0x00:
	case 0x01:
		*mask = ORACLE_BIOS_SIZE - 1;
		return oracle->bios;
	case 0x02:
		*mask = ORACLE_EWRAM_SIZE - 1;
		return oracle->ewram;
	case 0x03:
		*mask = ORACLE_IWRAM_SIZE - 1;
		return oracle->iwram;
	case 0x04:
		*mask = ORACLE_IO_SIZE - 1;
		return (uint8_t*) oracle->gba.memory.io;
	case 0x05:
		*mask = ORACLE_PRAM_SIZE - 1;
		return oracle->pram;
	case 0x06:
		*mask = ORACLE_VRAM_SIZE - 1;
		return oracle->vram;
	case 0x07:
		*mask = ORACLE_OAM_SIZE - 1;
		return oracle->oam;
	case 0x08:
	case 0x09:
	case 0x0A:
	case 0x0B:
	case 0x0C:
	case 0x0D:
		*mask = ORACLE_ROM_SIZE - 1;
		return oracle->rom;
	case 0x0E:
	case 0x0F:
		*mask = ORACLE_SRAM_SIZE - 1;
		return oracle->sram;
	default:
		*mask = 0;
		return NULL;
	}
}

static void oracleNoteAccess(struct ARMCore* cpu) {
	if (cpu->memory.accessSource == mACCESS_DMA) {
		++((struct Oracle*) cpu->master)->dmaAccessCount;
	}
}

static uint32_t oracleLoad16(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	UNUSED(cycleCounter);
	struct Oracle* oracle = oracleFromCpu(cpu);
	oracleNoteAccess(cpu);
	uint32_t mask;
	uint8_t* region = oracleRegion(oracle, address, &mask);
	if (!region) {
		return oracle->gba.bus;
	}
	uint16_t value;
	memcpy(&value, &region[(address & mask) & ~(uint32_t) (sizeof(value) - 1)], sizeof(value));
	return value;
}

static uint32_t oracleLoad32(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	UNUSED(cycleCounter);
	struct Oracle* oracle = oracleFromCpu(cpu);
	oracleNoteAccess(cpu);
	uint32_t mask;
	uint8_t* region = oracleRegion(oracle, address, &mask);
	if (!region) {
		return oracle->gba.bus;
	}
	uint32_t value;
	memcpy(&value, &region[(address & mask) & ~(uint32_t) (sizeof(value) - 1)], sizeof(value));
	return value;
}

static void oracleStore16(struct ARMCore* cpu, uint32_t address, int16_t value,
                          int* cycleCounter) {
	UNUSED(cycleCounter);
	struct Oracle* oracle = oracleFromCpu(cpu);
	oracleNoteAccess(cpu);
	uint32_t regionIndex = address >> 24;
	if (regionIndex == 0x00 || regionIndex == 0x01) {
		return;
	}
	if (regionIndex >= 0x08 && regionIndex <= 0x0D) {
		return;
	}
	uint32_t mask;
	uint8_t* region = oracleRegion(oracle, address, &mask);
	if (!region) {
		return;
	}
	uint16_t narrowed = (uint16_t) value;
	memcpy(&region[(address & mask) & ~(uint32_t) (sizeof(narrowed) - 1)], &narrowed, sizeof(narrowed));
}

static void oracleStore32(struct ARMCore* cpu, uint32_t address, int32_t value,
                          int* cycleCounter) {
	UNUSED(cycleCounter);
	struct Oracle* oracle = oracleFromCpu(cpu);
	oracleNoteAccess(cpu);
	uint32_t regionIndex = address >> 24;
	if (regionIndex == 0x00 || regionIndex == 0x01) {
		return;
	}
	if (regionIndex >= 0x08 && regionIndex <= 0x0D) {
		return;
	}
	uint32_t mask;
	uint8_t* region = oracleRegion(oracle, address, &mask);
	if (!region) {
		return;
	}
	uint32_t narrowed = (uint32_t) value;
	memcpy(&region[(address & mask) & ~(uint32_t) (sizeof(narrowed) - 1)], &narrowed, sizeof(narrowed));
}

/* ------------------------------------------------------------------------- */
/* Oracle lifecycle and driving API.                                          */

void* oracle_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		abort();
	}
	oracle->gba.cpu = &oracle->cpu;
	oracle->gba.timing.relativeCycles = &oracle->relativeCycles;
	oracle->gba.memory.savedata.p = &oracle->gba;
	oracle->gba.memory.savedata.type = GBA_SAVEDATA_FORCE_NONE;
	oracle->cpu.master = (struct mCPUComponent*) &oracle->gba;
	oracle->cpu.memory.load16 = oracleLoad16;
	oracle->cpu.memory.load32 = oracleLoad32;
	oracle->cpu.memory.store16 = oracleStore16;
	oracle->cpu.memory.store32 = oracleStore32;
	oracle->cpu.memory.accessSource = mACCESS_PROGRAM;
	GBADMAInit(&oracle->gba);
	GBADMAReset(&oracle->gba);
	return oracle;
}

void oracle_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	free(oracle->state);
	free(oracle);
}

void oracle_load_image(void* handle, const uint8_t* image) {
	struct Oracle* oracle = handle;
	memcpy(oracle->ewram, &image[ORACLE_EWRAM_OFF], ORACLE_EWRAM_SIZE);
	memcpy(oracle->iwram, &image[ORACLE_IWRAM_OFF], ORACLE_IWRAM_SIZE);
	memcpy(oracle->gba.memory.io, &image[ORACLE_IO_OFF], ORACLE_IO_SIZE);
	memcpy(oracle->pram, &image[ORACLE_PRAM_OFF], ORACLE_PRAM_SIZE);
	memcpy(oracle->vram, &image[ORACLE_VRAM_OFF], ORACLE_VRAM_SIZE);
	memcpy(oracle->oam, &image[ORACLE_OAM_OFF], ORACLE_OAM_SIZE);
	memcpy(oracle->sram, &image[ORACLE_SRAM_OFF], ORACLE_SRAM_SIZE);
	memcpy(oracle->bios, &image[ORACLE_BIOS_OFF], ORACLE_BIOS_SIZE);
	memcpy(oracle->rom, &image[ORACLE_ROM_OFF], ORACLE_ROM_SIZE);
}

void oracle_load_writable(void* handle, const uint8_t* image) {
	struct Oracle* oracle = handle;
	memcpy(oracle->ewram, &image[ORACLE_EWRAM_OFF], ORACLE_EWRAM_SIZE);
	memcpy(oracle->iwram, &image[ORACLE_IWRAM_OFF], ORACLE_IWRAM_SIZE);
	memcpy(oracle->gba.memory.io, &image[ORACLE_IO_OFF], ORACLE_IO_SIZE);
	memcpy(oracle->pram, &image[ORACLE_PRAM_OFF], ORACLE_PRAM_SIZE);
	memcpy(oracle->vram, &image[ORACLE_VRAM_OFF], ORACLE_VRAM_SIZE);
	memcpy(oracle->oam, &image[ORACLE_OAM_OFF], ORACLE_OAM_SIZE);
	memcpy(oracle->sram, &image[ORACLE_SRAM_OFF], ORACLE_SRAM_SIZE);
}

void oracle_reset(void* handle, const uint8_t* image, int32_t savedataType, uint16_t vcount,
                  uint32_t pc) {
	struct Oracle* oracle = handle;
	struct GBA* gba = &oracle->gba;
	GBADMAReset(gba);
	gba->memory.dmaEvent.next = NULL;
	gba->memory.dmaEvent.when = 0;
	gba->bus = 0;
	gba->performingDMA = 0;
	gba->cpuBlocked = false;
	gba->dmaPC = 0;
	gba->timing.masterCycles = 0;
	oracle->relativeCycles = 0;
	gba->video.vcount = vcount;
	oracle->cpu.gprs[ARM_PC] = (int32_t) pc;
	oracle->cpu.memory.accessSource = mACCESS_PROGRAM;
	gba->memory.savedata.type = (enum GBASavedataType) savedataType;
	gba->memory.savedata.readAddress = 0;
	gba->memory.savedata.writeAddress = 0;
	memset(oracle->irqCounts, 0, sizeof(oracle->irqCounts));
	oracle->irqTotal = 0;
	oracle->irqCyclesLate = 0;
	memset(oracle->eepromWrites, 0, sizeof(oracle->eepromWrites));
	memset(oracle->eepromWriteSizes, 0, sizeof(oracle->eepromWriteSizes));
	oracle->eepromWriteCount = 0;
	oracle->dmaAccessCount = 0;
	oracle->eventsFired = 0;
	oracle_load_writable(handle, image);
}

void oracle_dump_writable(const void* handle, uint8_t* image) {
	const struct Oracle* oracle = handle;
	memcpy(&image[ORACLE_EWRAM_OFF], oracle->ewram, ORACLE_EWRAM_SIZE);
	memcpy(&image[ORACLE_IWRAM_OFF], oracle->iwram, ORACLE_IWRAM_SIZE);
	memcpy(&image[ORACLE_IO_OFF], oracle->gba.memory.io, ORACLE_IO_SIZE);
	memcpy(&image[ORACLE_PRAM_OFF], oracle->pram, ORACLE_PRAM_SIZE);
	memcpy(&image[ORACLE_VRAM_OFF], oracle->vram, ORACLE_VRAM_SIZE);
	memcpy(&image[ORACLE_OAM_OFF], oracle->oam, ORACLE_OAM_SIZE);
	memcpy(&image[ORACLE_SRAM_OFF], oracle->sram, ORACLE_SRAM_SIZE);
}

void oracle_set_waitstates(void* handle, const uint8_t* data) {
	struct Oracle* oracle = handle;
	memcpy(oracle->gba.memory.waitstatesSeq32, data, 256);
	memcpy(oracle->gba.memory.waitstatesSeq16, data + 256, 256);
	memcpy(oracle->gba.memory.waitstatesNonseq32, data + 512, 256);
	memcpy(oracle->gba.memory.waitstatesNonseq16, data + 768, 256);
}

void oracle_set_vcount(void* handle, uint16_t vcount) {
	((struct Oracle*) handle)->gba.video.vcount = vcount;
}

void oracle_set_pc(void* handle, uint32_t pc) {
	((struct Oracle*) handle)->cpu.gprs[ARM_PC] = (int32_t) pc;
}

void oracle_set_savedata(void* handle, int type) {
	((struct Oracle*) handle)->gba.memory.savedata.type = (enum GBASavedataType) type;
}

void oracle_advance(void* handle, int32_t cycles) {
	oracleAdvance(handle, cycles);
}

int32_t oracle_pending_delay(const void* handle) {
	const struct Oracle* oracle = handle;
	const struct mTimingEvent* event = &oracle->gba.memory.dmaEvent;
	if (!event->next) {
		return INT32_MIN;
	}
	return (int32_t) (event->when - oracle->gba.timing.masterCycles
	                  - (uint32_t) oracle->relativeCycles);
}

int32_t oracle_fire(void* handle, uint32_t cyclesLate) {
	struct Oracle* oracle = handle;
	struct mTimingEvent* event = &oracle->gba.memory.dmaEvent;
	if (!event->next) {
		return 0;
	}
	event->next = NULL;
	++oracle->eventsFired;
	event->callback(&oracle->gba.timing, event->context, cyclesLate);
	return 1;
}

void oracle_write_sad(void* handle, int dma, uint32_t address) {
	struct Oracle* oracle = handle;
	uint32_t value = GBADMAWriteSAD(&oracle->gba, dma, address);
	uint32_t index = (GBA_REG_DMA0SAD_LO + (uint32_t) dma * 12) >> 1;
	oracle->gba.memory.io[index] = (uint16_t) value;
	oracle->gba.memory.io[index + 1] = (uint16_t) (value >> 16);
}

void oracle_write_dad(void* handle, int dma, uint32_t address) {
	struct Oracle* oracle = handle;
	uint32_t value = GBADMAWriteDAD(&oracle->gba, dma, address);
	uint32_t index = (GBA_REG_DMA0DAD_LO + (uint32_t) dma * 12) >> 1;
	oracle->gba.memory.io[index] = (uint16_t) value;
	oracle->gba.memory.io[index + 1] = (uint16_t) (value >> 16);
}

void oracle_write_cnt_lo(void* handle, int dma, uint16_t value) {
	struct Oracle* oracle = handle;
	oracle->gba.memory.io[(GBA_REG_DMA0CNT_LO + (uint32_t) dma * 12) >> 1] = value;
}

void oracle_write_cnt_hi(void* handle, int dma, uint16_t value) {
	struct Oracle* oracle = handle;
	value = GBADMAWriteCNT_HI(&oracle->gba, dma, value);
	oracle->gba.memory.io[(GBA_REG_DMA0CNT_HI + (uint32_t) dma * 12) >> 1] = value;
}

void oracle_run_hblank(void* handle, int32_t cycles) {
	GBADMARunHblank(&((struct Oracle*) handle)->gba, cycles);
}

void oracle_run_vblank(void* handle, int32_t cycles) {
	GBADMARunVblank(&((struct Oracle*) handle)->gba, cycles);
}

void oracle_run_display_start(void* handle, int32_t cycles) {
	GBADMARunDisplayStart(&((struct Oracle*) handle)->gba, cycles);
}

void oracle_get_state(const void* handle, struct OracleDmaState* out) {
	const struct Oracle* oracle = handle;
	const struct GBA* gba = &oracle->gba;
	memset(out, 0, sizeof(*out));
	int i;
	for (i = 0; i < 4; ++i) {
		out->reg[i] = gba->memory.dma[i].reg;
		out->source[i] = gba->memory.dma[i].source;
		out->dest[i] = gba->memory.dma[i].dest;
		out->count[i] = gba->memory.dma[i].count;
		out->nextSource[i] = gba->memory.dma[i].nextSource;
		out->nextDest[i] = gba->memory.dma[i].nextDest;
		out->nextCount[i] = gba->memory.dma[i].nextCount;
		out->when[i] = gba->memory.dma[i].when;
		out->cycles[i] = gba->memory.dma[i].cycles;
		out->latch[i] = gba->memory.dma[i].latch;
		out->sourceOffset[i] = gba->memory.dma[i].sourceOffset;
		out->destOffset[i] = gba->memory.dma[i].destOffset;
	}
	out->activeDMA = gba->memory.activeDMA;
	out->bus = gba->bus;
	out->dmaPC = gba->dmaPC;
	out->cpuBlocked = gba->cpuBlocked;
	out->performingDMA = gba->performingDMA;
	memcpy(out->irqCounts, oracle->irqCounts, sizeof(out->irqCounts));
	out->irqTotal = oracle->irqTotal;
	out->irqCyclesLate = oracle->irqCyclesLate;
	out->eepromWriteCount = oracle->eepromWriteCount;
	memcpy(out->eepromWrites, oracle->eepromWrites, sizeof(out->eepromWrites));
	memcpy(out->eepromWriteSizes, oracle->eepromWriteSizes, sizeof(out->eepromWriteSizes));
	out->savedataType = gba->memory.savedata.type;
	out->eventPriority = gba->memory.dmaEvent.priority;
	out->scheduled = gba->memory.dmaEvent.next != NULL;
	out->scheduledWhen = out->scheduled ? (int32_t) gba->memory.dmaEvent.when : 0;
	out->scheduledDelay = out->scheduled ? oracle_pending_delay(handle) : INT32_MIN;
	out->time = mTimingCurrentTime(&gba->timing);
	out->dmaAccessCount = oracle->dmaAccessCount;
	out->eventsFired = oracle->eventsFired;
}

/* ------------------------------------------------------------------------- */
/* Savestate helpers.                                                         */

void oracle_serialize(void* handle, struct OracleDmaSave* out) {
	struct Oracle* oracle = handle;
	if (!oracle->state) {
		oracle->state = calloc(1, sizeof(*oracle->state));
		if (!oracle->state) {
			abort();
		}
	}
	memset(oracle->state, 0, sizeof(*oracle->state));
	GBADMASerialize(&oracle->gba, oracle->state);
	int i;
	for (i = 0; i < 4; ++i) {
		out->nextSource[i] = oracle->state->dma[i].nextSource;
		out->nextDest[i] = oracle->state->dma[i].nextDest;
		out->nextCount[i] = oracle->state->dma[i].nextCount;
		out->when[i] = (uint32_t) oracle->state->dma[i].when;
		out->count[i] = oracle->state->dmaCountLatch[i];
	}
	out->transferRegister = oracle->state->dmaTransferRegister;
	out->latches[0] = oracle->state->dmaLatch[0];
	out->latches[1] = oracle->state->dmaLatch[1];
	out->latches[2] = oracle->state->dmaLatch[2];
	out->blockPC = oracle->state->dmaBlockPC;
}

void oracle_deserialize(void* handle, uint32_t versionMagic, const uint16_t* io,
                        const struct OracleDmaSave* in) {
	struct Oracle* oracle = handle;
	if (!oracle->state) {
		oracle->state = calloc(1, sizeof(*oracle->state));
		if (!oracle->state) {
			abort();
		}
	}
	struct GBASerializedState* state = oracle->state;
	memset(state, 0, offsetof(struct GBASerializedState, io));
	state->versionMagic = versionMagic;
	memcpy(state->io, io, sizeof(state->io));
	memcpy(oracle->gba.memory.io, io, sizeof(oracle->gba.memory.io));
	int i;
	for (i = 0; i < 4; ++i) {
		state->dma[i].nextSource = in->nextSource[i];
		state->dma[i].nextDest = in->nextDest[i];
		state->dma[i].nextCount = in->nextCount[i];
		state->dma[i].when = (int32_t) in->when[i];
		state->dmaCountLatch[i] = in->count[i];
	}
	state->dmaTransferRegister = in->transferRegister;
	state->dmaLatch[0] = in->latches[0];
	state->dmaLatch[1] = in->latches[1];
	state->dmaLatch[2] = in->latches[2];
	state->dmaBlockPC = in->blockPC;
	GBADMADeserialize(&oracle->gba, state);
}
