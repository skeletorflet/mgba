/* Differential-test oracle for the ARM/Thumb instruction-set port. See oracle.h. */

#include "oracle.h"

#include <mgba/core/cpu.h>
#include <mgba/internal/arm/arm.h>
#include <mgba/internal/arm/isa-arm.h>
#include <mgba/internal/arm/isa-inlines.h>
#include <mgba/internal/arm/isa-thumb.h>
#include <mgba/internal/arm/macros.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct Oracle;

struct Oracle {
	struct ARMCore cpu;
	uint32_t memory[(ORACLE_MEM_SIZE + 8) / 4];
	struct OracleLogEntry log[ORACLE_LOG_MAX];
	size_t logCount;
};

static struct Oracle* OracleOf(struct ARMCore* cpu) {
	/* cpu is the first member of struct Oracle. */
	return (struct Oracle*) (void*) cpu;
}

static int32_t OracleCycles(const int32_t* cycles) {
	return cycles ? *cycles : -1;
}

static void OracleLog(struct Oracle* oracle, int32_t kind, uint32_t address, int32_t value,
                      int32_t cycles) {
	if (oracle->logCount < ORACLE_LOG_MAX) {
		struct OracleLogEntry* entry = &oracle->log[oracle->logCount++];
		entry->kind = kind;
		entry->address = address;
		entry->value = value;
		entry->cycles = cycles;
	}
}

static uint8_t* OracleBytes(struct Oracle* oracle) {
	return (uint8_t*) oracle->memory;
}

static size_t OracleOffset(uint32_t address) {
	return address & (ORACLE_MEM_SIZE - 1);
}

static uint32_t OracleRead32(struct Oracle* oracle, uint32_t address) {
	uint32_t value;
	memcpy(&value, OracleBytes(oracle) + OracleOffset(address), sizeof(value));
	return value;
}

static uint16_t OracleRead16(struct Oracle* oracle, uint32_t address) {
	uint16_t value;
	memcpy(&value, OracleBytes(oracle) + OracleOffset(address), sizeof(value));
	return value;
}

static uint8_t OracleRead8(struct Oracle* oracle, uint32_t address) {
	return OracleBytes(oracle)[OracleOffset(address)];
}

static void OracleWrite8(struct Oracle* oracle, uint32_t address, uint8_t value) {
	OracleBytes(oracle)[OracleOffset(address)] = value;
}

static void OracleWrite16(struct Oracle* oracle, uint32_t address, uint16_t value) {
	memcpy(OracleBytes(oracle) + OracleOffset(address), &value, sizeof(value));
}

static void OracleWrite32(struct Oracle* oracle, uint32_t address, uint32_t value) {
	memcpy(OracleBytes(oracle) + OracleOffset(address), &value, sizeof(value));
}

static uint32_t OracleLoad32(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	struct Oracle* oracle = OracleOf(cpu);
	uint32_t value = OracleRead32(oracle, address);
	OracleLog(oracle, ORACLE_LOG_LOAD32, address, (int32_t) value,
	          OracleCycles(cycleCounter));
	return value;
}

static uint32_t OracleLoad16(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	struct Oracle* oracle = OracleOf(cpu);
	uint32_t value = OracleRead16(oracle, address);
	OracleLog(oracle, ORACLE_LOG_LOAD16, address, (int32_t) value,
	          OracleCycles(cycleCounter));
	return value;
}

static uint32_t OracleLoad8(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	struct Oracle* oracle = OracleOf(cpu);
	uint32_t value = OracleRead8(oracle, address);
	OracleLog(oracle, ORACLE_LOG_LOAD8, address, (int32_t) value,
	          OracleCycles(cycleCounter));
	return value;
}

static void OracleStore32(struct ARMCore* cpu, uint32_t address, int32_t value,
                          int* cycleCounter) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleWrite32(oracle, address, (uint32_t) value);
	OracleLog(oracle, ORACLE_LOG_STORE32, address, value, OracleCycles(cycleCounter));
}

static void OracleStore16(struct ARMCore* cpu, uint32_t address, int16_t value,
                          int* cycleCounter) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleWrite16(oracle, address, (uint16_t) value);
	OracleLog(oracle, ORACLE_LOG_STORE16, address, value, OracleCycles(cycleCounter));
}

static void OracleStore8(struct ARMCore* cpu, uint32_t address, int8_t value,
                         int* cycleCounter) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleWrite8(oracle, address, (uint8_t) value);
	OracleLog(oracle, ORACLE_LOG_STORE8, address, value, OracleCycles(cycleCounter));
}

static uint32_t OracleLoadMultiple(struct ARMCore* cpu, uint32_t baseAddress, int mask,
                                   enum LSMDirection direction, int* cycleCounter) {
	struct Oracle* oracle = OracleOf(cpu);
	(void) direction;
	uint32_t value = 0;
	int i;
	for (i = 0; i < 16; ++i) {
		if (mask & (1 << i)) {
			value = OracleRead32(oracle, baseAddress + (uint32_t) i * 4);
		}
	}
	OracleLog(oracle, ORACLE_LOG_LOAD_MULTIPLE, baseAddress, (int32_t) mask,
	          OracleCycles(cycleCounter));
	return value;
}

static uint32_t OracleStoreMultiple(struct ARMCore* cpu, uint32_t baseAddress, int mask,
                                    enum LSMDirection direction, int* cycleCounter) {
	struct Oracle* oracle = OracleOf(cpu);
	int i;
	for (i = 0; i < 16; ++i) {
		if (mask & (1 << i)) {
			OracleWrite32(oracle, baseAddress + (uint32_t) i * 4, (uint32_t) i);
		}
	}
	OracleLog(oracle, ORACLE_LOG_STORE_MULTIPLE, baseAddress, (int32_t) mask,
	          OracleCycles(cycleCounter));
	return baseAddress + ((((uint32_t) mask) & 0xFFFFu) << 2) + (uint32_t) direction;
}

static int32_t OracleStall(struct ARMCore* cpu, int32_t wait) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_STALL, 0, wait, -1);
	return wait;
}

static void OracleSetActiveRegion(struct ARMCore* cpu, uint32_t address) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_SET_ACTIVE_REGION, address, 0, -1);
	cpu->memory.activeRegion = (const uint32_t*) (void*) oracle->memory;
}

static void OracleIrqReset(struct ARMCore* cpu) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_IRQ_RESET, 0, 0, cpu->cycles);
}

static void OracleIrqProcessEvents(struct ARMCore* cpu) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_IRQ_PROCESS_EVENTS, 0, 0, cpu->cycles);
}

static void OracleIrqReadCPSR(struct ARMCore* cpu) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_IRQ_READ_CPSR, 0, 0, cpu->cycles);
}

static void OracleIrqSwi16(struct ARMCore* cpu, int immediate) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_SWI16, 0, immediate, cpu->cycles);
}

static void OracleIrqSwi32(struct ARMCore* cpu, int immediate) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_SWI32, 0, immediate, cpu->cycles);
}

static void OracleIrqHitIllegal(struct ARMCore* cpu, uint32_t opcode) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_HIT_ILLEGAL, 0, (int32_t) opcode, cpu->cycles);
}

static void OracleIrqBkpt16(struct ARMCore* cpu, int immediate) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_BKPT16, 0, immediate, cpu->cycles);
}

static void OracleIrqBkpt32(struct ARMCore* cpu, int immediate) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_BKPT32, 0, immediate, cpu->cycles);
}

static void OracleIrqHitStub(struct ARMCore* cpu, uint32_t opcode) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_HIT_STUB, 0, (int32_t) opcode, cpu->cycles);
}

static uint32_t OracleCoprocessorAddress(int crn, int crm, int opcode1, int opcode2) {
	return ((uint32_t) crn << 16) | ((uint32_t) crm << 8) | ((uint32_t) opcode1 << 4) |
	       (uint32_t) opcode2;
}

static int32_t OracleMrc(struct ARMCore* cpu, int crn, int crm, int opcode1, int opcode2) {
	struct Oracle* oracle = OracleOf(cpu);
	uint32_t value = ((uint32_t) crn << 24) ^ ((uint32_t) crm << 16) ^
	                 ((uint32_t) opcode1 << 8) ^ (uint32_t) opcode2 ^ 0x5A5A5A5Au;
	OracleLog(oracle, ORACLE_LOG_MRC, OracleCoprocessorAddress(crn, crm, opcode1, opcode2),
	          (int32_t) value, cpu->cycles);
	return (int32_t) value;
}

static void OracleMcr(struct ARMCore* cpu, int crn, int crm, int opcode1, int opcode2,
                      int32_t value) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_MCR, OracleCoprocessorAddress(crn, crm, opcode1, opcode2),
	          value, cpu->cycles);
}

static void OracleCdp(struct ARMCore* cpu, int crn, int crm, int crd, int opcode1, int opcode2) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_CDP, OracleCoprocessorAddress(crn, crm, opcode1, opcode2),
	          crd, cpu->cycles);
}

void ARMSetPrivilegeMode(struct ARMCore* cpu, enum PrivilegeMode mode) {
	if (mode == cpu->privilegeMode) {
		// Not switching modes after all
		return;
	}

	enum RegisterBank newBank = ARMSelectBank(mode);
	enum RegisterBank oldBank = ARMSelectBank(cpu->privilegeMode);
	if (newBank != oldBank) {
		// Switch banked registers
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

static const uint16_t conditionLut[16] = {
	0xF0F0, // EQ [-Z--]
	0x0F0F, // NE [-z--]
	0xCCCC, // CS [--C-]
	0x3333, // CC [--c-]
	0xFF00, // MI [N---]
	0x00FF, // PL [n---]
	0xAAAA, // VS [---V]
	0x5555, // VC [---v]
	0x0C0C, // HI [-zC-]
	0xF3F3, // LS [-Z--] || [--c-]
	0xAA55, // GE [N--V] || [n--v]
	0x55AA, // LT [N--v] || [n--V]
	0x0A05, // GT [Nz-V] || [nz-v]
	0xF5FA, // LE [-Z--] || [Nz-v] || [nz-V]
	0xFFFF, // AL [----]
	0x0000 // NV
};

static void OracleArmStep(struct ARMCore* cpu) {
	uint32_t opcode = cpu->prefetch[0];
	cpu->prefetch[0] = cpu->prefetch[1];
	cpu->gprs[ARM_PC] += WORD_SIZE_ARM;
	LOAD_32(cpu->prefetch[1], cpu->gprs[ARM_PC] & cpu->memory.activeMask, cpu->memory.activeRegion);

	unsigned condition = opcode >> 28;
	if (condition != 0xE) {
		unsigned flags = cpu->cpsr.flags >> 4;
		int conditionMet = conditionLut[condition] & (1 << flags);
		if (!conditionMet) {
			cpu->cycles += ARM_PREFETCH_CYCLES;
			return;
		}
	}
	ARMInstruction instruction = _armTable[((opcode >> 16) & 0xFF0) | ((opcode >> 4) & 0x00F)];
	instruction(cpu, opcode);
}

static void OracleThumbStep(struct ARMCore* cpu) {
	uint32_t opcode = cpu->prefetch[0];
	cpu->prefetch[0] = cpu->prefetch[1];
	cpu->gprs[ARM_PC] += WORD_SIZE_THUMB;
	LOAD_16(cpu->prefetch[1], cpu->gprs[ARM_PC] & cpu->memory.activeMask, cpu->memory.activeRegion);
	ThumbInstruction instruction = _thumbTable[opcode >> 6];
	instruction(cpu, opcode);
}

void* oracle_new(void) {
	struct Oracle* oracle = (struct Oracle*) calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}

	struct ARMCore* cpu = &oracle->cpu;
	cpu->memory.load32 = OracleLoad32;
	cpu->memory.load16 = OracleLoad16;
	cpu->memory.load8 = OracleLoad8;
	cpu->memory.store32 = OracleStore32;
	cpu->memory.store16 = OracleStore16;
	cpu->memory.store8 = OracleStore8;
	cpu->memory.loadMultiple = OracleLoadMultiple;
	cpu->memory.storeMultiple = OracleStoreMultiple;
	cpu->memory.activeRegion = (const uint32_t*) (void*) oracle->memory;
	cpu->memory.activeMask = ORACLE_MEM_SIZE - 1;
	cpu->memory.activeSeqCycles32 = 2;
	cpu->memory.activeSeqCycles16 = 1;
	cpu->memory.activeNonseqCycles32 = 4;
	cpu->memory.activeNonseqCycles16 = 2;
	cpu->memory.stall = OracleStall;
	cpu->memory.setActiveRegion = OracleSetActiveRegion;
	cpu->memory.accessSource = mACCESS_PROGRAM;

	cpu->irqh.reset = OracleIrqReset;
	cpu->irqh.processEvents = OracleIrqProcessEvents;
	cpu->irqh.readCPSR = OracleIrqReadCPSR;
	cpu->irqh.swi16 = OracleIrqSwi16;
	cpu->irqh.swi32 = OracleIrqSwi32;
	cpu->irqh.hitIllegal = OracleIrqHitIllegal;
	cpu->irqh.bkpt16 = OracleIrqBkpt16;
	cpu->irqh.bkpt32 = OracleIrqBkpt32;
	cpu->irqh.hitStub = OracleIrqHitStub;

	int i;
	for (i = 0; i < 16; ++i) {
		cpu->cp[i].mrc = OracleMrc;
		cpu->cp[i].mcr = OracleMcr;
		cpu->cp[i].cdp = OracleCdp;
	}
	return oracle;
}

void oracle_free(void* handle) {
	free(handle);
}

void oracle_step(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	if (oracle->cpu.executionMode == MODE_THUMB) {
		OracleThumbStep(&oracle->cpu);
	} else {
		OracleArmStep(&oracle->cpu);
	}
}

void oracle_get_state(const void* handle, struct OracleState* state) {
	const struct ARMCore* cpu = &((const struct Oracle*) handle)->cpu;
	int i;
	for (i = 0; i < 16; ++i) {
		state->gprs[i] = cpu->gprs[i];
	}
	state->cpsr = cpu->cpsr.packed;
	state->spsr = cpu->spsr.packed;
	state->cycles = cpu->cycles;
	state->nextEvent = cpu->nextEvent;
	state->halted = cpu->halted;
	for (i = 0; i < 6; ++i) {
		int j;
		for (j = 0; j < 7; ++j) {
			state->bankedRegisters[i][j] = cpu->bankedRegisters[i][j];
		}
		state->bankedSPSRs[i] = cpu->bankedSPSRs[i];
	}
	state->shifterOperand = cpu->shifterOperand;
	state->shifterCarryOut = cpu->shifterCarryOut;
	state->prefetch[0] = cpu->prefetch[0];
	state->prefetch[1] = cpu->prefetch[1];
	state->executionMode = (int32_t) cpu->executionMode;
	state->privilegeMode = (int32_t) cpu->privilegeMode;
	state->activeMask = cpu->memory.activeMask;
	state->activeSeqCycles32 = cpu->memory.activeSeqCycles32;
	state->activeSeqCycles16 = cpu->memory.activeSeqCycles16;
	state->activeNonseqCycles32 = cpu->memory.activeNonseqCycles32;
	state->activeNonseqCycles16 = cpu->memory.activeNonseqCycles16;
	state->accessSource = (int32_t) cpu->memory.accessSource;
}

void oracle_set_gpr(void* handle, int index, int32_t value) {
	((struct Oracle*) handle)->cpu.gprs[index] = value;
}

void oracle_set_cpsr(void* handle, uint32_t value) {
	((struct Oracle*) handle)->cpu.cpsr.packed = (int32_t) value;
}

void oracle_set_spsr(void* handle, uint32_t value) {
	((struct Oracle*) handle)->cpu.spsr.packed = (int32_t) value;
}

void oracle_set_cycles(void* handle, int32_t value) {
	((struct Oracle*) handle)->cpu.cycles = value;
}

void oracle_set_next_event(void* handle, int32_t value) {
	((struct Oracle*) handle)->cpu.nextEvent = value;
}

void oracle_set_halted(void* handle, int32_t value) {
	((struct Oracle*) handle)->cpu.halted = value;
}

void oracle_set_banked_register(void* handle, int bank, int reg, int32_t value) {
	((struct Oracle*) handle)->cpu.bankedRegisters[bank][reg] = value;
}

void oracle_set_banked_spsr(void* handle, int bank, int32_t value) {
	((struct Oracle*) handle)->cpu.bankedSPSRs[bank] = value;
}

void oracle_set_prefetch(void* handle, uint32_t first, uint32_t second) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->cpu.prefetch[0] = first;
	oracle->cpu.prefetch[1] = second;
}

void oracle_set_execution_mode(void* handle, int32_t mode) {
	((struct Oracle*) handle)->cpu.executionMode = (enum ExecutionMode) mode;
}

void oracle_set_privilege_mode_field(void* handle, int32_t mode) {
	((struct Oracle*) handle)->cpu.privilegeMode = (enum PrivilegeMode) mode;
}

void oracle_set_waitstates(void* handle, uint32_t mask, uint32_t seq32, uint32_t seq16,
                           uint32_t nonseq32, uint32_t nonseq16) {
	struct ARMMemory* memory = &((struct Oracle*) handle)->cpu.memory;
	memory->activeMask = mask;
	memory->activeSeqCycles32 = seq32;
	memory->activeSeqCycles16 = seq16;
	memory->activeNonseqCycles32 = nonseq32;
	memory->activeNonseqCycles16 = nonseq16;
}

void oracle_set_access_source(void* handle, int32_t source) {
	((struct Oracle*) handle)->cpu.memory.accessSource = (enum mMemoryAccessSource) source;
}

void oracle_memory_write(void* handle, uint32_t address, const uint8_t* data, size_t length) {
	struct Oracle* oracle = (struct Oracle*) handle;
	size_t i;
	for (i = 0; i < length; ++i) {
		OracleWrite8(oracle, address + (uint32_t) i, data[i]);
	}
}

void oracle_memory_read(const void* handle, uint32_t address, uint8_t* data, size_t length) {
	const struct Oracle* oracle = (const struct Oracle*) handle;
	size_t i;
	for (i = 0; i < length; ++i) {
		data[i] = OracleRead8((struct Oracle*) (void*) oracle, address + (uint32_t) i);
	}
}

int oracle_memory_compare(const void* handle, const uint8_t* data, size_t length) {
	const struct Oracle* oracle = (const struct Oracle*) handle;
	return memcmp(OracleBytes((struct Oracle*) (void*) oracle), data, length) == 0;
}

void oracle_clear_log(void* handle) {
	((struct Oracle*) handle)->logCount = 0;
}

size_t oracle_log_count(const void* handle) {
	return ((const struct Oracle*) handle)->logCount;
}

void oracle_log_get(const void* handle, size_t index, struct OracleLogEntry* entry) {
	const struct Oracle* oracle = (const struct Oracle*) handle;
	if (index < oracle->logCount) {
		*entry = oracle->log[index];
	} else {
		memset(entry, 0, sizeof(*entry));
	}
}
