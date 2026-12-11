/* Test oracle for the rewind buffer port.
 *
 * Exercises the real C implementation of mCoreRewindContextInit/Deinit/Append/Restore. The
 * core is a fake mCore whose state snapshots are deterministic functions of a seed and a
 * frame counter, so restored states can be compared byte for byte with the Rust port.
 *
 * Snapshot layout (must match the Rust test core in tests/differential.rs):
 *   [ frame counter, little endian, up to 4 bytes ]
 *   [ byte i = (i * 37 + seed + frame * 13) & 0xFF ]
 *
 * Loading a snapshot derives the frame counter back from its first bytes, so appending after
 * a rewind branches the same way the real emulated core would.
 */

#include <mgba/core/core.h>
#include <mgba/core/rewind.h>
#include <mgba/core/serialize.h>
#include <mgba-util/vfs.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct OracleRewindCore {
	struct mCore d;
	size_t stateSize;
	uint32_t seed;
	uint32_t frame;

	uint8_t* loaded;
	size_t loadedSize;
	int loadCalls;
};

static void _fillState(const struct OracleRewindCore* c, uint8_t* state) {
	size_t i;
	for (i = 0; i < c->stateSize; ++i) {
		state[i] = (uint8_t) (((uint32_t) i * 37u + c->seed + c->frame * 13u) & 0xFFu);
	}
	for (i = 0; i < c->stateSize && i < 4; ++i) {
		state[i] = (uint8_t) (c->frame >> (8 * i));
	}
}

static size_t _stateSize(struct mCore* core) {
	return ((struct OracleRewindCore*) core)->stateSize;
}

static bool _saveState(struct mCore* core, void* state) {
	struct OracleRewindCore* c = (struct OracleRewindCore*) core;
	_fillState(c, state);
	return true;
}

static bool _loadState(struct mCore* core, const void* state) {
	struct OracleRewindCore* c = (struct OracleRewindCore*) core;
	const uint8_t* bytes = state;
	uint32_t frame = 0;
	size_t i;
	for (i = 0; i < c->stateSize && i < 4; ++i) {
		frame |= (uint32_t) bytes[i] << (8 * i);
	}
	c->frame = frame;

	free(c->loaded);
	c->loaded = malloc(c->stateSize ? c->stateSize : 1);
	if (c->stateSize) {
		memcpy(c->loaded, bytes, c->stateSize);
	}
	c->loadedSize = c->stateSize;
	++c->loadCalls;
	return true;
}

static bool _saveExtraState(struct mCore* core, struct mStateExtdata* extdata) {
	(void) core;
	(void) extdata;
	return true;
}

static bool _loadExtraState(struct mCore* core, const struct mStateExtdata* extdata) {
	(void) core;
	(void) extdata;
	return true;
}

static size_t _savedataClone(struct mCore* core, void** sram) {
	(void) core;
	*sram = NULL;
	return 0;
}

static void _currentVideoSize(const struct mCore* core, unsigned* width, unsigned* height) {
	(void) core;
	*width = 0;
	*height = 0;
}

void* oracle_core_new(uint32_t seed, size_t stateSize) {
	struct OracleRewindCore* c = calloc(1, sizeof(*c));
	c->stateSize = stateSize;
	c->seed = seed;
	c->d.stateSize = _stateSize;
	c->d.saveState = _saveState;
	c->d.loadState = _loadState;
	c->d.saveExtraState = _saveExtraState;
	c->d.loadExtraState = _loadExtraState;
	c->d.savedataClone = _savedataClone;
	c->d.currentVideoSize = _currentVideoSize;
	return c;
}

void oracle_core_free(void* p) {
	struct OracleRewindCore* c = p;
	if (!c) {
		return;
	}
	free(c->loaded);
	free(c);
}

void oracle_core_advance(void* p) {
	++((struct OracleRewindCore*) p)->frame;
}

uint32_t oracle_core_frame(void* p) {
	return ((struct OracleRewindCore*) p)->frame;
}

const uint8_t* oracle_core_loaded(void* p, size_t* size) {
	struct OracleRewindCore* c = p;
	*size = c->loadedSize;
	return c->loaded;
}

int oracle_core_load_calls(void* p) {
	return ((struct OracleRewindCore*) p)->loadCalls;
}

void* oracle_rewind_new(size_t entries) {
	struct mCoreRewindContext* context = calloc(1, sizeof(*context));
	mCoreRewindContextInit(context, entries, false);
	return context;
}

void oracle_rewind_free(void* p) {
	struct mCoreRewindContext* context = p;
	if (!context) {
		return;
	}
	mCoreRewindContextDeinit(context);
	free(context);
}

void oracle_rewind_append(void* p, void* core) {
	mCoreRewindAppend((struct mCoreRewindContext*) p, (struct mCore*) core);
}

int oracle_rewind_restore(void* p, void* core, unsigned count) {
	return mCoreRewindRestore((struct mCoreRewindContext*) p, (struct mCore*) core, count) ? 1 : 0;
}

void oracle_rewind_info(void* p, size_t* current, size_t* size, size_t* capacity,
                        int* frameCounter) {
	struct mCoreRewindContext* context = p;
	if (current) {
		*current = context->current;
	}
	if (size) {
		*size = context->size;
	}
	if (capacity) {
		*capacity = mCoreRewindPatchesSize(&context->patchMemory);
	}
	if (frameCounter) {
		*frameCounter = context->rewindFrameCounter;
	}
}

/* Returns a pointer into the internal VFile; valid until the next mutation. */
void oracle_rewind_state(void* p, int which, const uint8_t** data, size_t* size) {
	struct mCoreRewindContext* context = p;
	struct VFile* vf = which ? context->currentState : context->previousState;
	size_t length = (size_t) vf->size(vf);
	*size = length;
	*data = length ? (const uint8_t*) vf->map(vf, length, MAP_READ) : NULL;
}
