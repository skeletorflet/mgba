/* Test oracle for the ARM core frame port.
 *
 * Compiles the unmodified src/arm/arm.c, supplies a flat memory model, logging interrupt
 * handler and logging CPU components, and defines the two instruction tables arm.c refers to.
 * The instruction stubs let the tests drive ARMStep/ThumbStep (through ARMRun/ARMRunLoop) while
 * keeping the observable behaviour deterministic. */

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

struct OracleComponent {
	struct mCPUComponent d;
	struct Oracle* oracle;
};

struct Oracle {
	struct ARMCore cpu;
	uint32_t memory[(ORACLE_MEM_SIZE + 8) / 4];
	struct OracleLogEntry log[ORACLE_LOG_MAX];
	size_t logCount;
	struct OracleComponent master;
	struct OracleComponent components[4];
	struct mCPUComponent* componentPointers[4];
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

static void OracleStoreMultiple(struct ARMCore* cpu, uint32_t baseAddress, int mask,
                                enum LSMDirection direction, int* cycleCounter) {
	struct Oracle* oracle = OracleOf(cpu);
	(void) direction;
	int i;
	for (i = 0; i < 16; ++i) {
		if (mask & (1 << i)) {
			OracleWrite32(oracle, baseAddress + (uint32_t) i * 4, (uint32_t) i);
		}
	}
	OracleLog(oracle, ORACLE_LOG_STORE_MULTIPLE, baseAddress, (int32_t) mask,
	          OracleCycles(cycleCounter));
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

static void OracleInstruction(struct ARMCore* cpu, uint32_t opcode) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_INSTRUCTION, (uint32_t) cpu->gprs[ARM_PC], (int32_t) opcode,
	          cpu->cycles);
	cpu->cycles += 4;
}

const ARMInstruction _armTable[0x1000] = { OracleInstruction };
const ThumbInstruction _thumbTable[0x400] = { OracleInstruction };

static void OracleComponentInit(void* cpu, struct mCPUComponent* component) {
	struct OracleComponent* wrapper = (struct OracleComponent*) component;
	struct ARMCore* arm = (struct ARMCore*) cpu;
	OracleLog(wrapper->oracle, ORACLE_LOG_COMPONENT_INIT, component->id, 0, arm->cycles);
}

static void OracleComponentDeinit(struct mCPUComponent* component) {
	struct OracleComponent* wrapper = (struct OracleComponent*) component;
	OracleLog(wrapper->oracle, ORACLE_LOG_COMPONENT_DEINIT, component->id, 0, 0);
}

static void OracleComponentSetup(struct OracleComponent* component, struct Oracle* oracle,
                                 uint32_t id) {
	component->d.id = id;
	component->d.init = OracleComponentInit;
	component->d.deinit = OracleComponentDeinit;
	component->oracle = oracle;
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

	OracleComponentSetup(&oracle->master, oracle, 0x100);
	size_t i;
	for (i = 0; i < 4; ++i) {
		OracleComponentSetup(&oracle->components[i], oracle, 0x200 + (uint32_t) i);
		oracle->componentPointers[i] = &oracle->components[i].d;
	}
	ARMSetComponents(cpu, &oracle->master.d, 4, oracle->componentPointers);
	return oracle;
}

void oracle_free(void* handle) {
	free(handle);
}

void oracle_init(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMInit(&oracle->cpu);
}

void oracle_deinit(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMDeinit(&oracle->cpu);
}

void oracle_reset(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMReset(&oracle->cpu);
}

void oracle_set_privilege_mode(void* handle, int32_t mode) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMSetPrivilegeMode(&oracle->cpu, (enum PrivilegeMode) mode);
}

int32_t oracle_arm_write_pc(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return ARMWritePC(&oracle->cpu);
}

int32_t oracle_thumb_write_pc(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return ThumbWritePC(&oracle->cpu);
}

void oracle_read_cpsr(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	_ARMReadCPSR(&oracle->cpu);
}

void oracle_raise_irq(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMRaiseIRQ(&oracle->cpu);
}

void oracle_raise_swi(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMRaiseSWI(&oracle->cpu);
}

void oracle_raise_undefined(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMRaiseUndefined(&oracle->cpu);
}

void oracle_run(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMRun(&oracle->cpu);
}

void oracle_run_loop(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMRunLoop(&oracle->cpu);
}

void oracle_run_fake(void* handle, uint32_t opcode) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMRunFake(&oracle->cpu, opcode);
}

void oracle_hotplug_attach(void* handle, size_t slot) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMHotplugAttach(&oracle->cpu, slot);
}

void oracle_hotplug_detach(void* handle, size_t slot) {
	struct Oracle* oracle = (struct Oracle*) handle;
	ARMHotplugDetach(&oracle->cpu, slot);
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

uint32_t oracle_load32(void* handle, uint32_t address, int32_t* cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->cpu.memory.load32(&oracle->cpu, address, cycles);
}

uint32_t oracle_load16(void* handle, uint32_t address, int32_t* cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->cpu.memory.load16(&oracle->cpu, address, cycles);
}

uint32_t oracle_load8(void* handle, uint32_t address, int32_t* cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->cpu.memory.load8(&oracle->cpu, address, cycles);
}

void oracle_store32(void* handle, uint32_t address, int32_t value, int32_t* cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->cpu.memory.store32(&oracle->cpu, address, value, cycles);
}

void oracle_store16(void* handle, uint32_t address, int16_t value, int32_t* cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->cpu.memory.store16(&oracle->cpu, address, value, cycles);
}

void oracle_store8(void* handle, uint32_t address, int8_t value, int32_t* cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->cpu.memory.store8(&oracle->cpu, address, value, cycles);
}

int32_t oracle_stall(void* handle, int32_t wait) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->cpu.memory.stall(&oracle->cpu, wait);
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

void oracle_get_offsets(struct OracleOffsets* offsets) {
	offsets->coreSize = sizeof(struct ARMCore);
	offsets->registerFileSize = sizeof(struct ARMRegisterFile);
	offsets->gprs = offsetof(struct ARMCore, regs) + offsetof(struct ARMRegisterFile, gprs);
	offsets->cpsr = offsetof(struct ARMCore, regs) + offsetof(struct ARMRegisterFile, cpsr);
	offsets->spsr = offsetof(struct ARMCore, regs) + offsetof(struct ARMRegisterFile, spsr);
	offsets->cycles = offsetof(struct ARMCore, cycles);
	offsets->nextEvent = offsetof(struct ARMCore, nextEvent);
	offsets->halted = offsetof(struct ARMCore, halted);
	offsets->bankedRegisters = offsetof(struct ARMCore, bankedRegisters);
	offsets->bankedSPSRs = offsetof(struct ARMCore, bankedSPSRs);
	offsets->shifterOperand = offsetof(struct ARMCore, shifterOperand);
	offsets->shifterCarryOut = offsetof(struct ARMCore, shifterCarryOut);
	offsets->prefetch = offsetof(struct ARMCore, prefetch);
	offsets->executionMode = offsetof(struct ARMCore, executionMode);
	offsets->privilegeMode = offsetof(struct ARMCore, privilegeMode);
	offsets->memory = offsetof(struct ARMCore, memory);
}

uint32_t oracle_load_multiple(void* handle, uint32_t address, int mask, int direction,
                              int32_t* cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->cpu.memory.loadMultiple(&oracle->cpu, address, mask,
	                                       (enum LSMDirection) direction, cycles);
}

void oracle_store_multiple(void* handle, uint32_t address, int mask, int direction,
                           int32_t* cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->cpu.memory.storeMultiple(&oracle->cpu, address, mask,
	                                 (enum LSMDirection) direction, cycles);
}

int32_t oracle_test_condition(void* handle, int condition) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return ARMTestCondition(&oracle->cpu, (unsigned) condition) ? 1 : 0;
}

uint32_t oracle_pc_address(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return _ARMPCAddress(&oracle->cpu);
}

uint32_t oracle_instruction_length(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return _ARMInstructionLength(&oracle->cpu);
}
