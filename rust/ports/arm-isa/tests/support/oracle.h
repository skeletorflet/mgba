/* Differential-test oracle for the ARM/Thumb instruction-set port.
 *
 * Compiles the unmodified src/arm/isa-arm.c and src/arm/isa-thumb.c (which emit the dispatch
 * tables) against a flat memory model, logging coprocessors and logging interrupt handlers.
 * The one-instruction step loop mirrors ARMStep/ThumbStep in src/arm/arm.c, and
 * ARMSetPrivilegeMode is the copy arm.c usually provides; the tests drive exactly one instruction
 * at a time and compare every observable field with the safe Rust port. */

#ifndef ARM_ISA_ORACLE_H
#define ARM_ISA_ORACLE_H

#include <stddef.h>
#include <stdint.h>

#define ORACLE_MEM_SIZE 0x10000
#define ORACLE_LOG_MAX 4096

enum OracleLogKind {
	ORACLE_LOG_SET_ACTIVE_REGION = 1,
	ORACLE_LOG_LOAD32 = 2,
	ORACLE_LOG_LOAD16 = 3,
	ORACLE_LOG_LOAD8 = 4,
	ORACLE_LOG_STORE32 = 5,
	ORACLE_LOG_STORE16 = 6,
	ORACLE_LOG_STORE8 = 7,
	ORACLE_LOG_STALL = 8,
	ORACLE_LOG_LOAD_MULTIPLE = 9,
	ORACLE_LOG_STORE_MULTIPLE = 10,
	ORACLE_LOG_IRQ_RESET = 20,
	ORACLE_LOG_IRQ_PROCESS_EVENTS = 21,
	ORACLE_LOG_IRQ_READ_CPSR = 22,
	ORACLE_LOG_SWI16 = 23,
	ORACLE_LOG_SWI32 = 24,
	ORACLE_LOG_HIT_ILLEGAL = 25,
	ORACLE_LOG_BKPT16 = 26,
	ORACLE_LOG_BKPT32 = 27,
	ORACLE_LOG_HIT_STUB = 28,
	ORACLE_LOG_MRC = 50,
	ORACLE_LOG_MCR = 51,
	ORACLE_LOG_CDP = 52
};

struct OracleLogEntry {
	int32_t kind;
	uint32_t address;
	int32_t value;
	int32_t cycles;
};

struct OracleState {
	int32_t gprs[16];
	uint32_t cpsr;
	uint32_t spsr;
	int32_t cycles;
	int32_t nextEvent;
	int32_t halted;
	int32_t bankedRegisters[6][7];
	int32_t bankedSPSRs[6];
	int32_t shifterOperand;
	int32_t shifterCarryOut;
	uint32_t prefetch[2];
	int32_t executionMode;
	int32_t privilegeMode;
	uint32_t activeMask;
	uint32_t activeSeqCycles32;
	uint32_t activeSeqCycles16;
	uint32_t activeNonseqCycles32;
	uint32_t activeNonseqCycles16;
	int32_t accessSource;
};

void* oracle_new(void);
void oracle_free(void* handle);
void oracle_step(void* handle);
void oracle_get_state(const void* handle, struct OracleState* state);
void oracle_set_gpr(void* handle, int index, int32_t value);
void oracle_set_cpsr(void* handle, uint32_t value);
void oracle_set_spsr(void* handle, uint32_t value);
void oracle_set_cycles(void* handle, int32_t value);
void oracle_set_next_event(void* handle, int32_t value);
void oracle_set_halted(void* handle, int32_t value);
void oracle_set_banked_register(void* handle, int bank, int reg, int32_t value);
void oracle_set_banked_spsr(void* handle, int bank, int32_t value);
void oracle_set_prefetch(void* handle, uint32_t first, uint32_t second);
void oracle_set_execution_mode(void* handle, int32_t mode);
void oracle_set_privilege_mode_field(void* handle, int32_t mode);
void oracle_set_waitstates(void* handle, uint32_t mask, uint32_t seq32, uint32_t seq16,
                           uint32_t nonseq32, uint32_t nonseq16);
void oracle_set_access_source(void* handle, int32_t source);
void oracle_memory_write(void* handle, uint32_t address, const uint8_t* data, size_t length);
void oracle_memory_read(const void* handle, uint32_t address, uint8_t* data, size_t length);
int oracle_memory_compare(const void* handle, const uint8_t* data, size_t length);
void oracle_clear_log(void* handle);
size_t oracle_log_count(const void* handle);
void oracle_log_get(const void* handle, size_t index, struct OracleLogEntry* entry);

#endif
