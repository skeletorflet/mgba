/* Test oracle: links the four C debugger tools against synthetic core/debugger
 * implementations. */

#include <mgba/internal/debugger/access-logger.h>
#include <mgba/internal/debugger/parser.h>
#include <mgba/internal/debugger/stack-trace.h>
#include <mgba/internal/debugger/symbols.h>

#include <mgba/core/core.h>
#include <mgba/core/interface.h>
#include <mgba/debugger/debugger.h>
#include <mgba-util/hash.h>
#include <mgba-util/string.h>
#include <mgba-util/table.h>
#include <mgba-util/vfs.h>

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int _mLOG_CAT_DEBUGGER;

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

void mDebuggerModuleSetNeedsCallback(struct mDebuggerModule* debugger) {
	debugger->needsCallback = true;
}

void mDebuggerModuleClearNeedsCallback(struct mDebuggerModule* debugger) {
	debugger->needsCallback = false;
}

/* VFileMemChunk points `readline` at this function, which normally lives in
 * src/util/vfs.c. Only the memory VFS is linked here, so provide it. */
ssize_t VFileReadline(struct VFile* vf, char* buffer, size_t size) {
	size_t bytesRead = 0;
	while (bytesRead < size - 1) {
		ssize_t newRead = vf->read(vf, &buffer[bytesRead], 1);
		if (newRead <= 0) {
			break;
		}
		bytesRead += (size_t) newRead;
		if (buffer[bytesRead - (size_t) newRead] == '\n') {
			break;
		}
	}
	buffer[bytesRead] = '\0';
	return (ssize_t) bytesRead;
}

/* ------------------------------------------------------------------------- */
/* Parser                                                                    */

#define ORACLE_MAX_IDENTIFIERS 32
#define ORACLE_NAME_SIZE 64

struct OracleIdentifier {
	char name[ORACLE_NAME_SIZE];
	int32_t value;
	int segment;
};

struct OracleParser {
	struct mDebugger d;
	struct mCore core;
	struct mDebuggerPlatform platform;
	struct OracleIdentifier identifiers[ORACLE_MAX_IDENTIFIERS];
	int nIdentifiers;
};

static uint32_t _oracleRead(uint32_t address, int segment, int bus) {
	uint32_t salted = (uint32_t) (segment + 1);
	return (address * 7u + salted * 13u + (bus ? 0x5Au : 0xA5u) + (address >> 8)) & 0xFFu;
}

static uint32_t _oracleBusRead8(struct mCore* core, uint32_t address) {
	(void) core;
	return _oracleRead(address, -1, 1);
}

static uint32_t _oracleRawRead8(struct mCore* core, uint32_t address, int segment) {
	(void) core;
	return _oracleRead(address, segment, 0);
}

bool mDebuggerLookupIdentifier(struct mDebugger* debugger, const char* name, int32_t* value, int* segment) {
	struct OracleParser* parser = (struct OracleParser*) debugger;
	*segment = -1;
	int i;
	for (i = 0; i < parser->nIdentifiers; ++i) {
		if (strcmp(parser->identifiers[i].name, name) == 0) {
			*value = parser->identifiers[i].value;
			*segment = parser->identifiers[i].segment;
			return true;
		}
	}
	return false;
}

void* oracle_parser_new(void) {
	struct OracleParser* parser = calloc(1, sizeof(*parser));
	parser->d.core = &parser->core;
	parser->d.platform = &parser->platform;
	parser->core.busRead8 = _oracleBusRead8;
	parser->core.rawRead8 = _oracleRawRead8;
	return parser;
}

void oracle_parser_free(void* handle) {
	free(handle);
}

void oracle_parser_add_identifier(void* handle, const char* name, int32_t value, int segment) {
	struct OracleParser* parser = handle;
	if (parser->nIdentifiers >= ORACLE_MAX_IDENTIFIERS) {
		return;
	}
	struct OracleIdentifier* identifier = &parser->identifiers[parser->nIdentifiers++];
	strncpy(identifier->name, name, ORACLE_NAME_SIZE - 1);
	identifier->name[ORACLE_NAME_SIZE - 1] = '\0';
	identifier->value = value;
	identifier->segment = segment;
}

void oracle_parser_clear_identifiers(void* handle) {
	struct OracleParser* parser = handle;
	parser->nIdentifiers = 0;
}

/*
 * out_types[i] receives enum TokenType, out_values[i] the token's uint or
 * operator value, and identifiers are copied to idents + i * identStride.
 * Returns the total token count.
 */
int oracle_lex(const char* string, int length, int emptyEol, int* outTypes, uint32_t* outValues,
               char* idents, size_t identStride, int maxTokens, int* adjusted) {
	struct LexVector lv;
	LexVectorInit(&lv, 0);
	const char* eol = emptyEol ? "" : NULL;
	*adjusted = (int) lexExpression(&lv, string, (size_t) length, eol);
	size_t count = LexVectorSize(&lv);
	size_t i;
	for (i = 0; i < count && (int) i < maxTokens; ++i) {
		struct Token* token = LexVectorGetPointer(&lv, i);
		outTypes[i] = (int) token->type;
		outValues[i] = 0;
		switch (token->type) {
		case TOKEN_UINT_TYPE:
		case TOKEN_SEGMENT_TYPE:
			outValues[i] = token->uintValue;
			break;
		case TOKEN_OPERATOR_TYPE:
			outValues[i] = (uint32_t) token->operatorValue;
			break;
		case TOKEN_IDENTIFIER_TYPE:
			if (idents && identStride) {
				char* out = idents + (size_t) i * identStride;
				strncpy(out, token->identifierValue, identStride - 1);
				out[identStride - 1] = '\0';
			}
			break;
		default:
			break;
		}
	}
	lexFree(&lv);
	LexVectorDeinit(&lv);
	return (int) count;
}

int oracle_parse_eval(void* handle, const char* string, int length, int emptyEol, int* parsed,
                      int32_t* value, int* segment) {
	struct OracleParser* parser = handle;
	struct LexVector lv;
	LexVectorInit(&lv, 0);
	const char* eol = emptyEol ? "" : NULL;
	lexExpression(&lv, string, (size_t) length, eol);

	struct ParseTree* tree = malloc(sizeof(*tree));
	bool ok = parseLexedExpression(tree, &lv);
	*parsed = ok ? 1 : 0;
	if (ok) {
		int32_t result = 0;
		int resultSegment = -1;
		ok = mDebuggerEvaluateParseTree(&parser->d, tree, &result, &resultSegment);
		if (ok) {
			*value = result;
			*segment = resultSegment;
		}
	}
	parseFree(tree);
	lexFree(&lv);
	LexVectorDeinit(&lv);
	return ok ? 1 : 0;
}

/*
 * Preorder dump of the parsed tree. Each visited node writes its token type,
 * uint/operator value and identifier bytes. Returns the number of nodes.
 */
static void _dumpTree(struct ParseTree* tree, int* types, uint32_t* values, char* idents,
                      size_t identStride, int max, int* count) {
	if (!tree || *count >= max) {
		return;
	}
	int i = (*count)++;
	types[i] = (int) tree->token.type;
	values[i] = 0;
	switch (tree->token.type) {
	case TOKEN_UINT_TYPE:
		values[i] = tree->token.uintValue;
		break;
	case TOKEN_SEGMENT_TYPE:
		// The C parser sets only the node's type; its uintValue is uninitialized.
		values[i] = 0;
		break;
	case TOKEN_OPERATOR_TYPE:
		values[i] = (uint32_t) tree->token.operatorValue;
		break;
	case TOKEN_IDENTIFIER_TYPE:
		if (idents && identStride) {
			char* out = idents + (size_t) i * identStride;
			strncpy(out, tree->token.identifierValue, identStride - 1);
			out[identStride - 1] = '\0';
		}
		break;
	default:
		break;
	}
	_dumpTree(tree->lhs, types, values, idents, identStride, max, count);
	_dumpTree(tree->rhs, types, values, idents, identStride, max, count);
}

int oracle_tree_dump(const char* string, int length, int emptyEol, int* types, uint32_t* values,
                     char* idents, size_t identStride, int max) {
	struct LexVector lv;
	LexVectorInit(&lv, 0);
	const char* eol = emptyEol ? "" : NULL;
	lexExpression(&lv, string, (size_t) length, eol);
	struct ParseTree* tree = malloc(sizeof(*tree));
	bool ok = parseLexedExpression(tree, &lv);
	int count = 0;
	if (ok) {
		_dumpTree(tree, types, values, idents, identStride, max, &count);
	} else {
		count = -1;
	}
	parseFree(tree);
	lexFree(&lv);
	LexVectorDeinit(&lv);
	return count;
}

/* ------------------------------------------------------------------------- */
/* Symbols                                                                   */

struct OracleSymbols {
	struct mDebuggerSymbols* st;
};

void* oracle_symbols_new(void) {
	struct OracleSymbols* symbols = malloc(sizeof(*symbols));
	symbols->st = mDebuggerSymbolTableCreate();
	return symbols;
}

void oracle_symbols_free(void* handle) {
	struct OracleSymbols* symbols = handle;
	mDebuggerSymbolTableDestroy(symbols->st);
	free(symbols);
}

void oracle_symbols_add(void* handle, const char* name, int32_t value, int segment) {
	struct OracleSymbols* symbols = handle;
	mDebuggerSymbolAdd(symbols->st, name, value, segment);
}

int oracle_symbols_lookup(void* handle, const char* name, int32_t* value, int* segment) {
	struct OracleSymbols* symbols = handle;
	return mDebuggerSymbolLookup(symbols->st, name, value, segment) ? 1 : 0;
}

const char* oracle_symbols_reverse(void* handle, int32_t value, int segment) {
	struct OracleSymbols* symbols = handle;
	return mDebuggerSymbolReverseLookup(symbols->st, value, segment);
}

void oracle_symbols_remove(void* handle, const char* name) {
	struct OracleSymbols* symbols = handle;
	mDebuggerSymbolRemove(symbols->st, name);
}

void oracle_symbols_load(void* handle, const uint8_t* data, size_t length) {
	struct OracleSymbols* symbols = handle;
	struct VFile* vf = VFileMemChunk(data, length);
	if (!vf) {
		return;
	}
	mDebuggerLoadARMIPSSymbols(symbols->st, vf);
	vf->close(vf);
}

/* ------------------------------------------------------------------------- */
/* Stack traces                                                              */

struct OracleStackTrace {
	struct mStackTrace stack;
};

static void _oracleFormatRegisters(struct mStackFrame* frame, char* out, size_t* length) {
	snprintf(out, *length, "sp=%08X", frame->frameBaseAddress);
	*length = strlen(out);
}

void* oracle_stack_new(size_t registersSize) {
	struct OracleStackTrace* stack = malloc(sizeof(*stack));
	mStackTraceInit(&stack->stack, registersSize);
	return stack;
}

void oracle_stack_free(void* handle) {
	struct OracleStackTrace* stack = handle;
	mStackTraceDeinit(&stack->stack);
	free(stack);
}

void oracle_stack_set_formatter(void* handle, int enabled) {
	struct OracleStackTrace* stack = handle;
	stack->stack.formatRegisters = enabled ? _oracleFormatRegisters : NULL;
}

size_t oracle_stack_depth(void* handle) {
	struct OracleStackTrace* stack = handle;
	return mStackTraceGetDepth(&stack->stack);
}

void oracle_stack_push(void* handle, uint32_t pc, uint32_t destAddress, uint32_t sp, const uint8_t* regs) {
	struct OracleStackTrace* stack = handle;
	mStackTracePush(&stack->stack, pc, destAddress, sp, (void*) regs);
}

void oracle_stack_push_segmented(void* handle, int pcSegment, uint32_t pc, int destSegment,
                                 uint32_t destAddress, int spSegment, uint32_t sp,
                                 const uint8_t* regs) {
	struct OracleStackTrace* stack = handle;
	mStackTracePushSegmented(&stack->stack, pcSegment, pc, destSegment, destAddress, spSegment, sp,
	                         (void*) regs);
}

void oracle_stack_pop(void* handle) {
	struct OracleStackTrace* stack = handle;
	mStackTracePop(&stack->stack);
}

void oracle_stack_clear(void* handle) {
	struct OracleStackTrace* stack = handle;
	mStackTraceClear(&stack->stack);
}

/* fields: 0 callSegment, 1 callAddress, 2 entrySegment, 3 entryAddress,
 * 4 frameBaseSegment, 5 frameBaseAddress. Returns whether the frame exists. */
int oracle_stack_frame(void* handle, uint32_t frame, uint32_t* fields, uint8_t* regs,
                       size_t regsCapacity) {
	struct OracleStackTrace* stack = handle;
	struct mStackFrame* stackFrame = mStackTraceGetFrame(&stack->stack, frame);
	if (!stackFrame) {
		return 0;
	}
	fields[0] = (uint32_t) stackFrame->callSegment;
	fields[1] = stackFrame->callAddress;
	fields[2] = (uint32_t) stackFrame->entrySegment;
	fields[3] = stackFrame->entryAddress;
	fields[4] = (uint32_t) stackFrame->frameBaseSegment;
	fields[5] = stackFrame->frameBaseAddress;
	if (regs && regsCapacity) {
		size_t copy = stack->stack.registersSize;
		if (copy > regsCapacity) {
			copy = regsCapacity;
		}
		memcpy(regs, stackFrame->regs, copy);
	}
	return 1;
}

void oracle_stack_format(void* handle, void* symbolsHandle, uint32_t frame, char* out,
                         size_t* length) {
	struct OracleStackTrace* stack = handle;
	struct OracleSymbols* symbols = symbolsHandle;
	mStackTraceFormatFrame(&stack->stack, symbols->st, frame, out, length);
}

/* ------------------------------------------------------------------------- */
/* Access logger                                                             */

#define ORACLE_MAX_BLOCKS 24

struct OracleAccess {
	struct mDebuggerAccessLogger logger;
	struct mCore core;
	struct mDebugger debugger;
	struct mDebuggerPlatform platform;
	struct mCoreMemoryBlock blocks[ORACLE_MAX_BLOCKS];
	char names[ORACLE_MAX_BLOCKS][ORACLE_NAME_SIZE];
	int nBlocks;
	int nextWatchpoint;
	int rejectWatchpoints;
	int watchpointSets;
	int watchpointClears;
	struct mDebuggerInstructionInfo pending;
};

static struct OracleAccess* _oracleAccessFromPlatform(struct mDebuggerPlatform* platform) {
	struct mDebugger* debugger = platform->p;
	return (struct OracleAccess*) ((uintptr_t) debugger - offsetof(struct OracleAccess, debugger));
}

static enum mPlatform _oraclePlatform(const struct mCore* core) {
	(void) core;
	return mPLATFORM_GBA;
}

static size_t _oracleListBlocks(const struct mCore* core, const struct mCoreMemoryBlock** blocks) {
	struct OracleAccess* access =
		(struct OracleAccess*) ((uintptr_t) core - offsetof(struct OracleAccess, core));
	*blocks = access->blocks;
	return (size_t) access->nBlocks;
}

static ssize_t _oracleSetWatchpoint(struct mDebuggerPlatform* platform, struct mDebuggerModule* module,
                                    const struct mWatchpoint* watchpoint) {
	(void) module;
	(void) watchpoint;
	struct OracleAccess* access = _oracleAccessFromPlatform(platform);
	if (access->rejectWatchpoints) {
		return -1;
	}
	++access->watchpointSets;
	return access->nextWatchpoint++;
}

static bool _oracleClearBreakpoint(struct mDebuggerPlatform* platform, ssize_t id) {
	(void) id;
	struct OracleAccess* access = _oracleAccessFromPlatform(platform);
	++access->watchpointClears;
	return true;
}

static void _oracleNextInstructionInfo(struct mDebuggerPlatform* platform,
                                       struct mDebuggerInstructionInfo* info) {
	struct OracleAccess* access = _oracleAccessFromPlatform(platform);
	*info = access->pending;
}

void* oracle_access_new(void) {
	struct OracleAccess* access = calloc(1, sizeof(*access));
	mDebuggerAccessLoggerInit(&access->logger);
	access->logger.d.p = &access->debugger;
	access->debugger.core = &access->core;
	access->debugger.platform = &access->platform;

	access->core.platform = _oraclePlatform;
	access->core.listMemoryBlocks = _oracleListBlocks;
	access->core.rawRead8 = _oracleRawRead8;

	access->platform.p = &access->debugger;
	access->platform.setWatchpoint = _oracleSetWatchpoint;
	access->platform.clearBreakpoint = _oracleClearBreakpoint;
	access->platform.nextInstructionInfo = _oracleNextInstructionInfo;
	access->nextWatchpoint = 1;
	return access;
}

void oracle_access_free(void* handle) {
	struct OracleAccess* access = handle;
	mDebuggerAccessLoggerDeinit(&access->logger);
	free(handle);
}

int oracle_access_open(void* handle, const uint8_t* data, size_t length, int mode) {
	struct OracleAccess* access = handle;
	struct VFile* vf = VFileMemChunk(data, length);
	bool loaded = mDebuggerAccessLoggerOpen(&access->logger, vf, mode);
	if (!loaded && !access->logger.backing) {
		vf->close(vf);
	}
	return loaded ? 1 : 0;
}

void oracle_access_start(void* handle) {
	struct OracleAccess* access = handle;
	mDebuggerAccessLoggerStart(&access->logger);
}

void oracle_access_stop(void* handle) {
	struct OracleAccess* access = handle;
	mDebuggerAccessLoggerStop(&access->logger);
}

void oracle_access_set_block(void* handle, int index, size_t id, const char* name, uint32_t start,
                             uint32_t end, uint32_t size, uint32_t flags, uint32_t segmentStart) {
	struct OracleAccess* access = handle;
	if (index < 0 || index >= ORACLE_MAX_BLOCKS) {
		return;
	}
	struct mCoreMemoryBlock* block = &access->blocks[index];
	strncpy(access->names[index], name, ORACLE_NAME_SIZE - 1);
	access->names[index][ORACLE_NAME_SIZE - 1] = '\0';
	block->id = id;
	block->internalName = access->names[index];
	block->shortName = access->names[index];
	block->longName = access->names[index];
	block->start = start;
	block->end = end;
	block->size = size;
	block->flags = flags;
	block->segmentStart = segmentStart;
	if (index + 1 > access->nBlocks) {
		access->nBlocks = index + 1;
	}
}

int oracle_access_watch_id(void* handle, size_t id, uint64_t flags) {
	struct OracleAccess* access = handle;
	return mDebuggerAccessLoggerWatchMemoryBlockId(&access->logger, id,
	                                               (mDebuggerAccessLogRegionFlags) flags);
}

int oracle_access_watch_name(void* handle, const char* name, uint64_t flags) {
	struct OracleAccess* access = handle;
	return mDebuggerAccessLoggerWatchMemoryBlockName(&access->logger, name,
	                                                 (mDebuggerAccessLogRegionFlags) flags);
}

size_t oracle_access_file(void* handle, uint8_t* out, size_t capacity) {
	struct OracleAccess* access = handle;
	struct VFile* vf = access->logger.backing;
	if (!vf) {
		return 0;
	}
	ssize_t size = vf->size(vf);
	if (size < 0) {
		return 0;
	}
	void* memory = vf->map(vf, (size_t) size, MAP_READ);
	if (!memory) {
		return 0;
	}
	size_t copy = (size_t) size;
	if (copy > capacity) {
		copy = capacity;
	}
	memcpy(out, memory, copy);
	return (size_t) size;
}

int oracle_access_region_count(void* handle) {
	struct OracleAccess* access = handle;
	return (int) mDebuggerAccessLogRegionListSize(&access->logger.regions);
}

/* fields: start, end, size, segmentStart, watchpoint, hasBlock, hasBlockEx */
int oracle_access_region_info(void* handle, int index, uint32_t* fields) {
	struct OracleAccess* access = handle;
	if (index < 0 || (size_t) index >= mDebuggerAccessLogRegionListSize(&access->logger.regions)) {
		return 0;
	}
	struct mDebuggerAccessLogRegion* region =
		mDebuggerAccessLogRegionListGetPointer(&access->logger.regions, (size_t) index);
	fields[0] = region->start;
	fields[1] = region->end;
	fields[2] = region->size;
	fields[3] = region->segmentStart;
	fields[4] = (uint32_t) (int32_t) region->watchpoint;
	fields[5] = region->block ? 1 : 0;
	fields[6] = region->blockEx ? 1 : 0;
	return 1;
}

int oracle_access_region_byte(void* handle, int index, size_t offset) {
	struct OracleAccess* access = handle;
	if (index < 0 || (size_t) index >= mDebuggerAccessLogRegionListSize(&access->logger.regions)) {
		return -1;
	}
	struct mDebuggerAccessLogRegion* region =
		mDebuggerAccessLogRegionListGetPointer(&access->logger.regions, (size_t) index);
	if (offset >= region->size) {
		return -1;
	}
	uint32_t value = region->block[offset];
	if (region->blockEx) {
		value |= (uint32_t) region->blockEx[offset] << 8;
	} else {
		value |= 0x10000u;
	}
	return (int) value;
}

int oracle_access_get_region(void* handle, uint32_t address, int segment, size_t* offset) {
	struct OracleAccess* access = handle;
	size_t result = 0;
	struct mDebuggerAccessLogRegion* region =
		mDebuggerAccessLoggerGetRegion(&access->logger, address, segment, &result);
	if (!region) {
		return -1;
	}
	if (offset) {
		*offset = result;
	}
	return (int) mDebuggerAccessLogRegionListIndex(&access->logger.regions, region);
}

void oracle_access_entered_watchpoint(void* handle, uint32_t address, int segment, int width,
                                      uint32_t accessType, uint32_t accessSource) {
	struct OracleAccess* access = handle;
	struct mDebuggerEntryInfo info;
	memset(&info, 0, sizeof(info));
	info.address = address;
	info.segment = segment;
	info.width = width;
	info.type.wp.accessType = (enum mWatchpointType) accessType;
	info.type.wp.accessSource = (enum mMemoryAccessSource) accessSource;
	access->logger.d.entered(&access->logger.d, DEBUGGER_ENTER_WATCHPOINT, &info);
}

void oracle_access_entered_illegal(void* handle, uint32_t address, int segment, int width) {
	struct OracleAccess* access = handle;
	struct mDebuggerEntryInfo info;
	memset(&info, 0, sizeof(info));
	info.address = address;
	info.segment = segment;
	info.width = width;
	access->logger.d.entered(&access->logger.d, DEBUGGER_ENTER_ILLEGAL_OP, &info);
}

void oracle_access_instruction(void* handle, uint32_t address, int segment, unsigned width,
                               const uint8_t* flags, const uint16_t* flagsEx) {
	struct OracleAccess* access = handle;
	memset(&access->pending, 0, sizeof(access->pending));
	access->pending.address = address;
	access->pending.segment = segment;
	access->pending.width = width;
	unsigned i;
	for (i = 0; i < width && i < INSN_LENGTH_MAX; ++i) {
		access->pending.flags[i] = (mDebuggerAccessLogFlags) flags[i];
		access->pending.flagsEx[i] = (mDebuggerAccessLogFlagsEx) flagsEx[i];
	}
	access->logger.d.custom(&access->logger.d);
}

int oracle_access_shadow(void* handle, int region, uint8_t fill, uint8_t* out, size_t capacity) {
	struct OracleAccess* access = handle;
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (!vf) {
		return -1;
	}
	bool ok = mDebuggerAccessLoggerCreateShadowFile(&access->logger, region, vf, fill);
	if (!ok) {
		vf->close(vf);
		return -1;
	}
	ssize_t size = vf->size(vf);
	void* memory = vf->map(vf, (size_t) size, MAP_READ);
	size_t copy = (size_t) size;
	if (!memory) {
		copy = 0;
	}
	if (copy > capacity) {
		copy = capacity;
	}
	if (copy && memory) {
		memcpy(out, memory, copy);
	}
	vf->close(vf);
	return (int) size;
}

void oracle_access_counts(void* handle, int* sets, int* clears) {
	struct OracleAccess* access = handle;
	*sets = access->watchpointSets;
	*clears = access->watchpointClears;
}

int oracle_access_needs_callback(void* handle) {
	struct OracleAccess* access = handle;
	return access->logger.d.needsCallback ? 1 : 0;
}

int oracle_access_mode_create(void) {
	return O_CREAT;
}

int oracle_access_mode_truncate(void) {
	return O_TRUNC;
}

int oracle_access_paused(void* handle) {
	struct OracleAccess* access = handle;
	return access->logger.d.isPaused ? 1 : 0;
}

void oracle_access_set_reject(void* handle, int reject) {
	struct OracleAccess* access = handle;
	access->rejectWatchpoints = reject;
}
