/* Minimal ARMCore surface for the gdb-stub oracle.
 *
 * gdb-stub.c touches only the register file, the CPSR, the execution mode and
 * 8-bit memory access, so the oracle can compile the unmodified C stub against
 * this reduced core instead of the whole ARM interpreter.
 */
#ifndef M_ARM_H
#define M_ARM_H

#include <stdint.h>

enum ExecutionMode {
	MODE_ARM = 0,
	MODE_THUMB = 1
};

enum {
	ARM_PC = 15,
	WORD_SIZE_ARM = 4,
	WORD_SIZE_THUMB = 2
};

union PSR {
	int32_t packed;
	struct {
		unsigned priv : 5;
		unsigned t : 1;
		unsigned f : 1;
		unsigned i : 1;
		unsigned unused : 20;
		unsigned v : 1;
		unsigned c : 1;
		unsigned z : 1;
		unsigned n : 1;
	};
};

struct ARMCore;

struct ARMMemory {
	uint32_t (*load8)(struct ARMCore*, uint32_t address, int* cycleCounter);
	void (*store8)(struct ARMCore*, uint32_t address, int8_t value, int* cycleCounter);
};

struct ARMCore {
	int32_t gprs[16];
	union PSR cpsr;
	enum ExecutionMode executionMode;
	struct ARMMemory memory;
	void* master;
};

#endif
