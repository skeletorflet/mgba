/* Test oracle for the GBA BIOS port.
 *
 * Compiles the unmodified src/gba/bios.c and supplies the emulator core pieces it talks to:
 * the ARM register file (including banked registers and the SWI/IRQ vectors), a flat GBA memory
 * map with the real region masks and width rules, the video/audio buffers the reset routines
 * clear, and the timing counters. Every observable effect is mirrored by the Rust test host in
 * tests/support/host.rs, so the two implementations can be compared state for state. */

#include "oracle.h"

#include <mgba/core/log.h>
#include <mgba/internal/arm/arm.h>
#include <mgba/internal/arm/isa-inlines.h>
#include <mgba/internal/arm/macros.h>
#include <mgba/internal/gba/audio.h>
#include <mgba/internal/gba/bios.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/memory.h>
#include <mgba/internal/gba/video.h>
#include <mgba-util/math.h>

#include <math.h>
#include <stdarg.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_EWRAM_WORDS (ORACLE_EWRAM_SIZE / 4)
#define ORACLE_IWRAM_WORDS (ORACLE_IWRAM_SIZE / 4)
#define ORACLE_BIOS_WORDS (ORACLE_BIOS_SIZE / 4)
#define ORACLE_ROM_WORDS (ORACLE_ROM_SIZE / 4)
#define ORACLE_PALETTE_WORDS (ORACLE_PALETTE_SIZE / 2)
#define ORACLE_VRAM_WORDS (ORACLE_VRAM_SIZE / 2)

struct OracleBios {
	struct GBA gba;
	struct ARMCore cpu;
	struct GBAVideoRenderer renderer;

	uint32_t wram[ORACLE_EWRAM_WORDS];
	uint32_t iwram[ORACLE_IWRAM_WORDS];
	uint16_t vram[ORACLE_VRAM_WORDS];
	uint32_t wavedata[ORACLE_WAVEDATA_SIZE / 4];
	uint32_t bios[ORACLE_BIOS_WORDS];
	uint32_t rom[ORACLE_ROM_WORDS];

	uint32_t raiseSwiCount;
	uint32_t stopCount;
	uint32_t printFlushCount;
	uint32_t readCpsrCount;
	uint32_t videoResetCount;
	uint32_t videoRegisterCount;
	uint32_t videoRegisterAddress[ORACLE_VIDEO_REGISTER_MAX];
	uint32_t videoRegisterValue[ORACLE_VIDEO_REGISTER_MAX];
	uint32_t logCount;
	uint32_t logLevels[ORACLE_LOG_MAX];
};

static const uint32_t _deadbeef[1] = { 0xDEADBEEF };

/* ------------------------------------------------------------------------- */
/* Logging: only the level and call count are observable.                     */

int mLogGenerateCategory(const char* name, const char* id) {
	UNUSED(name);
	UNUSED(id);
	return 0;
}

#if defined(_MSC_VER)
#define ORACLE_THREAD_LOCAL __declspec(thread)
#else
#define ORACLE_THREAD_LOCAL _Thread_local
#endif

static ORACLE_THREAD_LOCAL struct OracleBios* _currentOracle;

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	UNUSED(category);
	UNUSED(format);
	if (!_currentOracle) {
		return;
	}
	if (_currentOracle->logCount < ORACLE_LOG_MAX) {
		_currentOracle->logLevels[_currentOracle->logCount] = (uint32_t) level;
	}
	++_currentOracle->logCount;
}

/* ------------------------------------------------------------------------- */
/* Renderer hooks: record reset and register writes.                          */

static struct OracleBios* _oracleFromRenderer(struct GBAVideoRenderer* renderer) {
	return (struct OracleBios*) ((uint8_t*) renderer - offsetof(struct OracleBios, renderer));
}

static void _oracleRendererReset(struct GBAVideoRenderer* renderer) {
	struct OracleBios* oracle = _oracleFromRenderer(renderer);
	++oracle->videoResetCount;
}

static uint16_t _oracleRendererWriteVideoRegister(struct GBAVideoRenderer* renderer, uint32_t address, uint16_t value) {
	struct OracleBios* oracle = _oracleFromRenderer(renderer);
	if (oracle->videoRegisterCount < ORACLE_VIDEO_REGISTER_MAX) {
		oracle->videoRegisterAddress[oracle->videoRegisterCount] = address;
		oracle->videoRegisterValue[oracle->videoRegisterCount] = value;
	}
	++oracle->videoRegisterCount;
	return value;
}

/* ------------------------------------------------------------------------- */
/* ARM core services.                                                         */

void ARMSetPrivilegeMode(struct ARMCore* cpu, enum PrivilegeMode mode) {
	if (mode == cpu->privilegeMode) {
		return;
	}

	enum RegisterBank newBank = ARMSelectBank(mode);
	enum RegisterBank oldBank = ARMSelectBank(cpu->privilegeMode);
	if (newBank != oldBank) {
		if (mode == MODE_FIQ || cpu->privilegeMode == MODE_FIQ) {
			int oldFIQBank = oldBank == BANK_FIQ;
			int newFIQBank = newBank == BANK_FIQ;
			cpu->bankedRegisters[oldFIQBank][2] = cpu->gprs[8];
			cpu->bankedRegisters[oldFIQBank][3] = cpu->gprs[9];
			cpu->bankedRegisters[oldFIQBank][4] = cpu->gprs[10];
			cpu->bankedRegisters[oldFIQBank][5] = cpu->gprs[11];
			cpu->bankedRegisters[oldFIQBank][6] = cpu->gprs[12];
			cpu->gprs[8] = cpu->bankedRegisters[newFIQBank][2];
			cpu->gprs[9] = cpu->bankedRegisters[newFIQBank][3];
			cpu->gprs[10] = cpu->bankedRegisters[newFIQBank][4];
			cpu->gprs[11] = cpu->bankedRegisters[newFIQBank][5];
			cpu->gprs[12] = cpu->bankedRegisters[newFIQBank][6];
		}
		cpu->bankedRegisters[oldBank][0] = cpu->gprs[ARM_SP];
		cpu->bankedRegisters[oldBank][1] = cpu->gprs[ARM_LR];
		cpu->gprs[ARM_SP] = cpu->bankedRegisters[newBank][0];
		cpu->gprs[ARM_LR] = cpu->bankedRegisters[newBank][1];

		cpu->bankedSPSRs[oldBank] = cpu->spsr.packed;
		cpu->spsr.packed = cpu->bankedSPSRs[newBank];
	}
	cpu->privilegeMode = mode;
}

void ARMRaiseSWI(struct ARMCore* cpu) {
	struct OracleBios* oracle = (struct OracleBios*) cpu->master;
	++oracle->raiseSwiCount;
	union PSR cpsr = cpu->cpsr;
	int instructionWidth;
	if (cpu->executionMode == MODE_THUMB) {
		instructionWidth = WORD_SIZE_THUMB;
	} else {
		instructionWidth = WORD_SIZE_ARM;
	}
	ARMSetPrivilegeMode(cpu, MODE_SUPERVISOR);
	cpu->cpsr.priv = MODE_SUPERVISOR;
	cpu->gprs[ARM_LR] = cpu->gprs[ARM_PC] - instructionWidth;
	cpu->gprs[ARM_PC] = BASE_SWI;
	_ARMSetMode(cpu, MODE_ARM);
	cpu->cycles += ARMWritePC(cpu);
	cpu->spsr = cpsr;
	cpu->cpsr.i = 1;
}

static void _oracleReadCPSR(struct ARMCore* cpu) {
	struct OracleBios* oracle = (struct OracleBios*) cpu->master;
	++oracle->readCpsrCount;
}

/* ------------------------------------------------------------------------- */
/* Memory map.                                                                */

static struct OracleBios* _oracleFromCpu(struct ARMCore* cpu) {
	return (struct OracleBios*) cpu->master;
}

static uint32_t _ror(uint32_t value, unsigned amount) {
	amount &= 31;
	if (!amount) {
		return value;
	}
	return (value >> amount) | (value << (32 - amount));
}

static void _chargeLoad(int* cycleCounter) {
	if (cycleCounter) {
		*cycleCounter += 2;
	}
}

static void _chargeStore(int* cycleCounter) {
	if (cycleCounter) {
		++*cycleCounter;
	}
}

static void _oracleSetActiveRegion(struct ARMCore* cpu, uint32_t address) {
	struct OracleBios* oracle = _oracleFromCpu(cpu);
	struct GBAMemory* memory = &oracle->gba.memory;
	int newRegion = address >> BASE_OFFSET;
	if (newRegion == memory->activeRegion) {
		if (cpu->cpsr.t) {
			cpu->memory.activeMask |= WORD_SIZE_THUMB;
		} else {
			cpu->memory.activeMask &= -WORD_SIZE_ARM;
		}
		if (newRegion < GBA_REGION_ROM0) {
			return;
		}
	}
	if (memory->activeRegion == GBA_REGION_BIOS) {
		memory->biosPrefetch = cpu->prefetch[1];
	}
	memory->activeRegion = newRegion;
	switch (newRegion) {
	case GBA_REGION_BIOS:
		cpu->memory.accessSource = mACCESS_SYSTEM;
		cpu->memory.activeRegion = memory->bios;
		cpu->memory.activeMask = GBA_SIZE_BIOS - 1;
		break;
	case GBA_REGION_EWRAM:
		cpu->memory.accessSource = mACCESS_PROGRAM;
		cpu->memory.activeRegion = memory->wram;
		cpu->memory.activeMask = GBA_SIZE_EWRAM - 1;
		break;
	case GBA_REGION_IWRAM:
		cpu->memory.accessSource = mACCESS_PROGRAM;
		cpu->memory.activeRegion = memory->iwram;
		cpu->memory.activeMask = GBA_SIZE_IWRAM - 1;
		break;
	case GBA_REGION_IO:
		cpu->memory.accessSource = mACCESS_PROGRAM;
		cpu->memory.activeRegion = (const uint32_t*) memory->io;
		cpu->memory.activeMask = sizeof(memory->io) - 1;
		break;
	case GBA_REGION_PALETTE_RAM:
		cpu->memory.accessSource = mACCESS_PROGRAM;
		cpu->memory.activeRegion = (const uint32_t*) oracle->gba.video.palette;
		cpu->memory.activeMask = GBA_SIZE_PALETTE_RAM - 1;
		break;
	case GBA_REGION_VRAM:
		cpu->memory.accessSource = mACCESS_PROGRAM;
		if (address & 0x10000) {
			cpu->memory.activeRegion = (const uint32_t*) &oracle->gba.video.vram[0x8000];
			cpu->memory.activeMask = 0x00007FFF;
		} else {
			cpu->memory.activeRegion = (const uint32_t*) oracle->gba.video.vram;
			cpu->memory.activeMask = 0x0000FFFF;
		}
		break;
	case GBA_REGION_OAM:
		cpu->memory.accessSource = mACCESS_PROGRAM;
		cpu->memory.activeRegion = (const uint32_t*) oracle->gba.video.oam.raw;
		cpu->memory.activeMask = GBA_SIZE_OAM - 1;
		break;
	case GBA_REGION_ROM0:
	case GBA_REGION_ROM0_EX:
	case GBA_REGION_ROM1:
	case GBA_REGION_ROM1_EX:
	case GBA_REGION_ROM2:
	case GBA_REGION_ROM2_EX:
		cpu->memory.accessSource = mACCESS_PROGRAM;
		cpu->memory.activeRegion = memory->rom;
		cpu->memory.activeMask = memory->romMask;
		break;
	default:
		cpu->memory.accessSource = mACCESS_UNKNOWN;
		memory->activeRegion = -1;
		cpu->memory.activeRegion = _deadbeef;
		cpu->memory.activeMask = 0;
		return;
	}
	cpu->memory.activeSeqCycles32 = memory->waitstatesSeq32[memory->activeRegion];
	cpu->memory.activeSeqCycles16 = memory->waitstatesSeq16[memory->activeRegion];
	cpu->memory.activeNonseqCycles32 = memory->waitstatesNonseq32[memory->activeRegion];
	cpu->memory.activeNonseqCycles16 = memory->waitstatesNonseq16[memory->activeRegion];
	cpu->memory.activeMask &= -(cpu->cpsr.t ? WORD_SIZE_THUMB : WORD_SIZE_ARM);
}

static uint32_t _load8(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	struct OracleBios* oracle = _oracleFromCpu(cpu);
	struct GBAMemory* memory = &oracle->gba.memory;
	uint32_t value = 0;
	switch (address >> BASE_OFFSET) {
	case GBA_REGION_BIOS:
		if (address < GBA_SIZE_BIOS) {
			if (memory->activeRegion == GBA_REGION_BIOS) {
				value = ((const uint8_t*) memory->bios)[address];
			} else {
				value = (memory->biosPrefetch >> ((address & 3) * 8)) & 0xFF;
			}
		} else {
			value = (0xDEADBEEF >> ((address & 3) * 8)) & 0xFF;
		}
		break;
	case GBA_REGION_EWRAM:
		value = ((const uint8_t*) memory->wram)[address & (GBA_SIZE_EWRAM - 1)];
		break;
	case GBA_REGION_IWRAM:
		value = ((const uint8_t*) memory->iwram)[address & (GBA_SIZE_IWRAM - 1)];
		break;
	case GBA_REGION_IO: {
		uint16_t io = memory->io[(address & (OFFSET_MASK & 0x3FE)) >> 1];
		value = (io >> ((address & 1) * 8)) & 0xFF;
		break;
	}
	case GBA_REGION_PALETTE_RAM:
		value = ((const uint8_t*) oracle->gba.video.palette)[address & (GBA_SIZE_PALETTE_RAM - 1)];
		break;
	case GBA_REGION_VRAM:
		if ((address & 0x0001FFFF) >= GBA_SIZE_VRAM) {
			value = ((const uint8_t*) oracle->gba.video.vram)[address & 0x00017FFF];
		} else {
			value = ((const uint8_t*) oracle->gba.video.vram)[address & 0x0001FFFF];
		}
		break;
	case GBA_REGION_OAM:
		value = ((const uint8_t*) oracle->gba.video.oam.raw)[address & (GBA_SIZE_OAM - 1)];
		break;
	case GBA_REGION_ROM0:
	case GBA_REGION_ROM0_EX:
	case GBA_REGION_ROM1:
	case GBA_REGION_ROM1_EX:
	case GBA_REGION_ROM2:
	case GBA_REGION_ROM2_EX:
		value = ((const uint8_t*) memory->rom)[address & (ORACLE_ROM_SIZE - 1)];
		break;
	default:
		break;
	}
	_chargeLoad(cycleCounter);
	return value;
}

static uint32_t _load16(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	struct OracleBios* oracle = _oracleFromCpu(cpu);
	struct GBAMemory* memory = &oracle->gba.memory;
	uint32_t value = 0;
	switch (address >> BASE_OFFSET) {
	case GBA_REGION_BIOS:
		if (address < GBA_SIZE_BIOS) {
			if (memory->activeRegion == GBA_REGION_BIOS) {
				LOAD_16(value, address & -2, memory->bios);
			} else {
				value = (memory->biosPrefetch >> ((address & 2) * 8)) & 0xFFFF;
			}
		} else {
			value = (0xDEADBEEF >> ((address & 2) * 8)) & 0xFFFF;
		}
		break;
	case GBA_REGION_EWRAM:
		LOAD_16(value, address & (GBA_SIZE_EWRAM - 2), memory->wram);
		break;
	case GBA_REGION_IWRAM:
		LOAD_16(value, address & (GBA_SIZE_IWRAM - 2), memory->iwram);
		break;
	case GBA_REGION_IO:
		value = memory->io[(address & (OFFSET_MASK & 0x3FE)) >> 1];
		break;
	case GBA_REGION_PALETTE_RAM:
		LOAD_16(value, address & (GBA_SIZE_PALETTE_RAM - 2), oracle->gba.video.palette);
		break;
	case GBA_REGION_VRAM:
		if ((address & 0x0001FFFF) >= GBA_SIZE_VRAM) {
			LOAD_16(value, address & 0x00017FFE, oracle->gba.video.vram);
		} else {
			LOAD_16(value, address & 0x0001FFFE, oracle->gba.video.vram);
		}
		break;
	case GBA_REGION_OAM:
		LOAD_16(value, address & (GBA_SIZE_OAM - 2), oracle->gba.video.oam.raw);
		break;
	case GBA_REGION_ROM0:
	case GBA_REGION_ROM0_EX:
	case GBA_REGION_ROM1:
	case GBA_REGION_ROM1_EX:
	case GBA_REGION_ROM2:
	case GBA_REGION_ROM2_EX:
		LOAD_16(value, address & (ORACLE_ROM_SIZE - 2), memory->rom);
		break;
	default:
		break;
	}
	_chargeLoad(cycleCounter);
	int rotate = (address & 1) << 3;
	return _ror(value, rotate);
}

static uint32_t _load32(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	struct OracleBios* oracle = _oracleFromCpu(cpu);
	struct GBAMemory* memory = &oracle->gba.memory;
	uint32_t value = 0;
	switch (address >> BASE_OFFSET) {
	case GBA_REGION_BIOS:
		if (address < GBA_SIZE_BIOS) {
			if (memory->activeRegion == GBA_REGION_BIOS) {
				LOAD_32(value, address & -4, memory->bios);
			} else {
				value = memory->biosPrefetch;
			}
		} else {
			value = 0xDEADBEEF;
		}
		break;
	case GBA_REGION_EWRAM:
		LOAD_32(value, address & (GBA_SIZE_EWRAM - 4), memory->wram);
		break;
	case GBA_REGION_IWRAM:
		LOAD_32(value, address & (GBA_SIZE_IWRAM - 4), memory->iwram);
		break;
	case GBA_REGION_IO: {
		uint32_t offset = address & OFFSET_MASK;
		value = memory->io[(offset & 0x3FE) >> 1];
		value |= (uint32_t) memory->io[((offset & 0x3FE) | 2) >> 1] << 16;
		break;
	}
	case GBA_REGION_PALETTE_RAM:
		LOAD_32(value, address & (GBA_SIZE_PALETTE_RAM - 4), oracle->gba.video.palette);
		break;
	case GBA_REGION_VRAM:
		if ((address & 0x0001FFFF) >= GBA_SIZE_VRAM) {
			LOAD_32(value, address & 0x00017FFC, oracle->gba.video.vram);
		} else {
			LOAD_32(value, address & 0x0001FFFC, oracle->gba.video.vram);
		}
		break;
	case GBA_REGION_OAM:
		LOAD_32(value, address & (GBA_SIZE_OAM - 4), oracle->gba.video.oam.raw);
		break;
	case GBA_REGION_ROM0:
	case GBA_REGION_ROM0_EX:
	case GBA_REGION_ROM1:
	case GBA_REGION_ROM1_EX:
	case GBA_REGION_ROM2:
	case GBA_REGION_ROM2_EX:
		LOAD_32(value, address & (ORACLE_ROM_SIZE - 4), memory->rom);
		break;
	default:
		break;
	}
	_chargeLoad(cycleCounter);
	int rotate = (address & 3) << 3;
	return _ror(value, rotate);
}

static void _store8(struct ARMCore* cpu, uint32_t address, int8_t value, int* cycleCounter) {
	struct OracleBios* oracle = _oracleFromCpu(cpu);
	struct GBAMemory* memory = &oracle->gba.memory;
	switch (address >> BASE_OFFSET) {
	case GBA_REGION_EWRAM:
		((int8_t*) memory->wram)[address & (GBA_SIZE_EWRAM - 1)] = value;
		break;
	case GBA_REGION_IWRAM:
		((int8_t*) memory->iwram)[address & (GBA_SIZE_IWRAM - 1)] = value;
		break;
	case GBA_REGION_IO: {
		uint32_t index = (address & (OFFSET_MASK & 0x3FE)) >> 1;
		unsigned shift = (address & 1) * 8;
		memory->io[index] = (uint16_t) ((memory->io[index] & ~(0xFF << shift)) | (((uint8_t) value) << shift));
		break;
	}
	case GBA_REGION_PALETTE_RAM: {
		uint16_t wide = (uint8_t) value | ((uint8_t) value << 8);
		STORE_16(wide, address & (GBA_SIZE_PALETTE_RAM - 2), oracle->gba.video.palette);
		break;
	}
	case GBA_REGION_VRAM: {
		uint32_t offset = address & 0x0001FFFF;
		if (offset >= 0x00010000) {
			break;
		}
		uint16_t wide = (uint8_t) value | ((uint8_t) value << 8);
		STORE_16(wide, offset & 0x0001FFFE, oracle->gba.video.vram);
		break;
	}
	default:
		break;
	}
	_chargeStore(cycleCounter);
}

static void _store16(struct ARMCore* cpu, uint32_t address, int16_t value, int* cycleCounter) {
	struct OracleBios* oracle = _oracleFromCpu(cpu);
	struct GBAMemory* memory = &oracle->gba.memory;
	switch (address >> BASE_OFFSET) {
	case GBA_REGION_EWRAM:
		STORE_16(value, address & (GBA_SIZE_EWRAM - 2), memory->wram);
		break;
	case GBA_REGION_IWRAM:
		STORE_16(value, address & (GBA_SIZE_IWRAM - 2), memory->iwram);
		break;
	case GBA_REGION_IO:
		memory->io[(address & (OFFSET_MASK & 0x3FE)) >> 1] = (uint16_t) value;
		break;
	case GBA_REGION_PALETTE_RAM:
		STORE_16(value, address & (GBA_SIZE_PALETTE_RAM - 2), oracle->gba.video.palette);
		break;
	case GBA_REGION_VRAM:
		if ((address & 0x0001FFFF) >= GBA_SIZE_VRAM) {
			STORE_16(value, address & 0x00017FFE, oracle->gba.video.vram);
		} else {
			STORE_16(value, address & 0x0001FFFE, oracle->gba.video.vram);
		}
		break;
	case GBA_REGION_OAM:
		STORE_16(value, address & (GBA_SIZE_OAM - 2), oracle->gba.video.oam.raw);
		break;
	default:
		break;
	}
	_chargeStore(cycleCounter);
}

static void _store32(struct ARMCore* cpu, uint32_t address, int32_t value, int* cycleCounter) {
	struct OracleBios* oracle = _oracleFromCpu(cpu);
	struct GBAMemory* memory = &oracle->gba.memory;
	switch (address >> BASE_OFFSET) {
	case GBA_REGION_EWRAM:
		STORE_32(value, address & (GBA_SIZE_EWRAM - 4), memory->wram);
		break;
	case GBA_REGION_IWRAM:
		STORE_32(value, address & (GBA_SIZE_IWRAM - 4), memory->iwram);
		break;
	case GBA_REGION_IO: {
		uint32_t offset = address & OFFSET_MASK;
		memory->io[(offset & 0x3FE) >> 1] = (uint16_t) value;
		memory->io[((offset & 0x3FE) | 2) >> 1] = (uint16_t) ((uint32_t) value >> 16);
		break;
	}
	case GBA_REGION_PALETTE_RAM:
		STORE_32(value, address & (GBA_SIZE_PALETTE_RAM - 4), oracle->gba.video.palette);
		break;
	case GBA_REGION_VRAM:
		if ((address & 0x0001FFFF) >= GBA_SIZE_VRAM) {
			STORE_32(value, address & 0x00017FFC, oracle->gba.video.vram);
		} else {
			STORE_32(value, address & 0x0001FFFC, oracle->gba.video.vram);
		}
		break;
	case GBA_REGION_OAM:
		STORE_32(value, address & (GBA_SIZE_OAM - 4), oracle->gba.video.oam.raw);
		break;
	default:
		break;
	}
	_chargeStore(cycleCounter);
}

uint32_t GBAStoreMultiple(struct ARMCore* cpu, uint32_t address, int mask, enum LSMDirection direction, int* cycleCounter) {
	int offset = 4;
	int popcount = 0;
	if (direction & LSM_D) {
		offset = -4;
		popcount = popcount32(mask);
		address -= (popcount << 2) - 4;
	}
	if (direction & LSM_B) {
		address += offset;
	}
	uint32_t addressMisalign = address & 0x3;
	int region = address >> BASE_OFFSET;
	if (region < GBA_REGION_SRAM) {
		address &= 0xFFFFFFFC;
	}
	int i;
	for (i = 0; i < 16; ++i) {
		if (mask & (1 << i)) {
			_store32(cpu, address, cpu->gprs[i], cycleCounter);
			address += 4;
		}
	}
	if (direction & LSM_B) {
		address -= offset;
	}
	if (direction & LSM_D) {
		address -= (popcount << 2) + 4;
	}
	return address | addressMisalign;
}

void GBAStop(struct GBA* gba) {
	struct OracleBios* oracle = (struct OracleBios*) gba;
	++oracle->stopCount;
}

void GBAPrintFlush(struct GBA* gba) {
	struct OracleBios* oracle = (struct OracleBios*) gba;
	++oracle->printFlushCount;
}

/* ------------------------------------------------------------------------- */
/* Oracle lifecycle.                                                          */

struct OracleBios* oracle_bios_new(void) {
	struct OracleBios* oracle = (struct OracleBios*) calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->gba.cpu = &oracle->cpu;
	oracle->cpu.master = &oracle->gba.d;
	oracle->gba.memory.wram = oracle->wram;
	oracle->gba.memory.iwram = oracle->iwram;
	oracle->gba.memory.bios = oracle->bios;
	oracle->gba.memory.rom = oracle->rom;
	oracle->gba.memory.romSize = ORACLE_ROM_SIZE;
	oracle->gba.memory.romMask = ORACLE_ROM_SIZE - 1;
	oracle->gba.memory.activeRegion = -1;
	oracle->gba.video.vram = oracle->vram;
	oracle->gba.video.renderer = &oracle->renderer;
	oracle->cpu.memory.load8 = _load8;
	oracle->cpu.memory.load16 = _load16;
	oracle->cpu.memory.load32 = _load32;
	oracle->cpu.memory.store8 = _store8;
	oracle->cpu.memory.store16 = _store16;
	oracle->cpu.memory.store32 = _store32;
	oracle->cpu.memory.storeMultiple = GBAStoreMultiple;
	oracle->cpu.memory.setActiveRegion = _oracleSetActiveRegion;
	oracle->cpu.memory.activeRegion = oracle->bios;
	oracle->cpu.irqh.readCPSR = _oracleReadCPSR;
	oracle->renderer.reset = _oracleRendererReset;
	oracle->renderer.writeVideoRegister = _oracleRendererWriteVideoRegister;
	oracle->renderer.palette = oracle->gba.video.palette;
	oracle->renderer.vram = oracle->gba.video.vram;
	oracle->renderer.oam = &oracle->gba.video.oam;
	return oracle;
}

void oracle_bios_free(struct OracleBios* oracle) {
	free(oracle);
	if (_currentOracle == oracle) {
		_currentOracle = NULL;
	}
}

size_t oracle_bios_state_size(void) {
	return sizeof(struct OracleBiosState);
}

size_t oracle_bios_image_size(void) {
	return ORACLE_IMAGE_SIZE;
}

void oracle_bios_set_state(struct OracleBios* oracle, const struct OracleBiosState* state) {
	memcpy(oracle->cpu.gprs, state->gprs, sizeof(oracle->cpu.gprs));
	oracle->cpu.cpsr.packed = (int32_t) state->cpsr;
	oracle->cpu.spsr.packed = (int32_t) state->spsr;
	oracle->cpu.executionMode = (enum ExecutionMode) state->executionMode;
	oracle->cpu.privilegeMode = (enum PrivilegeMode) state->privilegeMode;
	oracle->cpu.halted = state->halted;
	oracle->cpu.cycles = state->cycles;
	oracle->cpu.nextEvent = state->nextEvent;
	memcpy(oracle->cpu.bankedRegisters, state->bankedRegs, sizeof(oracle->cpu.bankedRegisters));
	memcpy(oracle->cpu.bankedSPSRs, state->bankedSpsrs, sizeof(oracle->cpu.bankedSPSRs));
	memcpy(oracle->cpu.prefetch, state->prefetch, sizeof(oracle->cpu.prefetch));
	oracle->cpu.memory.activeMask = state->activeMask;
	oracle->gba.memory.activeRegion = state->memoryActiveRegion;
	switch (state->memoryActiveRegion) {
	case GBA_REGION_BIOS:
		oracle->cpu.memory.activeRegion = oracle->gba.memory.bios;
		break;
	case GBA_REGION_EWRAM:
		oracle->cpu.memory.activeRegion = oracle->gba.memory.wram;
		break;
	case GBA_REGION_IWRAM:
		oracle->cpu.memory.activeRegion = oracle->gba.memory.iwram;
		break;
	case GBA_REGION_IO:
		oracle->cpu.memory.activeRegion = (const uint32_t*) oracle->gba.memory.io;
		break;
	case GBA_REGION_PALETTE_RAM:
		oracle->cpu.memory.activeRegion = (const uint32_t*) oracle->gba.video.palette;
		break;
	case GBA_REGION_VRAM:
		if (state->activeMask & 0x8000) {
			oracle->cpu.memory.activeRegion = (const uint32_t*) &oracle->gba.video.vram[0x8000];
		} else {
			oracle->cpu.memory.activeRegion = (const uint32_t*) oracle->gba.video.vram;
		}
		break;
	case GBA_REGION_OAM:
		oracle->cpu.memory.activeRegion = (const uint32_t*) oracle->gba.video.oam.raw;
		break;
	case GBA_REGION_ROM0:
	case GBA_REGION_ROM0_EX:
	case GBA_REGION_ROM1:
	case GBA_REGION_ROM1_EX:
	case GBA_REGION_ROM2:
	case GBA_REGION_ROM2_EX:
		oracle->cpu.memory.activeRegion = oracle->gba.memory.rom;
		break;
	default:
		oracle->cpu.memory.activeRegion = _deadbeef;
		break;
	}
	oracle->cpu.memory.accessSource = (enum mMemoryAccessSource) state->accessSource;
	oracle->cpu.memory.activeSeqCycles32 = state->activeSeqCycles32;
	oracle->cpu.memory.activeSeqCycles16 = state->activeSeqCycles16;
	oracle->cpu.memory.activeNonseqCycles32 = state->activeNonseqCycles32;
	oracle->cpu.memory.activeNonseqCycles16 = state->activeNonseqCycles16;
	oracle->gba.biosStall = state->biosStall;
	oracle->gba.memory.biosPrefetch = state->biosPrefetch;
	oracle->gba.memory.fullBios = state->fullBios;
	oracle->gba.vbaBugCompat = state->vbaBugCompat != 0;
	memcpy(oracle->gba.memory.io, state->io, sizeof(oracle->gba.memory.io));
	oracle->raiseSwiCount = 0;
	oracle->stopCount = 0;
	oracle->printFlushCount = 0;
	oracle->readCpsrCount = 0;
	oracle->videoResetCount = 0;
	oracle->videoRegisterCount = 0;
	memset(oracle->videoRegisterAddress, 0, sizeof(oracle->videoRegisterAddress));
	memset(oracle->videoRegisterValue, 0, sizeof(oracle->videoRegisterValue));
	oracle->logCount = 0;
	memset(oracle->logLevels, 0, sizeof(oracle->logLevels));
	_currentOracle = oracle;
}

void oracle_bios_get_state(struct OracleBios* oracle, struct OracleBiosState* state) {
	memcpy(state->gprs, oracle->cpu.gprs, sizeof(state->gprs));
	state->cpsr = (uint32_t) oracle->cpu.cpsr.packed;
	state->spsr = (uint32_t) oracle->cpu.spsr.packed;
	state->executionMode = oracle->cpu.executionMode;
	state->privilegeMode = oracle->cpu.privilegeMode;
	state->halted = oracle->cpu.halted;
	state->cycles = oracle->cpu.cycles;
	state->nextEvent = oracle->cpu.nextEvent;
	memcpy(state->bankedRegs, oracle->cpu.bankedRegisters, sizeof(state->bankedRegs));
	memcpy(state->bankedSpsrs, oracle->cpu.bankedSPSRs, sizeof(state->bankedSpsrs));
	memcpy(state->prefetch, oracle->cpu.prefetch, sizeof(state->prefetch));
	state->activeMask = oracle->cpu.memory.activeMask;
	state->memoryActiveRegion = oracle->gba.memory.activeRegion;
	state->accessSource = oracle->cpu.memory.accessSource;
	state->activeSeqCycles32 = oracle->cpu.memory.activeSeqCycles32;
	state->activeSeqCycles16 = oracle->cpu.memory.activeSeqCycles16;
	state->activeNonseqCycles32 = oracle->cpu.memory.activeNonseqCycles32;
	state->activeNonseqCycles16 = oracle->cpu.memory.activeNonseqCycles16;
	state->biosStall = oracle->gba.biosStall;
	state->biosPrefetch = oracle->gba.memory.biosPrefetch;
	state->fullBios = oracle->gba.memory.fullBios;
	state->vbaBugCompat = oracle->gba.vbaBugCompat;
	memcpy(state->io, oracle->gba.memory.io, sizeof(state->io));
	state->raiseSwiCount = oracle->raiseSwiCount;
	state->stopCount = oracle->stopCount;
	state->printFlushCount = oracle->printFlushCount;
	state->readCpsrCount = oracle->readCpsrCount;
	state->videoResetCount = oracle->videoResetCount;
	state->videoRegisterCount = oracle->videoRegisterCount;
	size_t i;
	for (i = 0; i < ORACLE_VIDEO_REGISTER_MAX; ++i) {
		state->videoRegisterAddress[i] = oracle->videoRegisterAddress[i];
		state->videoRegisterValue[i] = oracle->videoRegisterValue[i];
	}
	state->logCount = oracle->logCount;
	for (i = 0; i < ORACLE_LOG_MAX; ++i) {
		state->logLevels[i] = oracle->logLevels[i];
	}
}

void oracle_bios_set_image(struct OracleBios* oracle, const uint8_t* image) {
	memcpy(oracle->wram, image + ORACLE_EWRAM_OFF, ORACLE_EWRAM_SIZE);
	memcpy(oracle->iwram, image + ORACLE_IWRAM_OFF, ORACLE_IWRAM_SIZE);
	memcpy(oracle->gba.video.palette, image + ORACLE_PALETTE_OFF, ORACLE_PALETTE_SIZE);
	memcpy(oracle->vram, image + ORACLE_VRAM_OFF, ORACLE_VRAM_SIZE);
	memcpy(oracle->gba.video.oam.raw, image + ORACLE_OAM_OFF, ORACLE_OAM_SIZE);
	memcpy(oracle->gba.audio.psg.ch3.wavedata32, image + ORACLE_WAVEDATA_OFF, ORACLE_WAVEDATA_SIZE);
	memcpy(oracle->bios, image + ORACLE_BIOS_OFF, ORACLE_BIOS_SIZE);
	memcpy(oracle->rom, image + ORACLE_ROM_OFF, ORACLE_ROM_SIZE);
}

void oracle_bios_get_image(struct OracleBios* oracle, uint8_t* image) {
	memcpy(image + ORACLE_EWRAM_OFF, oracle->wram, ORACLE_EWRAM_SIZE);
	memcpy(image + ORACLE_IWRAM_OFF, oracle->iwram, ORACLE_IWRAM_SIZE);
	memcpy(image + ORACLE_PALETTE_OFF, oracle->gba.video.palette, ORACLE_PALETTE_SIZE);
	memcpy(image + ORACLE_VRAM_OFF, oracle->vram, ORACLE_VRAM_SIZE);
	memcpy(image + ORACLE_OAM_OFF, oracle->gba.video.oam.raw, ORACLE_OAM_SIZE);
	memcpy(image + ORACLE_WAVEDATA_OFF, oracle->gba.audio.psg.ch3.wavedata32, ORACLE_WAVEDATA_SIZE);
	memcpy(image + ORACLE_BIOS_OFF, oracle->bios, ORACLE_BIOS_SIZE);
	memcpy(image + ORACLE_ROM_OFF, oracle->rom, ORACLE_ROM_SIZE);
}

void oracle_bios_swi16(struct OracleBios* oracle, int immediate) {
	_currentOracle = oracle;
	GBASwi16(&oracle->cpu, immediate);
}

void oracle_bios_swi32(struct OracleBios* oracle, int immediate) {
	_currentOracle = oracle;
	GBASwi32(&oracle->cpu, immediate);
}

uint32_t oracle_bios_checksum(struct OracleBios* oracle, size_t size) {
	return GBAChecksum(oracle->bios, size);
}

int32_t oracle_float_to_i32(float value) {
	return (int32_t) value;
}

int16_t oracle_float_to_i16(float value) {
	return (int16_t) value;
}

float oracle_exp2f(float value) {
	return exp2f(value);
}

float oracle_sinf(float value) {
	return sinf(value);
}

float oracle_cosf(float value) {
	return cosf(value);
}


