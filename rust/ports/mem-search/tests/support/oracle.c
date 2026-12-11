/* Test oracle: links the original src/core/mem-search.c against a synthetic core. */

#include <mgba/core/core.h>
#include <mgba/core/interface.h>
#include <mgba/core/mem-search.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_MAX_BLOCKS 4

struct Oracle {
	struct mCore core;
	struct mCoreMemoryBlock views[ORACLE_MAX_BLOCKS];
	uint8_t* data[ORACLE_MAX_BLOCKS];
	size_t capacity[ORACLE_MAX_BLOCKS];
	size_t nBlocks;
	int present[ORACLE_MAX_BLOCKS];
	struct mCoreMemorySearchResults results;
};

static struct Oracle* _oracle(struct mCore* core) {
	return (struct Oracle*) core;
}

static const struct Oracle* _constOracle(const struct mCore* core) {
	return (const struct Oracle*) core;
}

static size_t _listBlocks(const struct mCore* core, const struct mCoreMemoryBlock** blocks) {
	const struct Oracle* oracle = _constOracle(core);
	*blocks = oracle->views;
	return oracle->nBlocks;
}

static void* _getBlock(struct mCore* core, size_t id, size_t* sizeOut) {
	struct Oracle* oracle = _oracle(core);
	size_t i;
	for (i = 0; i < oracle->nBlocks; ++i) {
		if (oracle->views[i].id == id && oracle->present[i]) {
			*sizeOut = oracle->capacity[i];
			return oracle->data[i];
		}
	}
	return NULL;
}

static uint32_t _readN(struct Oracle* oracle, uint32_t address, int bytes) {
	size_t i;
	for (i = 0; i < oracle->nBlocks; ++i) {
		if (address < oracle->views[i].start || address >= oracle->views[i].end) {
			continue;
		}
		if (!oracle->present[i]) {
			return 0;
		}
		size_t offset = address - oracle->views[i].start;
		uint32_t value = 0;
		size_t available = 0;
		if (offset < oracle->capacity[i]) {
			available = oracle->capacity[i] - offset;
			if (available > (size_t) bytes) {
				available = bytes;
			}
			memcpy(&value, &oracle->data[i][offset], available);
		}
		return value;
	}
	return 0;
}

static uint32_t _read8(struct mCore* core, uint32_t address, int segment) {
	(void) segment;
	return _readN(_oracle(core), address, 1) & 0xFF;
}

static uint32_t _read16(struct mCore* core, uint32_t address, int segment) {
	(void) segment;
	return _readN(_oracle(core), address, 2) & 0xFFFF;
}

static uint32_t _read32(struct mCore* core, uint32_t address, int segment) {
	(void) segment;
	return _readN(_oracle(core), address, 4);
}

void* oracle_mem_search_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->core.listMemoryBlocks = _listBlocks;
	oracle->core.getMemoryBlock = _getBlock;
	oracle->core.rawRead8 = _read8;
	oracle->core.rawRead16 = _read16;
	oracle->core.rawRead32 = _read32;
	mCoreMemorySearchResultsInit(&oracle->results, 0);
	return oracle;
}

void oracle_mem_search_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	size_t i;
	for (i = 0; i < ORACLE_MAX_BLOCKS; ++i) {
		free(oracle->data[i]);
	}
	mCoreMemorySearchResultsDeinit(&oracle->results);
	free(oracle);
}

void oracle_mem_search_set_block_count(void* handle, size_t count) {
	struct Oracle* oracle = handle;
	if (count > ORACLE_MAX_BLOCKS) {
		count = ORACLE_MAX_BLOCKS;
	}
	oracle->nBlocks = count;
}

/*
 * `len` is the logical size (block->end - block->start). The allocation is
 * padded so that the original 16/32-bit readers, which may read just past the
 * logical end, stay in bounds.
 */
void oracle_mem_search_set_block(void* handle, size_t index, uint32_t start, uint32_t end,
                                 uint32_t flags, const uint8_t* data, size_t len, int present) {
	struct Oracle* oracle = handle;
	if (index >= ORACLE_MAX_BLOCKS) {
		return;
	}
	free(oracle->data[index]);
	oracle->data[index] = NULL;
	oracle->capacity[index] = 0;
	oracle->present[index] = present != 0;

	size_t capacity = (((size_t) end - start) + 8) & ~(size_t) 3;
	uint8_t* buffer = calloc(1, capacity ? capacity : 4);
	if (!buffer) {
		return;
	}
	size_t copy = len;
	if (copy > capacity) {
		copy = capacity;
	}
	if (data && copy) {
		memcpy(buffer, data, copy);
	}
	oracle->data[index] = buffer;
	oracle->capacity[index] = capacity ? capacity : 4;

	struct mCoreMemoryBlock* view = &oracle->views[index];
	memset(view, 0, sizeof(*view));
	view->id = index;
	view->start = start;
	view->end = end;
	view->size = end - start;
	view->flags = flags;
}

void oracle_mem_search_clear_results(void* handle) {
	struct Oracle* oracle = handle;
	mCoreMemorySearchResultsClear(&oracle->results);
}

void oracle_mem_search_reset_results(void* handle) {
	struct Oracle* oracle = handle;
	mCoreMemorySearchResultsDeinit(&oracle->results);
	mCoreMemorySearchResultsInit(&oracle->results, 0);
}

static void _makeParams(struct mCoreMemorySearchParams* params, int memoryFlags, int type, int op,
                        int align, int width, const char* valueStr, int32_t valueInt) {
	memset(params, 0, sizeof(*params));
	params->memoryFlags = memoryFlags;
	params->type = type;
	params->op = op;
	params->align = align;
	params->width = width;
	if (type == mCORE_MEMORY_SEARCH_INT) {
		params->valueInt = valueInt;
	} else {
		params->valueStr = valueStr;
	}
}

void oracle_mem_search_search(void* handle, int memoryFlags, int type, int op, int align,
                              int width, const char* valueStr, int32_t valueInt, size_t limit,
                              int clear) {
	struct Oracle* oracle = handle;
	if (clear) {
		mCoreMemorySearchResultsClear(&oracle->results);
	}
	struct mCoreMemorySearchParams params;
	_makeParams(&params, memoryFlags, type, op, align, width, valueStr, valueInt);
	mCoreMemorySearch(&oracle->core, &params, &oracle->results, limit);
}

void oracle_mem_search_repeat(void* handle, int memoryFlags, int type, int op, int align,
                              int width, const char* valueStr, int32_t valueInt) {
	struct Oracle* oracle = handle;
	struct mCoreMemorySearchParams params;
	_makeParams(&params, memoryFlags, type, op, align, width, valueStr, valueInt);
	mCoreMemorySearchRepeat(&oracle->core, &params, &oracle->results);
}

size_t oracle_mem_search_result_size(void* handle) {
	struct Oracle* oracle = handle;
	return mCoreMemorySearchResultsSize(&oracle->results);
}

size_t oracle_mem_search_result_capacity(void* handle) {
	struct Oracle* oracle = handle;
	return oracle->results.capacity;
}

/*
 * out[0] = address, out[1] = segment, out[2] = guessDivisor,
 * out[3] = guessMultiplier, out[4] = type, out[5] = width,
 * out[6] = oldValue.
 */
void oracle_mem_search_result_get(void* handle, size_t index, uint32_t* out) {
	struct Oracle* oracle = handle;
	struct mCoreMemorySearchResult* res =
		mCoreMemorySearchResultsGetPointer(&oracle->results, index);
	out[0] = res->address;
	out[1] = (uint32_t) res->segment;
	out[2] = res->guessDivisor;
	out[3] = res->guessMultiplier;
	out[4] = (uint32_t) res->type;
	out[5] = (uint32_t) res->width;
	out[6] = (uint32_t) res->oldValue;
}
