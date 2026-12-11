/* Test oracle for the C CLI debugger. Provides deterministic fake core,
 * platform, system and backend seams plus the debugger/timing/scripting
 * symbols that cli-debugger.c expects from other translation units. */

#include <mgba/internal/debugger/cli-debugger.h>

#include <mgba/core/core.h>
#include <mgba/core/scripting.h>
#include <mgba/core/timing.h>
#include <mgba/debugger/debugger.h>
#include <mgba/internal/debugger/parser.h>
#include <mgba/internal/debugger/stack-trace.h>
#include <mgba/internal/debugger/symbols.h>
#include <mgba-util/string.h>
#include <mgba-util/vfs.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

DEFINE_VECTOR(mBreakpointList, struct mBreakpoint);
DEFINE_VECTOR(mWatchpointList, struct mWatchpoint);

int _mLOG_CAT_DEBUGGER;

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

#define ORACLE_OUTPUT_SIZE 65536
#define ORACLE_APPEND_SIZE 4096
#define ORACLE_INPUT_MAX 64
#define ORACLE_LINE_SIZE 512
#define ORACLE_HISTORY_MAX 64

struct OracleFakeCpu {
	uint32_t regs[4];
	uint32_t pc;
};

struct OracleCore {
	struct mCore d;
	uint8_t mem[0x10000];
	struct OracleFakeCpu cpu;
	struct mTiming timing;
	struct mTimingEvent events[2];
	int32_t relativeCycles;
	int32_t nextEvent;
};

struct Oracle;
struct OraclePlatform {
	struct mDebuggerPlatform d;
	struct Oracle* o;
};
struct OracleSystem {
	struct CLIDebuggerSystem d;
	struct Oracle* o;
};
struct OracleBackend {
	struct CLIDebuggerBackend d;
	struct Oracle* o;
};

struct Oracle {
	struct OracleCore core;
	struct mDebugger debugger;
	struct OraclePlatform platform;
	struct OracleSystem system;
	struct OracleBackend backend;
	struct CLIDebugger cli;
	struct mDebuggerSymbols* symbols;
	struct mBreakpointList breakpoints;
	struct mWatchpointList watchpoints;
	ssize_t nextId;
	bool stackTraceSupported;
	enum mStackTraceMode stackTraceMode;

	char output[ORACLE_OUTPUT_SIZE];
	size_t outputLen;
	char appends[ORACLE_APPEND_SIZE];
	size_t appendsLen;

	char input[ORACLE_INPUT_MAX][ORACLE_LINE_SIZE];
	int inputCount;
	int inputIndex;
	char history[ORACLE_HISTORY_MAX][ORACLE_LINE_SIZE];
	int historyCount;
	char currentLine[ORACLE_LINE_SIZE];
};

static struct Oracle* _oracleFromCore(struct mCore* core) {
	return (struct Oracle*) core;
}

static uint8_t _memByte(const struct OracleCore* core, uint32_t address, int segment) {
	size_t index = address & 0xFFFF;
	if (segment >= 0) {
		index = (index + (size_t) segment * 0x100) & 0xFFFF;
	}
	return core->mem[index];
}

static void _memWriteByte(struct OracleCore* core, uint32_t address, int segment, uint8_t value) {
	size_t index = address & 0xFFFF;
	if (segment >= 0) {
		index = (index + (size_t) segment * 0x100) & 0xFFFF;
	}
	core->mem[index] = value;
}

static uint8_t _busRead8(struct mCore* core, uint32_t address) {
	return _memByte((struct OracleCore*) core, address, -1);
}
static uint16_t _busRead16(struct mCore* core, uint32_t address) {
	return _busRead8(core, address) | (uint16_t) (_busRead8(core, address + 1) << 8);
}
static uint32_t _busRead32(struct mCore* core, uint32_t address) {
	return _busRead16(core, address) | ((uint32_t) _busRead16(core, address + 2) << 16);
}
static uint8_t _rawRead8(struct mCore* core, uint32_t address, int segment) {
	return _memByte((struct OracleCore*) core, address, segment);
}
static uint16_t _rawRead16(struct mCore* core, uint32_t address, int segment) {
	return _rawRead8(core, address, segment) | (uint16_t) (_rawRead8(core, address + 1, segment) << 8);
}
static uint32_t _rawRead32(struct mCore* core, uint32_t address, int segment) {
	return _rawRead16(core, address, segment) | ((uint32_t) _rawRead16(core, address + 2, segment) << 16);
}
static void _busWrite8(struct mCore* core, uint32_t address, uint32_t value) {
	_memWriteByte((struct OracleCore*) core, address, -1, (uint8_t) value);
}
static void _busWrite16(struct mCore* core, uint32_t address, uint32_t value) {
	_busWrite8(core, address, value & 0xFF);
	_busWrite8(core, address + 1, (value >> 8) & 0xFF);
}
static void _busWrite32(struct mCore* core, uint32_t address, uint32_t value) {
	_busWrite16(core, address, value & 0xFFFF);
	_busWrite16(core, address + 2, value >> 16);
}
static void _rawWrite8(struct mCore* core, uint32_t address, int segment, uint32_t value) {
	_memWriteByte((struct OracleCore*) core, address, segment, (uint8_t) value);
}
static void _rawWrite16(struct mCore* core, uint32_t address, int segment, uint32_t value) {
	_rawWrite8(core, address, segment, value & 0xFF);
	_rawWrite8(core, address + 1, segment, (value >> 8) & 0xFF);
}
static void _rawWrite32(struct mCore* core, uint32_t address, int segment, uint32_t value) {
	_rawWrite16(core, address, segment, value & 0xFFFF);
	_rawWrite16(core, address + 2, segment, value >> 16);
}

static bool _regIndex(const char* name, unsigned* index, bool* isPc) {
	*isPc = false;
	if (strcmp(name, "pc") == 0) {
		*isPc = true;
		*index = 0;
		return true;
	}
	if (name[0] == 'r' && name[1] >= '0' && name[1] <= '3' && name[2] == '\0') {
		*index = (unsigned) (name[1] - '0');
		return true;
	}
	return false;
}

static bool _readRegister(const struct mCore* core, const char* name, int32_t* out) {
	struct OracleFakeCpu* cpu = ((struct OracleCore*) core)->d.cpu;
	unsigned index;
	bool isPc;
	if (!_regIndex(name, &index, &isPc)) {
		return false;
	}
	*out = (int32_t) (isPc ? cpu->pc : cpu->regs[index]);
	return true;
}

static bool _writeRegister(struct mCore* core, const char* name, int32_t in) {
	struct OracleFakeCpu* cpu = ((struct OracleCore*) core)->d.cpu;
	unsigned index;
	bool isPc;
	if (!_regIndex(name, &index, &isPc)) {
		return false;
	}
	if (isPc) {
		cpu->pc = (uint32_t) in;
	} else {
		cpu->regs[index] = (uint32_t) in;
	}
	return true;
}

static bool _lookupIdentifier(struct mCore* core, const char* name, int32_t* value, int* segment) {
	(void) core;
	if (strcmp(name, "main") == 0) {
		*value = 0x1234;
		*segment = -1;
		return true;
	}
	if (strcmp(name, "data") == 0) {
		*value = 0x2345;
		*segment = 8;
		return true;
	}
	return false;
}

static void _step(struct mCore* core) {
	struct OracleFakeCpu* cpu = ((struct OracleCore*) core)->d.cpu;
	cpu->pc += 4;
}

static void _reset(struct mCore* core) {
	struct OracleFakeCpu* cpu = ((struct OracleCore*) core)->d.cpu;
	cpu->pc = 0;
}

/* ------------------------------------------------------------------------- */
/* Debugger/timing/scripting symbols supplied by other C files in the build. */

void mDebuggerShutdown(struct mDebugger* debugger) {
	debugger->state = DEBUGGER_SHUTDOWN;
}

bool mDebuggerIsShutdown(const struct mDebugger* debugger) {
	return debugger->state == DEBUGGER_SHUTDOWN;
}

void mDebuggerUpdatePaused(struct mDebugger* debugger) {
	if (debugger->state != DEBUGGER_SHUTDOWN) {
		debugger->state = DEBUGGER_RUNNING;
	}
}

bool mDebuggerLookupIdentifier(struct mDebugger* debugger, const char* name, int32_t* value, int* segment) {
	*segment = -1;
	if (debugger->core->symbolTable && mDebuggerSymbolLookup(debugger->core->symbolTable, name, value, segment)) {
		return true;
	}
	if (debugger->core->lookupIdentifier(debugger->core, name, value, segment)) {
		return true;
	}
	if (debugger->platform && debugger->core->readRegister(debugger->core, name, value)) {
		return true;
	}
	return false;
}

int32_t mTimingUntil(const struct mTiming* timing, const struct mTimingEvent* event) {
	return (int32_t) event->when - (int32_t) timing->masterCycles - *timing->relativeCycles;
}

bool mScriptBridgeLoadScript(struct mScriptBridge* bridge, const char* name) {
	(void) bridge;
	(void) name;
	return false;
}

void mScriptBridgeRun(struct mScriptBridge* bridge) {
	(void) bridge;
}

struct VFile* VFileOpen(const char* path, int flags) {
	(void) path;
	(void) flags;
	return NULL;
}

/* ------------------------------------------------------------------------- */
/* Fake platform.                                                            */

static ssize_t _setBreakpoint(struct mDebuggerPlatform* platform, struct mDebuggerModule* owner, const struct mBreakpoint* breakpoint) {
	(void) owner;
	struct Oracle* o = ((struct OraclePlatform*) platform)->o;
	struct mBreakpoint copy = *breakpoint;
	copy.id = ++o->nextId;
	copy.condition = NULL;
	*mBreakpointListAppend(&o->breakpoints) = copy;
	return copy.id;
}

static ssize_t _setWatchpoint(struct mDebuggerPlatform* platform, struct mDebuggerModule* owner, const struct mWatchpoint* watchpoint) {
	(void) owner;
	struct Oracle* o = ((struct OraclePlatform*) platform)->o;
	struct mWatchpoint copy = *watchpoint;
	copy.id = ++o->nextId;
	copy.condition = NULL;
	*mWatchpointListAppend(&o->watchpoints) = copy;
	return copy.id;
}

static bool _clearBreakpoint(struct mDebuggerPlatform* platform, ssize_t id) {
	struct Oracle* o = ((struct OraclePlatform*) platform)->o;
	for (size_t i = 0; i < mBreakpointListSize(&o->breakpoints); ++i) {
		if (mBreakpointListGetPointer(&o->breakpoints, i)->id == id) {
			mBreakpointListShift(&o->breakpoints, i, 1);
			return true;
		}
	}
	for (size_t i = 0; i < mWatchpointListSize(&o->watchpoints); ++i) {
		if (mWatchpointListGetPointer(&o->watchpoints, i)->id == id) {
			mWatchpointListShift(&o->watchpoints, i, 1);
			return true;
		}
	}
	return false;
}

static bool _toggleBreakpoint(struct mDebuggerPlatform* platform, ssize_t id, bool status) {
	struct Oracle* o = ((struct OraclePlatform*) platform)->o;
	for (size_t i = 0; i < mBreakpointListSize(&o->breakpoints); ++i) {
		struct mBreakpoint* breakpoint = mBreakpointListGetPointer(&o->breakpoints, i);
		if (breakpoint->id == id) {
			breakpoint->disabled = !status;
			return true;
		}
	}
	for (size_t i = 0; i < mWatchpointListSize(&o->watchpoints); ++i) {
		struct mWatchpoint* watchpoint = mWatchpointListGetPointer(&o->watchpoints, i);
		if (watchpoint->id == id) {
			watchpoint->disabled = !status;
			return true;
		}
	}
	return false;
}

static void _listBreakpoints(struct mDebuggerPlatform* platform, struct mDebuggerModule* owner, struct mBreakpointList* out) {
	(void) owner;
	struct Oracle* o = ((struct OraclePlatform*) platform)->o;
	for (size_t i = 0; i < mBreakpointListSize(&o->breakpoints); ++i) {
		*mBreakpointListAppend(out) = *mBreakpointListGetPointer(&o->breakpoints, i);
	}
}

static void _listWatchpoints(struct mDebuggerPlatform* platform, struct mDebuggerModule* owner, struct mWatchpointList* out) {
	(void) owner;
	struct Oracle* o = ((struct OraclePlatform*) platform)->o;
	for (size_t i = 0; i < mWatchpointListSize(&o->watchpoints); ++i) {
		*mWatchpointListAppend(out) = *mWatchpointListGetPointer(&o->watchpoints, i);
	}
}

static void _trace(struct mDebuggerPlatform* platform, char* out, size_t* length) {
	struct Oracle* o = ((struct OraclePlatform*) platform)->o;
	snprintf(out, *length, "TRACE %08X", o->core.cpu.pc);
	*length = strlen(out);
}

static enum mStackTraceMode _getStackTraceMode(struct mDebuggerPlatform* platform) {
	return ((struct OraclePlatform*) platform)->o->stackTraceMode;
}

static void _setStackTraceMode(struct mDebuggerPlatform* platform, enum mStackTraceMode mode) {
	((struct OraclePlatform*) platform)->o->stackTraceMode = mode;
}

static bool _updateStackTrace(struct mDebuggerPlatform* platform) {
	(void) platform;
	return false;
}

/* ------------------------------------------------------------------------- */
/* Fake system commands.                                                     */

static void _printStatus(struct CLIDebuggerSystem* system) {
	struct Oracle* o = ((struct OracleSystem*) system)->o;
	o->cli.backend->printf(o->cli.backend, "STATUS PC=%08X\n", o->core.cpu.pc);
}

static void _disassemble(struct CLIDebuggerSystem* system, struct CLIDebugVector* dv) {
	struct Oracle* o = ((struct OracleSystem*) system)->o;
	uint32_t address = o->core.cpu.pc;
	if (dv && dv->type == CLIDV_INT_TYPE) {
		address = (uint32_t) dv->intValue;
	}
	o->cli.backend->printf(o->cli.backend, "DIS %08X\n", address);
}

static bool _custom(struct CLIDebuggerSystem* system) {
	(void) system;
	return true;
}

static void _fakeCommand(struct CLIDebugger* debugger, struct CLIDebugVector* dv) {
	(void) dv;
	debugger->backend->printf(debugger->backend, "FAKE\n");
}

static void _fakePlatformCommand(struct CLIDebugger* debugger, struct CLIDebugVector* dv) {
	(void) dv;
	debugger->backend->printf(debugger->backend, "PFAKE\n");
}

static struct CLIDebuggerCommandSummary _systemCommands[] = {
	{ "fake", _fakeCommand, "I", "Fake system command" },
	{ 0, 0, 0, 0 }
};

static struct CLIDebuggerCommandAlias _systemAliases[] = {
	{ "f", "fake" },
	{ 0, 0 }
};

static struct CLIDebuggerCommandSummary _platformCommands[] = {
	{ "pfake", _fakePlatformCommand, "", "Fake platform command" },
	{ 0, 0, 0, 0 }
};

static struct CLIDebuggerCommandAlias _platformAliases[] = {
	{ "pf", "pfake" },
	{ 0, 0 }
};

/* ------------------------------------------------------------------------- */
/* Fake backend.                                                             */

static void _backendInit(struct CLIDebuggerBackend* backend) {
	(void) backend;
}

static void _backendDeinit(struct CLIDebuggerBackend* backend) {
	(void) backend;
}

static void _backendPrintf(struct CLIDebuggerBackend* backend, const char* format, ...) {
	struct Oracle* o = ((struct OracleBackend*) backend)->o;
	va_list args;
	va_start(args, format);
	size_t remaining = sizeof(o->output) - o->outputLen;
	int written = vsnprintf(o->output + o->outputLen, remaining, format, args);
	va_end(args);
	if (written > 0) {
		o->outputLen += (size_t) written;
		if (o->outputLen >= sizeof(o->output)) {
			o->outputLen = sizeof(o->output) - 1;
		}
	}
}

static int _backendPoll(struct CLIDebuggerBackend* backend, int32_t timeoutMs) {
	(void) timeoutMs;
	struct Oracle* o = ((struct OracleBackend*) backend)->o;
	return o->inputIndex < o->inputCount ? 1 : 0;
}

static const char* _backendReadLine(struct CLIDebuggerBackend* backend, size_t* len) {
	struct Oracle* o = ((struct OracleBackend*) backend)->o;
	if (o->inputIndex >= o->inputCount) {
		*len = 0;
		return NULL;
	}
	strncpy(o->currentLine, o->input[o->inputIndex++], sizeof(o->currentLine) - 1);
	o->currentLine[sizeof(o->currentLine) - 1] = '\0';
	*len = strlen(o->currentLine);
	if (*len == 0) {
		o->currentLine[0] = '\n';
		o->currentLine[1] = '\0';
		*len = 1;
	}
	return o->currentLine;
}

static void _backendLineAppend(struct CLIDebuggerBackend* backend, const char* line) {
	struct Oracle* o = ((struct OracleBackend*) backend)->o;
	size_t length = strlen(line);
	if (o->appendsLen + length < sizeof(o->appends)) {
		memcpy(o->appends + o->appendsLen, line, length);
		o->appendsLen += length;
		o->appends[o->appendsLen] = '\0';
	}
}

static const char* _backendHistoryLast(struct CLIDebuggerBackend* backend, size_t* len) {
	struct Oracle* o = ((struct OracleBackend*) backend)->o;
	if (o->historyCount == 0) {
		*len = 0;
		return NULL;
	}
	const char* line = o->history[o->historyCount - 1];
	*len = strlen(line);
	return line;
}

static void _backendHistoryAppend(struct CLIDebuggerBackend* backend, const char* line) {
	struct Oracle* o = ((struct OracleBackend*) backend)->o;
	if (o->historyCount >= ORACLE_HISTORY_MAX) {
		return;
	}
	strncpy(o->history[o->historyCount], line, ORACLE_LINE_SIZE - 1);
	o->history[o->historyCount][ORACLE_LINE_SIZE - 1] = '\0';
	++o->historyCount;
}

/* ------------------------------------------------------------------------- */
/* Oracle construction shared by the protocol.                               */

static struct Oracle* _newOracle(void) {
	struct Oracle* o = calloc(1, sizeof(*o));
	o->symbols = mDebuggerSymbolTableCreate();
	mBreakpointListInit(&o->breakpoints, 0);
	mWatchpointListInit(&o->watchpoints, 0);
	o->nextId = 0;
	o->stackTraceSupported = true;
	o->stackTraceMode = STACK_TRACE_DISABLED;

	for (size_t i = 0; i < sizeof(o->core.mem); ++i) {
		o->core.mem[i] = (uint8_t) (i * 7 + (i >> 8) + 3);
	}
	o->core.cpu.regs[0] = 1;
	o->core.cpu.regs[1] = 2;
	o->core.cpu.regs[2] = 3;
	o->core.cpu.regs[3] = 4;
	o->core.cpu.pc = 0x08000000;

	o->core.relativeCycles = 0;
	o->core.nextEvent = 0;
	o->core.timing.relativeCycles = &o->core.relativeCycles;
	o->core.timing.nextEvent = &o->core.nextEvent;
	o->core.timing.masterCycles = 50;
	o->core.events[0].name = "VBlank";
	o->core.events[0].when = 150;
	o->core.events[0].next = &o->core.events[1];
	o->core.events[1].name = "Timer";
	o->core.events[1].when = 250;
	o->core.events[1].next = NULL;
	o->core.timing.root = &o->core.events[0];

	o->core.d.cpu = &o->core.cpu;
	o->core.d.timing = &o->core.timing;
	o->core.d.symbolTable = o->symbols;
	o->core.d.busRead8 = _busRead8;
	o->core.d.busRead16 = _busRead16;
	o->core.d.busRead32 = _busRead32;
	o->core.d.rawRead8 = _rawRead8;
	o->core.d.rawRead16 = _rawRead16;
	o->core.d.rawRead32 = _rawRead32;
	o->core.d.busWrite8 = _busWrite8;
	o->core.d.busWrite16 = _busWrite16;
	o->core.d.busWrite32 = _busWrite32;
	o->core.d.rawWrite8 = _rawWrite8;
	o->core.d.rawWrite16 = _rawWrite16;
	o->core.d.rawWrite32 = _rawWrite32;
	o->core.d.writeRegister = _writeRegister;
	o->core.d.readRegister = _readRegister;
	o->core.d.lookupIdentifier = _lookupIdentifier;
	o->core.d.step = _step;
	o->core.d.reset = _reset;

	o->platform.o = o;
	o->platform.d.setBreakpoint = _setBreakpoint;
	o->platform.d.setWatchpoint = _setWatchpoint;
	o->platform.d.clearBreakpoint = _clearBreakpoint;
	o->platform.d.toggleBreakpoint = _toggleBreakpoint;
	o->platform.d.listBreakpoints = _listBreakpoints;
	o->platform.d.listWatchpoints = _listWatchpoints;
	o->platform.d.trace = _trace;
	o->platform.d.getStackTraceMode = _getStackTraceMode;
	o->platform.d.setStackTraceMode = _setStackTraceMode;
	o->platform.d.updateStackTrace = _updateStackTrace;

	o->system.o = o;
	o->system.d.name = "Fake";
	o->system.d.platformName = "FakePlatform";
	o->system.d.commands = _systemCommands;
	o->system.d.commandAliases = _systemAliases;
	o->system.d.platformCommands = _platformCommands;
	o->system.d.platformCommandAliases = _platformAliases;
	o->system.d.printStatus = _printStatus;
	o->system.d.disassemble = _disassemble;
	o->system.d.custom = _custom;

	o->backend.o = o;
	o->backend.d.init = _backendInit;
	o->backend.d.deinit = _backendDeinit;
	o->backend.d.printf = _backendPrintf;
	o->backend.d.poll = _backendPoll;
	o->backend.d.readline = _backendReadLine;
	o->backend.d.lineAppend = _backendLineAppend;
	o->backend.d.historyLast = _backendHistoryLast;
	o->backend.d.historyAppend = _backendHistoryAppend;

	o->debugger.core = &o->core.d;
	o->debugger.platform = &o->platform.d;
	o->debugger.state = DEBUGGER_RUNNING;
	mStackTraceInit(&o->debugger.stackTrace, 0);

	CLIDebuggerCreate(&o->cli);
	o->cli.d.p = &o->debugger;
	CLIDebuggerAttachSystem(&o->cli, &o->system.d);
	CLIDebuggerAttachBackend(&o->cli, &o->backend.d);

	return o;
}

static void oracle_free(struct Oracle* o) {
	mDebuggerSymbolTableDestroy(o->symbols);
	mBreakpointListDeinit(&o->breakpoints);
	mWatchpointListDeinit(&o->watchpoints);
	mStackTraceDeinit(&o->debugger.stackTrace);
	free(o);
}

static void oracle_push_frame(struct Oracle* o, uint32_t call, uint32_t entry, int interrupt) {
	struct mStackFrame* frame = mStackTracePushSegmented(&o->debugger.stackTrace, -1, call, -1, entry, -1, 0, NULL);
	frame->interrupt = interrupt != 0;
}

static void oracle_queue(struct Oracle* o, const char* line) {
	if (o->inputCount >= ORACLE_INPUT_MAX) {
		return;
	}
	strncpy(o->input[o->inputCount], line, ORACLE_LINE_SIZE - 1);
	o->input[o->inputCount][ORACLE_LINE_SIZE - 1] = '\0';
	++o->inputCount;
}

static void oracle_pause(struct Oracle* o) {
	o->cli.d.isPaused = true;
}

static void oracle_run_paused(struct Oracle* o, int32_t timeoutMs) {
	o->cli.d.paused(&o->cli.d, timeoutMs);
}

static void oracle_enter_breakpoint_none(struct Oracle* o) {
	o->cli.d.isPaused = true;
	o->cli.d.entered(&o->cli.d, DEBUGGER_ENTER_BREAKPOINT, NULL);
}

static void oracle_enter_breakpoint(struct Oracle* o, uint32_t address, int64_t pointId) {
	struct mDebuggerEntryInfo info = {0};
	info.address = address;
	info.pointId = (ssize_t) pointId;
	o->cli.d.isPaused = true;
	o->cli.d.entered(&o->cli.d, DEBUGGER_ENTER_BREAKPOINT, &info);
}

static void oracle_enter_watchpoint_none(struct Oracle* o) {
	o->cli.d.isPaused = true;
	o->cli.d.entered(&o->cli.d, DEBUGGER_ENTER_WATCHPOINT, NULL);
}

static void oracle_enter_watchpoint(struct Oracle* o, uint32_t address, int64_t pointId, uint32_t oldValue, uint32_t newValue, uint32_t accessType) {
	struct mDebuggerEntryInfo info = {0};
	info.address = address;
	info.pointId = (ssize_t) pointId;
	info.type.wp.oldValue = oldValue;
	info.type.wp.newValue = newValue;
	info.type.wp.accessType = (enum mWatchpointType) accessType;
	info.type.wp.watchType = (enum mWatchpointType) accessType;
	o->cli.d.isPaused = true;
	o->cli.d.entered(&o->cli.d, DEBUGGER_ENTER_WATCHPOINT, &info);
}

static void oracle_enter_illegal(struct Oracle* o, uint32_t address, uint32_t opcode) {
	struct mDebuggerEntryInfo info = {0};
	info.address = address;
	info.type.bp.opcode = opcode;
	o->cli.d.isPaused = true;
	o->cli.d.entered(&o->cli.d, DEBUGGER_ENTER_ILLEGAL_OP, &info);
}

static void oracle_enter_stack(struct Oracle* o, uint32_t address, int32_t traceType) {
	struct mDebuggerEntryInfo info = {0};
	info.address = address;
	info.type.st.traceType = (enum mStackTraceMode) traceType;
	o->cli.d.isPaused = true;
	o->cli.d.entered(&o->cli.d, DEBUGGER_ENTER_STACK, &info);
}

/* ------------------------------------------------------------------------- */
/* Request/response protocol for the Rust differential tests.                */

static void _writeResponse(const char* data, size_t length) {
	fprintf(stdout, "%zu\n", length);
	fwrite(data, 1, length, stdout);
	fflush(stdout);
}

static void _respondOutput(struct Oracle* o) {
	_writeResponse(o->output, o->outputLen);
	o->outputLen = 0;
	o->output[0] = '\0';
}

static char* _argument(char* line) {
	char* space = strchr(line, ' ');
	return space ? space + 1 : line + strlen(line);
}

int main(void) {
#ifdef _WIN32
	_setmode(_fileno(stdout), _O_BINARY);
#endif
	struct Oracle* o = _newOracle();
	char line[4096];
	while (fgets(line, sizeof(line), stdin)) {
		size_t length = strlen(line);
		while (length && (line[length - 1] == '\n' || line[length - 1] == '\r')) {
			line[--length] = '\0';
		}
		if (strncmp(line, "@cmd", 4) == 0) {
			const char* command = line[4] == ' ' ? line + 5 : line + 4;
			CLIDebuggerRunCommand(&o->cli, command, strlen(command));
			_respondOutput(o);
		} else if (strncmp(line, "@tab", 4) == 0) {
			const char* token = line[4] == ' ' ? line + 5 : line + 4;
			char response[ORACLE_APPEND_SIZE + 8];
			int result = CLIDebuggerTabComplete(&o->cli, token, true, strlen(token)) ? 1 : 0;
			size_t used = (size_t) snprintf(response, sizeof(response), "%d ", result);
			for (size_t i = 0; i < o->appendsLen && used + 2 < sizeof(response); ++i) {
				used += (size_t) snprintf(response + used, sizeof(response) - used, "%02X", (unsigned char) o->appends[i]);
			}
			o->appendsLen = 0;
			o->appends[0] = '\0';
			_writeResponse(response, used);
		} else if (strcmp(line, "@state") == 0) {
			char response[128];
			struct mStackFrame* frame = mStackTraceGetFrame(&o->debugger.stackTrace, 0);
			int breakWhenFinished = frame && frame->breakWhenFinished;
			int used = snprintf(response, sizeof(response), "STATE %zu %zu %08X %d %d\n",
			                   mBreakpointListSize(&o->breakpoints),
			                   mWatchpointListSize(&o->watchpoints),
			                   o->core.cpu.pc,
			                   mDebuggerIsShutdown(&o->debugger) ? 1 : 0,
			                   breakWhenFinished ? 1 : 0);
			_writeResponse(response, (size_t) used);
		} else if (strcmp(line, "@new") == 0) {
			oracle_free(o);
			o = _newOracle();
			_writeResponse("", 0);
		} else if (strncmp(line, "@setup", 6) == 0) {
			char* args = _argument(line);
			int noWatchpoints = 0;
			int noStackTrace = 0;
			sscanf(args, "%d %d", &noWatchpoints, &noStackTrace);
			if (noWatchpoints) {
				o->platform.d.setWatchpoint = NULL;
			}
			if (noStackTrace) {
				o->stackTraceSupported = false;
				o->platform.d.getStackTraceMode = NULL;
				o->platform.d.setStackTraceMode = NULL;
				o->platform.d.updateStackTrace = NULL;
			}
			_writeResponse("", 0);
		} else if (strcmp(line, "@frames") == 0) {
			oracle_push_frame(o, 0x900, 0x1000, 0);
			oracle_push_frame(o, 0x1010, 0x2000, 0);
			_writeResponse("", 0);
		} else if (strncmp(line, "@frame", 6) == 0) {
			char* args = _argument(line);
			unsigned call = 0;
			unsigned entry = 0;
			int interrupt = 0;
			sscanf(args, "%x %x %d", &call, &entry, &interrupt);
			oracle_push_frame(o, call, entry, interrupt);
			_writeResponse("", 0);
		} else if (strcmp(line, "@enter-breakpoint-none") == 0) {
			oracle_enter_breakpoint_none(o);
			_respondOutput(o);
		} else if (strncmp(line, "@enter-breakpoint", 17) == 0) {
			char* args = _argument(line);
			unsigned address = 0;
			long long pointId = 0;
			sscanf(args, "%x %lld", &address, &pointId);
			oracle_enter_breakpoint(o, address, (int64_t) pointId);
			_respondOutput(o);
		} else if (strcmp(line, "@enter-watchpoint-none") == 0) {
			oracle_enter_watchpoint_none(o);
			_respondOutput(o);
		} else if (strncmp(line, "@enter-watchpoint", 17) == 0) {
			char* args = _argument(line);
			unsigned address = 0;
			long long pointId = 0;
			unsigned oldValue = 0;
			unsigned newValue = 0;
			unsigned accessType = 0;
			sscanf(args, "%x %lld %x %x %x", &address, &pointId, &oldValue, &newValue, &accessType);
			oracle_enter_watchpoint(o, address, (int64_t) pointId, oldValue, newValue, accessType);
			_respondOutput(o);
		} else if (strncmp(line, "@enter-illegal", 14) == 0) {
			char* args = _argument(line);
			unsigned address = 0;
			unsigned opcode = 0;
			sscanf(args, "%x %x", &address, &opcode);
			oracle_enter_illegal(o, address, opcode);
			_respondOutput(o);
		} else if (strncmp(line, "@enter-stack", 12) == 0) {
			char* args = _argument(line);
			unsigned address = 0;
			int traceType = 0;
			sscanf(args, "%x %d", &address, &traceType);
			oracle_enter_stack(o, address, traceType);
			_respondOutput(o);
		} else if (strncmp(line, "@queue", 6) == 0) {
			oracle_queue(o, line[6] == ' ' ? line + 7 : line + 6);
			_writeResponse("", 0);
		} else if (strncmp(line, "@run-session", 12) == 0) {
			char* args = _argument(line);
			int timeout = 0;
			sscanf(args, "%d", &timeout);
			oracle_pause(o);
			oracle_run_paused(o, timeout);
			_respondOutput(o);
		} else if (strcmp(line, "@quit") == 0) {
			break;
		} else {
			_writeResponse("", 0);
		}
	}
	oracle_free(o);
	return 0;
}
