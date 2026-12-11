/* Differential-test oracle for the SM83 decoder port. */

#ifndef ORACLE_H
#define ORACLE_H

#include <stddef.h>
#include <stdint.h>

#include <mgba/internal/sm83/decoder.h>

void oracle_init(struct SM83InstructionInfo* info);
size_t oracle_decode(uint8_t opcode, struct SM83InstructionInfo* info);
int oracle_disassemble(const struct SM83InstructionInfo* info, uint16_t pc, char* buffer, int blen);
int oracle_length(uint8_t opcode);
size_t oracle_info_size(void);

#endif
