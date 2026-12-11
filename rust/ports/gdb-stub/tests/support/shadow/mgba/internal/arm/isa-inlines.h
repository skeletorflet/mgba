/* PC write helpers matching the real isa-inlines.h side effects the stub needs. */
#ifndef ISA_INLINES_H
#define ISA_INLINES_H

#include <mgba/internal/arm/arm.h>

static inline int32_t ARMWritePC(struct ARMCore* cpu) {
	uint32_t pc = (uint32_t) cpu->gprs[ARM_PC] & (uint32_t) -WORD_SIZE_THUMB;
	pc += WORD_SIZE_ARM;
	cpu->gprs[ARM_PC] = (int32_t) pc;
	return 2;
}

static inline int32_t ThumbWritePC(struct ARMCore* cpu) {
	uint32_t pc = (uint32_t) cpu->gprs[ARM_PC] & (uint32_t) -WORD_SIZE_THUMB;
	pc += WORD_SIZE_THUMB;
	cpu->gprs[ARM_PC] = (int32_t) pc;
	return 2;
}

#endif
