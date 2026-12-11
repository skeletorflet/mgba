/* Differential-test oracle for the SM83 decoder port. See oracle.h. */

#include "oracle.h"

#include <mgba/internal/sm83/decoder.h>

#ifndef HAVE_STRLCPY
size_t strlcpy(char* restrict dst, const char* restrict src, size_t dstsize) {
	size_t i = 0;
	for (; src[i] && dstsize > 1; ++i) {
		dst[i] = src[i];
		--dstsize;
	}
	if (dstsize) {
		dst[i] = '\0';
	}
	return i;
}
#endif

void oracle_init(struct SM83InstructionInfo* info) {
	struct SM83InstructionInfo zero = {{0}};
	*info = zero;
}

size_t oracle_decode(uint8_t opcode, struct SM83InstructionInfo* info) {
	return SM83Decode(opcode, info);
}

int oracle_disassemble(const struct SM83InstructionInfo* info, uint16_t pc, char* buffer, int blen) {
	struct SM83InstructionInfo copy = *info;
	return SM83Disassemble(&copy, pc, buffer, blen);
}

int oracle_length(uint8_t opcode) {
	return SM83InstructionLength(opcode);
}

size_t oracle_info_size(void) {
	return sizeof(struct SM83InstructionInfo);
}
