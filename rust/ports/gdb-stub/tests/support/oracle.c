/* Test oracle for the debugger core and GDB stub ports.
 *
 * Compiles the unmodified src/debugger/debugger.c and src/debugger/gdb-stub.c
 * against a fake mCore/ARMCore (see tests/support/shadow) and a small
 * mDebuggerPlatform that stores breakpoints and watchpoints in fixed arrays.
 *
 * The Rust tests drive this stub over a loopback socket through
 * oracle_gdb_update(), exactly like GDBStubUpdate() in the emulator.
 */

#include <mgba/core/core.h>
#include <mgba/core/log.h>
#include <mgba/debugger/debugger.h>
#include <mgba/internal/arm/arm.h>
#include <mgba/internal/debugger/cli-debugger.h>
#include <mgba/internal/debugger/gdb-stub.h>
#include <mgba/internal/debugger/symbols.h>
#include <mgba-util/string.h>
#include <mgba-util/table.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_RAM_SIZE 0x10000
#define ORACLE_MAX_BLOCKS 4
#define ORACLE_MAX_POINTS 16

struct Oracle;

struct OraclePlatform {
	struct mDebuggerPlatform d;
	struct Oracle* oracle;
};

struct OraclePoint {
	int32_t id;
	uint32_t address;
	uint32_t minAddress;
	uint32_t maxAddress;
	int type;
	int isWatchpoint;
};

struct Oracle {
	struct mCore core;
	struct ARMCore cpu;
	struct mDebugger debugger;
	struct OraclePlatform platform;
	struct GDBStub stub;

	uint8_t ram[ORACLE_RAM_SIZE];
	struct mCoreMemoryBlock blocks[ORACLE_MAX_BLOCKS];
	size_t nBlocks;

	struct OraclePoint points[ORACLE_MAX_POINTS];
	size_t nPoints;
	int32_t nextId;
};

/* ---- Stubbed-out utilities the ported translation units reference. ---- */

int mLogGenerateCategory(const char* name, const char* id) {
	(void) name;
	(void) id;
	return 0;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

void TableInit(struct Table* table, size_t initialSize, void (*deinitializer)(void*)) {
	memset(table, 0, sizeof(*table));
	(void) initialSize;
	(void) deinitializer;
}

void TableDeinit(struct Table* table) {
	(void) table;
}

bool mDebuggerSymbolLookup(const struct mDebuggerSymbols* symbols, const char* name, int32_t* value, int* segment) {
	(void) symbols;
	(void) name;
	(void) value;
	(void) segment;
	return false;
}

void CLIDebuggerCreate(struct CLIDebugger* debugger) {
	memset(debugger, 0, sizeof(*debugger));
}

void CLIDebuggerAttachSystem(struct CLIDebugger* debugger, struct CLIDebuggerSystem* system) {
	(void) debugger;
	(void) system;
}

size_t strlcpy(char* restrict dst, const char* restrict src, size_t dstsize) {
	size_t length = strlen(src);
	if (dstsize) {
		size_t copy = length < dstsize - 1 ? length : dstsize - 1;
		memcpy(dst, src, copy);
		dst[copy] = '\0';
	}
	return length;
}

/* ---- Fake core. ---- */

static struct Oracle* _oracle(struct mCore* core) {
	return (struct Oracle*) core;
}

static struct Oracle* _platformOracle(struct mDebuggerPlatform* platform) {
	return ((struct OraclePlatform*) platform)->oracle;
}

static uint32_t _load8(struct ARMCore* cpu, uint32_t address, int* cycleCounter) {
	(void) cycleCounter;
	return cpu->master ? ((struct Oracle*) cpu->master)->ram[address & (ORACLE_RAM_SIZE - 1)] : 0;
}

static void _store8(struct ARMCore* cpu, uint32_t address, int8_t value, int* cycleCounter) {
	(void) cycleCounter;
	if (cpu->master) {
		((struct Oracle*) cpu->master)->ram[address & (ORACLE_RAM_SIZE - 1)] = (uint8_t) value;
	}
}

static void _step(struct mCore* core) {
	struct Oracle* oracle = _oracle(core);
	oracle->cpu.gprs[ARM_PC] += oracle->cpu.cpsr.t ? WORD_SIZE_THUMB : WORD_SIZE_ARM;
}

static uint32_t _frameCounter(const struct mCore* core) {
	(void) core;
	return 0;
}

static size_t _listBlocks(const struct mCore* core, const struct mCoreMemoryBlock** blocks) {
	const struct Oracle* oracle = (const struct Oracle*) core;
	*blocks = oracle->blocks;
	return oracle->nBlocks;
}

static bool _supportsDebuggerType(struct mCore* core, enum mDebuggerType type) {
	(void) core;
	return type == DEBUGGER_GDB;
}

/* ---- Fake debugger platform. ---- */

static struct OraclePoint* _findPoint(struct Oracle* oracle, ssize_t id) {
	size_t i;
	for (i = 0; i < oracle->nPoints; ++i) {
		if (oracle->points[i].id == id) {
			return &oracle->points[i];
		}
	}
	return NULL;
}

static ssize_t _setBreakpoint(struct mDebuggerPlatform* platform, struct mDebuggerModule* owner, const struct mBreakpoint* breakpoint) {
	(void) owner;
	struct Oracle* oracle = _platformOracle(platform);
	if (oracle->nPoints == ORACLE_MAX_POINTS) {
		return -1;
	}
	struct OraclePoint* point = &oracle->points[oracle->nPoints++];
	point->id = oracle->nextId++;
	point->address = breakpoint->address;
	point->minAddress = breakpoint->address;
	point->maxAddress = breakpoint->address;
	point->type = breakpoint->type;
	point->isWatchpoint = 0;
	return point->id;
}

static ssize_t _setWatchpoint(struct mDebuggerPlatform* platform, struct mDebuggerModule* owner, const struct mWatchpoint* watchpoint) {
	(void) owner;
	struct Oracle* oracle = _platformOracle(platform);
	if (oracle->nPoints == ORACLE_MAX_POINTS) {
		return -1;
	}
	struct OraclePoint* point = &oracle->points[oracle->nPoints++];
	point->id = oracle->nextId++;
	point->address = watchpoint->minAddress;
	point->minAddress = watchpoint->minAddress;
	point->maxAddress = watchpoint->maxAddress;
	point->type = watchpoint->type;
	point->isWatchpoint = 1;
	return point->id;
}

static bool _clearBreakpoint(struct mDebuggerPlatform* platform, ssize_t id) {
	struct Oracle* oracle = _platformOracle(platform);
	size_t i;
	for (i = 0; i < oracle->nPoints; ++i) {
		if (oracle->points[i].id != id) {
			continue;
		}
		memmove(&oracle->points[i], &oracle->points[i + 1], (oracle->nPoints - i - 1) * sizeof(*oracle->points));
		--oracle->nPoints;
		return true;
	}
	return false;
}

static bool _toggleBreakpoint(struct mDebuggerPlatform* platform, ssize_t id, bool status) {
	(void) platform;
	(void) id;
	(void) status;
	return false;
}

static void _listBreakpoints(struct mDebuggerPlatform* platform, struct mDebuggerModule* owner, struct mBreakpointList* out) {
	(void) owner;
	struct Oracle* oracle = _platformOracle(platform);
	size_t i;
	for (i = 0; i < oracle->nPoints; ++i) {
		if (oracle->points[i].isWatchpoint) {
			continue;
		}
		struct mBreakpoint* breakpoint = mBreakpointListAppend(out);
		memset(breakpoint, 0, sizeof(*breakpoint));
		breakpoint->id = oracle->points[i].id;
		breakpoint->address = oracle->points[i].address;
		breakpoint->type = oracle->points[i].type;
	}
}

static void _listWatchpoints(struct mDebuggerPlatform* platform, struct mDebuggerModule* owner, struct mWatchpointList* out) {
	(void) owner;
	struct Oracle* oracle = _platformOracle(platform);
	size_t i;
	for (i = 0; i < oracle->nPoints; ++i) {
		if (!oracle->points[i].isWatchpoint) {
			continue;
		}
		struct mWatchpoint* watchpoint = mWatchpointListAppend(out);
		memset(watchpoint, 0, sizeof(*watchpoint));
		watchpoint->id = oracle->points[i].id;
		watchpoint->minAddress = oracle->points[i].minAddress;
		watchpoint->maxAddress = oracle->points[i].maxAddress;
		watchpoint->type = oracle->points[i].type;
	}
}

/* ---- Lifecycle. ---- */

void* oracle_gdb_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}

	size_t i;
	for (i = 0; i < ORACLE_RAM_SIZE; ++i) {
		oracle->ram[i] = (uint8_t) (i * 7 + 3);
	}

	oracle->cpu.master = oracle;
	oracle->cpu.memory.load8 = _load8;
	oracle->cpu.memory.store8 = _store8;
	oracle->cpu.executionMode = MODE_ARM;

	oracle->core.cpu = &oracle->cpu;
	oracle->core.step = _step;
	oracle->core.frameCounter = _frameCounter;
	oracle->core.listMemoryBlocks = _listBlocks;
	oracle->core.supportsDebuggerType = _supportsDebuggerType;

	oracle->platform.d.setBreakpoint = _setBreakpoint;
	oracle->platform.d.setWatchpoint = _setWatchpoint;
	oracle->platform.d.clearBreakpoint = _clearBreakpoint;
	oracle->platform.d.toggleBreakpoint = _toggleBreakpoint;
	oracle->platform.d.listBreakpoints = _listBreakpoints;
	oracle->platform.d.listWatchpoints = _listWatchpoints;
	oracle->platform.oracle = oracle;

	mDebuggerInit(&oracle->debugger);
	oracle->debugger.platform = &oracle->platform.d;
	oracle->debugger.core = &oracle->core;
	oracle->platform.d.p = &oracle->debugger;

	GDBStubCreate(&oracle->stub);
	mDebuggerAttachModule(&oracle->debugger, &oracle->stub.d);

	oracle->blocks[0].id = 0;
	oracle->blocks[0].start = 0;
	oracle->blocks[0].end = ORACLE_RAM_SIZE;
	oracle->blocks[0].size = ORACLE_RAM_SIZE;
	oracle->blocks[0].flags = mCORE_MEMORY_READ | mCORE_MEMORY_WRITE | mCORE_MEMORY_MAPPED;
	oracle->nBlocks = 1;

	return oracle;
}

void oracle_gdb_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	GDBStubShutdown(&oracle->stub);
	mDebuggerDeinit(&oracle->debugger);
	free(oracle);
}

int oracle_gdb_listen(void* handle, int port, int watchpointsBehavior) {
	struct Oracle* oracle = handle;
	struct Address address = {
		.version = IPV4,
		.ipv4 = 0x7F000001
	};
	SocketSubsystemInit();
	return GDBStubListen(&oracle->stub, port, &address, (enum GDBWatchpointsBehvaior) watchpointsBehavior);
}

int oracle_gdb_update(void* handle) {
	struct Oracle* oracle = handle;
	return GDBStubUpdate(&oracle->stub, 0);
}

void oracle_gdb_enter_break(void* handle, int address, int breakType) {
	struct Oracle* oracle = handle;
	struct mDebuggerEntryInfo info;
	memset(&info, 0, sizeof(info));
	info.address = (uint32_t) address;
	info.type.bp.breakType = (enum mBreakpointType) breakType;
	info.target = &oracle->stub.d;
	mDebuggerEnter(&oracle->debugger, DEBUGGER_ENTER_BREAKPOINT, &info);
}

void oracle_gdb_enter_watch(void* handle, int address, int watchType) {
	struct Oracle* oracle = handle;
	struct mDebuggerEntryInfo info;
	memset(&info, 0, sizeof(info));
	info.address = (uint32_t) address;
	info.type.wp.watchType = (enum mWatchpointType) watchType;
	info.target = &oracle->stub.d;
	mDebuggerEnter(&oracle->debugger, DEBUGGER_ENTER_WATCHPOINT, &info);
}

void oracle_gdb_enter_manual(void* handle) {
	struct Oracle* oracle = handle;
	struct mDebuggerEntryInfo info;
	memset(&info, 0, sizeof(info));
	info.target = &oracle->stub.d;
	mDebuggerEnter(&oracle->debugger, DEBUGGER_ENTER_MANUAL, &info);
}

void oracle_gdb_enter_illegal(void* handle) {
	struct Oracle* oracle = handle;
	struct mDebuggerEntryInfo info;
	memset(&info, 0, sizeof(info));
	info.target = &oracle->stub.d;
	mDebuggerEnter(&oracle->debugger, DEBUGGER_ENTER_ILLEGAL_OP, &info);
}

/* ---- State configuration and inspection. ---- */

void oracle_gdb_set_block(void* handle, size_t index, uint32_t start, uint32_t end, uint32_t flags) {
	struct Oracle* oracle = handle;
	if (index >= ORACLE_MAX_BLOCKS) {
		return;
	}
	oracle->blocks[index].id = index;
	oracle->blocks[index].start = start;
	oracle->blocks[index].end = end;
	oracle->blocks[index].size = end - start;
	oracle->blocks[index].flags = flags;
	if (index + 1 > oracle->nBlocks) {
		oracle->nBlocks = index + 1;
	}
}

void oracle_gdb_set_block_count(void* handle, size_t count) {
	struct Oracle* oracle = handle;
	oracle->nBlocks = count > ORACLE_MAX_BLOCKS ? ORACLE_MAX_BLOCKS : count;
}

void oracle_gdb_set_pc(void* handle, uint32_t pc) {
	struct Oracle* oracle = handle;
	oracle->cpu.gprs[ARM_PC] = (int32_t) pc;
}

void oracle_gdb_set_cpsr(void* handle, uint32_t cpsr) {
	struct Oracle* oracle = handle;
	oracle->cpu.cpsr.packed = (int32_t) cpsr;
}

void oracle_gdb_set_gpr(void* handle, unsigned index, uint32_t value) {
	struct Oracle* oracle = handle;
	if (index < 16) {
		oracle->cpu.gprs[index] = (int32_t) value;
	}
}

uint32_t oracle_gdb_get_gpr(void* handle, unsigned index) {
	struct Oracle* oracle = handle;
	return index < 16 ? (uint32_t) oracle->cpu.gprs[index] : 0;
}

uint32_t oracle_gdb_get_cpsr(void* handle) {
	struct Oracle* oracle = handle;
	return (uint32_t) oracle->cpu.cpsr.packed;
}

uint8_t oracle_gdb_get_ram(void* handle, uint32_t address) {
	struct Oracle* oracle = handle;
	return oracle->ram[address & (ORACLE_RAM_SIZE - 1)];
}

size_t oracle_gdb_breakpoint_count(void* handle) {
	struct Oracle* oracle = handle;
	size_t count = 0;
	size_t i;
	for (i = 0; i < oracle->nPoints; ++i) {
		count += !oracle->points[i].isWatchpoint;
	}
	return count;
}

size_t oracle_gdb_watchpoint_count(void* handle) {
	struct Oracle* oracle = handle;
	size_t count = 0;
	size_t i;
	for (i = 0; i < oracle->nPoints; ++i) {
		count += oracle->points[i].isWatchpoint;
	}
	return count;
}

int oracle_gdb_breakpoint_at(void* handle, size_t index, uint32_t* address, int* type) {
	struct Oracle* oracle = handle;
	size_t i;
	size_t seen = 0;
	for (i = 0; i < oracle->nPoints; ++i) {
		if (oracle->points[i].isWatchpoint) {
			continue;
		}
		if (seen++ != index) {
			continue;
		}
		if (address) {
			*address = oracle->points[i].address;
		}
		if (type) {
			*type = oracle->points[i].type;
		}
		return 1;
	}
	return 0;
}

int oracle_gdb_watchpoint_at(void* handle, size_t index, uint32_t* minAddress, uint32_t* maxAddress, int* type) {
	struct Oracle* oracle = handle;
	size_t i;
	size_t seen = 0;
	for (i = 0; i < oracle->nPoints; ++i) {
		if (!oracle->points[i].isWatchpoint) {
			continue;
		}
		if (seen++ != index) {
			continue;
		}
		if (minAddress) {
			*minAddress = oracle->points[i].minAddress;
		}
		if (maxAddress) {
			*maxAddress = oracle->points[i].maxAddress;
		}
		if (type) {
			*type = oracle->points[i].type;
		}
		return 1;
	}
	return 0;
}
