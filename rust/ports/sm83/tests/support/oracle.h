/* Differential-test oracle for the SM83 CPU port.
 *
 * Compiles the unmodified src/sm83/sm83.c and src/sm83/isa-sm83.c against a flat 64 KiB
 * memory, a logging interrupt handler and a one-instruction driver. The tests seed the same
 * state into the C core and the safe Rust port, run one instruction on each and compare every
 * observable field. */

#ifndef SM83_ORACLE_H
#define SM83_ORACLE_H

#include <stddef.h>
#include <stdint.h>

#define ORACLE_MEM_SIZE 0x10000
#define ORACLE_LOG_MAX 4096

enum OracleLogKind {
	ORACLE_LOG_SET_ACTIVE_REGION = 1,
	ORACLE_LOG_CPU_LOAD8 = 2,
	ORACLE_LOG_LOAD8 = 3,
	ORACLE_LOG_STORE8 = 4,
	ORACLE_LOG_IRQ_RESET = 20,
	ORACLE_LOG_IRQ_PROCESS_EVENTS = 21,
	ORACLE_LOG_IRQ_SET_INTERRUPTS = 22,
	ORACLE_LOG_IRQ_VECTOR = 23,
	ORACLE_LOG_IRQ_HALT = 24,
	ORACLE_LOG_IRQ_STOP = 25,
	ORACLE_LOG_HIT_ILLEGAL = 26,
};

struct OracleLogEntry {
	int32_t kind;
	uint32_t address;
	int32_t value;
	int32_t cycles;
};

/* Mirrors the Rust `OracleState` used by the tests (same field order and types). */
struct OracleSm83State {
	uint8_t a;
	uint8_t f;
	uint8_t b;
	uint8_t c;
	uint8_t d;
	uint8_t e;
	uint8_t h;
	uint8_t l;
	uint16_t sp;
	uint16_t pc;
	uint16_t index;
	int32_t tMultiplier;
	int32_t cycles;
	int32_t nextEvent;
	uint8_t executionState;
	uint8_t halted;
	uint8_t bus;
	uint8_t condition;
	uint8_t irqPending;
	uint8_t ime;
	uint16_t vector;
	int32_t eventDelay;
	uint32_t eventCount;
};

void* oracle_new(void);
void oracle_free(void* handle);

void oracle_reset(void* handle);
void oracle_set_state(void* handle, const struct OracleSm83State* state);
void oracle_get_state(const void* handle, struct OracleSm83State* state);

/* Runs SM83Tick until the core is back in SM83_CORE_FETCH; returns the tick count. */
int oracle_step_instruction(void* handle);
/* One SM83Tick. */
void oracle_tick(void* handle);
/* SM83Run; only meaningful with a nearby nextEvent. */
void oracle_run(void* handle);

void oracle_memory_write(void* handle, uint32_t address, const uint8_t* data, size_t length);
void oracle_memory_read(const void* handle, uint32_t address, uint8_t* data, size_t length);
uint64_t oracle_memory_hash(const void* handle);

void oracle_clear_log(void* handle);
size_t oracle_log_count(const void* handle);
void oracle_log_get(const void* handle, size_t index, struct OracleLogEntry* entry);

#endif
