/* Test oracle for the ARM/Thumb decoder port. */

#include <mgba/internal/arm/decoder.h>

#include <string.h>

#include "oracle.h"

static void _convert(const struct ARMInstructionInfo* info, struct OracleInstruction* out) {
	memset(out, 0, sizeof(*out));
	out->opcode = info->opcode;

	out->op1_reg = info->op1.reg;
	out->op1_shifter_op = info->op1.shifterOp;
	out->op1_shifter = info->op1.shifterImm;
	out->op1_immediate = info->op1.immediate;

	out->op2_reg = info->op2.reg;
	out->op2_shifter_op = info->op2.shifterOp;
	out->op2_shifter = info->op2.shifterImm;
	out->op2_immediate = info->op2.immediate;

	out->op3_reg = info->op3.reg;
	out->op3_shifter_op = info->op3.shifterOp;
	out->op3_shifter = info->op3.shifterImm;
	out->op3_immediate = info->op3.immediate;

	out->op4_reg = info->op4.reg;
	out->op4_shifter_op = info->op4.shifterOp;
	out->op4_shifter = info->op4.shifterImm;
	out->op4_immediate = info->op4.immediate;

	out->memory_base_reg = info->memory.baseReg;
	out->memory_width = info->memory.width;
	out->memory_format = info->memory.format;
	out->offset_reg = info->memory.offset.reg;
	out->offset_shifter_op = info->memory.offset.shifterOp;
	out->offset_shifter = info->memory.offset.shifterImm;
	out->offset_immediate = info->memory.offset.immediate;

	out->operand_format = info->operandFormat;
	out->exec_mode = info->execMode;
	out->traps = info->traps;
	out->affects_cpsr = info->affectsCPSR;
	out->branch_type = info->branchType;
	out->condition = info->condition;
	out->mnemonic = info->mnemonic;

	out->i_cycles = info->iCycles;
	out->c_cycles = info->cCycles;
	out->s_instruction_cycles = info->sInstructionCycles;
	out->n_instruction_cycles = info->nInstructionCycles;
	out->s_data_cycles = info->sDataCycles;
	out->n_data_cycles = info->nDataCycles;
}

uint32_t oracle_instruction_size(void) {
	return sizeof(struct OracleInstruction);
}

void oracle_decode_arm(uint32_t opcode, struct OracleInstruction* out) {
	struct ARMInstructionInfo info;
	ARMDecodeARM(opcode, &info);
	_convert(&info, out);
}

void oracle_decode_thumb(uint16_t opcode, struct OracleInstruction* out) {
	struct ARMInstructionInfo info;
	ARMDecodeThumb(opcode, &info);
	_convert(&info, out);
}

int oracle_combine_thumb(uint16_t first, uint16_t second, struct OracleInstruction* out) {
	struct ARMInstructionInfo info1;
	struct ARMInstructionInfo info2;
	struct ARMInstructionInfo combined;
	ARMDecodeThumb(first, &info1);
	ARMDecodeThumb(second, &info2);
	memset(&combined, 0, sizeof(combined));
	if (!ARMDecodeThumbCombine(&info1, &info2, &combined)) {
		memset(out, 0, sizeof(*out));
		return 0;
	}
	_convert(&combined, out);
	return 1;
}

static uint32_t _resolve(const struct ARMInstructionInfo* info, const int32_t* gprs, uint32_t cpsr,
                         uint32_t pc) {
	struct ARMRegisterFile regs;
	memset(&regs, 0, sizeof(regs));
	memcpy(regs.gprs, gprs, sizeof(regs.gprs));
	regs.cpsr.packed = (int32_t) cpsr;
	return ARMResolveMemoryAccess((struct ARMInstructionInfo*) info, &regs, pc);
}

uint32_t oracle_resolve_arm(uint32_t opcode, const int32_t* gprs, uint32_t cpsr, uint32_t pc) {
	struct ARMInstructionInfo info;
	ARMDecodeARM(opcode, &info);
	return _resolve(&info, gprs, cpsr, pc);
}

uint32_t oracle_resolve_thumb(uint16_t opcode, const int32_t* gprs, uint32_t cpsr, uint32_t pc) {
	struct ARMInstructionInfo info;
	ARMDecodeThumb(opcode, &info);
	return _resolve(&info, gprs, cpsr, pc);
}
