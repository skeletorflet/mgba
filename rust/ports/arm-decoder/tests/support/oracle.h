/* Test oracle for the ARM/Thumb decoder port.
 *
 * Compiles the unmodified decoder tables and exposes a flat, ABI-stable view of the decoded
 * `struct ARMInstructionInfo` so every operand, memory and cycle field can be compared. */

#ifndef ARM_DECODER_ORACLE_H
#define ARM_DECODER_ORACLE_H

#include <stdint.h>

struct OracleInstruction {
	uint32_t opcode;
	uint32_t op1_reg;
	uint32_t op1_shifter_op;
	uint32_t op1_shifter;
	int32_t op1_immediate;
	uint32_t op2_reg;
	uint32_t op2_shifter_op;
	uint32_t op2_shifter;
	int32_t op2_immediate;
	uint32_t op3_reg;
	uint32_t op3_shifter_op;
	uint32_t op3_shifter;
	int32_t op3_immediate;
	uint32_t op4_reg;
	uint32_t op4_shifter_op;
	uint32_t op4_shifter;
	int32_t op4_immediate;
	uint32_t memory_base_reg;
	uint32_t memory_width;
	uint32_t memory_format;
	uint32_t offset_reg;
	uint32_t offset_shifter_op;
	uint32_t offset_shifter;
	int32_t offset_immediate;
	int32_t operand_format;
	uint32_t exec_mode;
	uint32_t traps;
	uint32_t affects_cpsr;
	uint32_t branch_type;
	uint32_t condition;
	uint32_t mnemonic;
	uint32_t i_cycles;
	uint32_t c_cycles;
	uint32_t s_instruction_cycles;
	uint32_t n_instruction_cycles;
	uint32_t s_data_cycles;
	uint32_t n_data_cycles;
};

uint32_t oracle_instruction_size(void);
void oracle_decode_arm(uint32_t opcode, struct OracleInstruction* out);
void oracle_decode_thumb(uint16_t opcode, struct OracleInstruction* out);
int oracle_combine_thumb(uint16_t first, uint16_t second, struct OracleInstruction* out);
uint32_t oracle_resolve_arm(uint32_t opcode, const int32_t* gprs, uint32_t cpsr, uint32_t pc);
uint32_t oracle_resolve_thumb(uint16_t opcode, const int32_t* gprs, uint32_t cpsr, uint32_t pc);

#endif
