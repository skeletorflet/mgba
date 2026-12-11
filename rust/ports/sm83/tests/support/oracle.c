/* Differential-test oracle for the SM83 CPU port. See oracle.h. */

#include "oracle.h"

#include <mgba/internal/sm83/sm83.h>

#include <stdlib.h>
#include <string.h>

struct Oracle {
	struct SM83Core cpu;
	uint8_t memory[ORACLE_MEM_SIZE];
	uint64_t hash;
	struct OracleLogEntry log[ORACLE_LOG_MAX];
	size_t logCount;
	int32_t vector;
	int32_t eventDelay;
	int ime;
	uint32_t eventCount;
};

static struct Oracle* OracleOf(struct SM83Core* cpu) {
	return (struct Oracle*) ((uintptr_t) cpu - offsetof(struct Oracle, cpu));
}

static uint64_t OracleHashByte(uint64_t hash, uint8_t byte) {
	hash ^= byte;
	hash *= UINT64_C(0x100000001b3);
	return hash;
}

static uint64_t OracleHashMemory(const struct Oracle* oracle) {
	uint64_t hash = UINT64_C(0xcbf29ce484222325);
	size_t i;
	for (i = 0; i < ORACLE_MEM_SIZE; ++i) {
		hash = OracleHashByte(hash, oracle->memory[i]);
	}
	return hash;
}

static void OracleLog(struct Oracle* oracle, int32_t kind, uint32_t address, int32_t value) {
	if (oracle->logCount < ORACLE_LOG_MAX) {
		struct OracleLogEntry* entry = &oracle->log[oracle->logCount++];
		entry->kind = kind;
		entry->address = address;
		entry->value = value;
		entry->cycles = oracle->cpu.cycles;
	}
}

static uint8_t OracleCpuLoad8(struct SM83Core* cpu, uint16_t address) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_CPU_LOAD8, address, 0);
	return oracle->memory[address];
}

static uint8_t OracleLoad8(struct SM83Core* cpu, uint16_t address) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_LOAD8, address, 0);
	return oracle->memory[address];
}

static void OracleStore8(struct SM83Core* cpu, uint16_t address, int8_t value) {
	struct Oracle* oracle = OracleOf(cpu);
	uint8_t byte = (uint8_t) value;
	oracle->memory[address] = byte;
	oracle->hash = OracleHashByte(oracle->hash, byte);
	OracleLog(oracle, ORACLE_LOG_STORE8, address, value);
}

static void OracleSetActiveRegion(struct SM83Core* cpu, uint16_t address) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_SET_ACTIVE_REGION, address, 0);
}

static void OracleIrqReset(struct SM83Core* cpu) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_IRQ_RESET, 0, 0);
}

static void OracleIrqProcessEvents(struct SM83Core* cpu) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_IRQ_PROCESS_EVENTS, 0, cpu->executionState);
	++oracle->eventCount;
	cpu->nextEvent = cpu->cycles + oracle->eventDelay;
}

static void OracleIrqSetInterrupts(struct SM83Core* cpu, bool enable) {
	struct Oracle* oracle = OracleOf(cpu);
	oracle->ime = enable;
	OracleLog(oracle, ORACLE_LOG_IRQ_SET_INTERRUPTS, 0, enable);
}

static uint16_t OracleIrqVector(struct SM83Core* cpu) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_IRQ_VECTOR, 0, oracle->vector);
	return (uint16_t) oracle->vector;
}

static void OracleIrqHalt(struct SM83Core* cpu) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_IRQ_HALT, 0, 0);
}

static void OracleIrqStop(struct SM83Core* cpu) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_IRQ_STOP, 0, 0);
}

static void OracleIrqHitIllegal(struct SM83Core* cpu) {
	struct Oracle* oracle = OracleOf(cpu);
	OracleLog(oracle, ORACLE_LOG_HIT_ILLEGAL, 0, cpu->bus);
}

void* oracle_new(void) {
	struct Oracle* oracle = (struct Oracle*) calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	struct SM83Core* cpu = &oracle->cpu;
	cpu->memory.cpuLoad8 = OracleCpuLoad8;
	cpu->memory.load8 = OracleLoad8;
	cpu->memory.store8 = OracleStore8;
	cpu->memory.setActiveRegion = OracleSetActiveRegion;
	cpu->memory.activeRegion = oracle->memory;
	cpu->memory.activeMask = ORACLE_MEM_SIZE - 1;
	cpu->memory.activeRegionEnd = ORACLE_MEM_SIZE - 1;
	cpu->irqh.reset = OracleIrqReset;
	cpu->irqh.processEvents = OracleIrqProcessEvents;
	cpu->irqh.setInterrupts = OracleIrqSetInterrupts;
	cpu->irqh.irqVector = OracleIrqVector;
	cpu->irqh.halt = OracleIrqHalt;
	cpu->irqh.stop = OracleIrqStop;
	cpu->irqh.hitIllegal = OracleIrqHitIllegal;

	oracle->vector = 0x40;
	oracle->eventDelay = 16;
	oracle->hash = OracleHashMemory(oracle);
	return oracle;
}

void oracle_free(void* handle) {
	free(handle);
}

void oracle_reset(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	SM83Reset(&oracle->cpu);
}

void oracle_set_state(void* handle, const struct OracleSm83State* state) {
	struct Oracle* oracle = (struct Oracle*) handle;
	struct SM83Core* cpu = &oracle->cpu;
	cpu->a = state->a;
	cpu->f.packed = state->f;
	cpu->b = state->b;
	cpu->c = state->c;
	cpu->d = state->d;
	cpu->e = state->e;
	cpu->h = state->h;
	cpu->l = state->l;
	cpu->sp = state->sp;
	cpu->pc = state->pc;
	cpu->index = state->index;
	cpu->tMultiplier = state->tMultiplier;
	cpu->cycles = state->cycles;
	cpu->nextEvent = state->nextEvent;
	cpu->executionState = (enum SM83ExecutionState) state->executionState;
	cpu->halted = state->halted;
	cpu->bus = state->bus;
	cpu->condition = state->condition;
	cpu->irqPending = state->irqPending;
	oracle->ime = state->ime;
	oracle->vector = state->vector;
	oracle->eventDelay = state->eventDelay;
	oracle->eventCount = state->eventCount;
}

void oracle_get_state(const void* handle, struct OracleSm83State* state) {
	const struct Oracle* oracle = (const struct Oracle*) handle;
	const struct SM83Core* cpu = &oracle->cpu;
	state->a = cpu->a;
	state->f = cpu->f.packed;
	state->b = cpu->b;
	state->c = cpu->c;
	state->d = cpu->d;
	state->e = cpu->e;
	state->h = cpu->h;
	state->l = cpu->l;
	state->sp = cpu->sp;
	state->pc = cpu->pc;
	state->index = cpu->index;
	state->tMultiplier = cpu->tMultiplier;
	state->cycles = cpu->cycles;
	state->nextEvent = cpu->nextEvent;
	state->executionState = (uint8_t) cpu->executionState;
	state->halted = cpu->halted;
	state->bus = cpu->bus;
	state->condition = cpu->condition;
	state->irqPending = cpu->irqPending;
	state->ime = oracle->ime;
	state->vector = (uint16_t) oracle->vector;
	state->eventDelay = oracle->eventDelay;
	state->eventCount = oracle->eventCount;
}

int oracle_step_instruction(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	int ticks = 0;
	do {
		SM83Tick(&oracle->cpu);
		++ticks;
	} while (oracle->cpu.executionState != SM83_CORE_FETCH && ticks < 1024);
	return ticks;
}

void oracle_tick(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	SM83Tick(&oracle->cpu);
}

void oracle_run(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	SM83Run(&oracle->cpu);
}

void oracle_memory_write(void* handle, uint32_t address, const uint8_t* data, size_t length) {
	struct Oracle* oracle = (struct Oracle*) handle;
	size_t i;
	for (i = 0; i < length; ++i) {
		uint16_t target = (uint16_t) (address + i);
		uint8_t byte = data[i];
		oracle->memory[target] = byte;
		oracle->hash = OracleHashByte(oracle->hash, byte);
	}
}

void oracle_memory_read(const void* handle, uint32_t address, uint8_t* data, size_t length) {
	const struct Oracle* oracle = (const struct Oracle*) handle;
	size_t i;
	for (i = 0; i < length; ++i) {
		data[i] = oracle->memory[(uint16_t) (address + i)];
	}
}

uint64_t oracle_memory_hash(const void* handle) {
	const struct Oracle* oracle = (const struct Oracle*) handle;
	return oracle->hash;
}

void oracle_clear_log(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->logCount = 0;
}

size_t oracle_log_count(const void* handle) {
	const struct Oracle* oracle = (const struct Oracle*) handle;
	return oracle->logCount;
}

void oracle_log_get(const void* handle, size_t index, struct OracleLogEntry* entry) {
	const struct Oracle* oracle = (const struct Oracle*) handle;
	*entry = oracle->log[index];
}

