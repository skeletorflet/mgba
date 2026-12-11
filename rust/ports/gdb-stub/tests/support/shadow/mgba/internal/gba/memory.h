/* GBA patch seam: writes go straight through the fake core's byte store. */
#ifndef GBA_MEMORY_H
#define GBA_MEMORY_H

#include <mgba/internal/arm/arm.h>

#define GBA_SIZE_BIOS 0x00004000

static inline void GBAPatch8(struct ARMCore* cpu, uint32_t address, int8_t value, int8_t* old) {
	if (old) {
		*old = (int8_t) cpu->memory.load8(cpu, address, 0);
	}
	cpu->memory.store8(cpu, address, value, 0);
}

#endif
