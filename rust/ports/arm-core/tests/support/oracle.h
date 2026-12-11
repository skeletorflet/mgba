/* Test oracle for the ARM core frame port.
 *
 * Compiles the unmodified src/arm/arm.c against a flat memory model, a logging interrupt
 * handler and logging CPU components, so the safe Rust frame can be compared field for field
 * and callback for callback. */

#ifndef ARM_CORE_ORACLE_H
#define ARM_CORE_ORACLE_H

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
	ORACLE_LOG_COMPONENT_INIT = 30,
	ORACLE_LOG_COMPONENT_DEINIT = 31,
	ORACLE_LOG_INSTRUCTION = 40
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

struct OracleOffsets {
	size_t coreSize;
	size_t registerFileSize;
	size_t gprs;
	size_t cpsr;
	size_t spsr;
	size_t cycles;
	size_t nextEvent;
	size_t halted;
	size_t bankedRegisters;
	size_t bankedSPSRs;
	size_t shifterOperand;
	size_t shifterCarryOut;
	size_t prefetch;
	size_t executionMode;
	size_t privilegeMode;
	size_t memory;
};

void* oracle_new(void);
void oracle_free(void* handle);
void oracle_init(void* handle);
void oracle_deinit(void* handle);
void oracle_reset(void* handle);
void oracle_set_privilege_mode(void* handle, int32_t mode);
int32_t oracle_arm_write_pc(void* handle);
int32_t oracle_thumb_write_pc(void* handle);
void oracle_read_cpsr(void* handle);
void oracle_raise_irq(void* handle);
void oracle_raise_swi(void* handle);
void oracle_raise_undefined(void* handle);
void oracle_run(void* handle);
void oracle_run_loop(void* handle);
void oracle_run_fake(void* handle, uint32_t opcode);
void oracle_hotplug_attach(void* handle, size_t slot);
void oracle_hotplug_detach(void* handle, size_t slot);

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

uint32_t oracle_load32(void* handle, uint32_t address, int32_t* cycles);
uint32_t oracle_load16(void* handle, uint32_t address, int32_t* cycles);
uint32_t oracle_load8(void* handle, uint32_t address, int32_t* cycles);
void oracle_store32(void* handle, uint32_t address, int32_t value, int32_t* cycles);
void oracle_store16(void* handle, uint32_t address, int16_t value, int32_t* cycles);
void oracle_store8(void* handle, uint32_t address, int8_t value, int32_t* cycles);
int32_t oracle_stall(void* handle, int32_t wait);
uint32_t oracle_load_multiple(void* handle, uint32_t address, int mask, int direction,
                              int32_t* cycles);
void oracle_store_multiple(void* handle, uint32_t address, int mask, int direction,
                           int32_t* cycles);

void oracle_clear_log(void* handle);
size_t oracle_log_count(const void* handle);
void oracle_log_get(const void* handle, size_t index, struct OracleLogEntry* entry);
int32_t oracle_test_condition(void* handle, int condition);
uint32_t oracle_pc_address(void* handle);
uint32_t oracle_instruction_length(void* handle);
void oracle_get_offsets(struct OracleOffsets* offsets);

#endif
