/* Test oracle for the savestate serialization port.
 *
 * Exercises the real C implementations of mStateExtdata*, mCoreSaveStateNamed,
 * mCoreLoadStateNamed, mCoreExtractState and mCoreExtractExtdata. Core state is supplied by a
 * fake mCore whose function pointers write and record deterministic buffers.
 */

#include <mgba/core/core.h>
#include <mgba/core/serialize.h>
#include <mgba/core/version.h>
#include <mgba-util/memory.h>
#include <mgba-util/vfs.h>

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static uint8_t* _dumpVFile(struct VFile* vf, size_t* outLen) {
	int64_t size = vf->size(vf);
	size_t length = size > 0 ? (size_t) size : 0;
	uint8_t* buffer = malloc(length ? length : 1);
	if (length) {
		vf->seek(vf, 0, SEEK_SET);
		if (vf->read(vf, buffer, length) != (ssize_t) length) {
			length = 0;
		}
	}
	if (outLen) {
		*outLen = length;
	}
	return buffer;
}

/* -- mStateExtdata ------------------------------------------------------- */

void* oracle_extdata_new(void) {
	struct mStateExtdata* extdata = malloc(sizeof(*extdata));
	mStateExtdataInit(extdata);
	return extdata;
}

void oracle_extdata_free(void* p) {
	struct mStateExtdata* extdata = p;
	if (!extdata) {
		return;
	}
	mStateExtdataDeinit(extdata);
	free(extdata);
}

void oracle_extdata_clear(void* p) {
	struct mStateExtdata* extdata = p;
	mStateExtdataDeinit(extdata);
}

int oracle_extdata_put(void* p, uint32_t tag, const void* data, int32_t size) {
	struct mStateExtdata* extdata = p;
	if (tag == EXTDATA_NONE || tag >= EXTDATA_MAX) {
		return 0;
	}
	struct mStateExtdataItem item;
	item.size = size;
	item.clean = free;
	item.data = malloc(size > 0 ? (size_t) size : 1);
	if (size > 0 && data) {
		memcpy(item.data, data, (size_t) size);
	}
	mStateExtdataPut(extdata, (enum mStateExtdataTag) tag, &item);
	return 1;
}

int oracle_extdata_get(void* p, uint32_t tag, const void** data, int32_t* size) {
	struct mStateExtdataItem item;
	bool ok = mStateExtdataGet((const struct mStateExtdata*) p,
	                           (enum mStateExtdataTag) tag, &item);
	if (data) {
		*data = ok ? item.data : NULL;
	}
	if (size) {
		*size = ok ? item.size : 0;
	}
	return ok;
}

int oracle_extdata_serialize(void* p, const uint8_t* prefix, size_t prefixLen,
                             int64_t seekTo, uint8_t** out, size_t* outLen) {
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (prefixLen) {
		vf->write(vf, prefix, prefixLen);
	}
	vf->seek(vf, (off_t) seekTo, SEEK_SET);
	bool ok = mStateExtdataSerialize((struct mStateExtdata*) p, vf);
	*out = _dumpVFile(vf, outLen);
	vf->close(vf);
	return ok;
}

int oracle_extdata_deserialize(void* p, const uint8_t* bytes, size_t len,
                               int64_t* outPos) {
	struct VFile* vf = VFileMemChunk(bytes, len);
	bool ok = mStateExtdataDeserialize((struct mStateExtdata*) p, vf);
	if (outPos) {
		*outPos = (int64_t) vf->seek(vf, 0, SEEK_CUR);
	}
	vf->close(vf);
	return ok;
}

const char* oracle_project_creator(void) {
	static char creator[256];
	snprintf(creator, sizeof(creator), "%s %s", projectName, projectVersion);
	return creator;
}

/* -- Fake mCore ---------------------------------------------------------- */

struct OracleCore {
	struct mCore d;
	size_t stateSize;
	uint32_t seed;
	int loadResult;

	uint8_t* savedState;
	size_t savedSize;
	uint8_t* loadedState;
	size_t loadedSize;

	uint32_t extraTag;
	uint8_t* extraSave;
	int32_t extraSaveSize;
	int extraSavePresent;
	uint8_t* extraLoaded;
	int32_t extraLoadedSize;
	int extraLoadCalls;
};

static void _oracleFillState(struct OracleCore* core, uint8_t* state) {
	size_t i;
	for (i = 0; i < core->stateSize; ++i) {
		state[i] = (uint8_t) ((i * 37u + core->seed) & 0xFF);
	}
}

static size_t _oracleStateSize(struct mCore* core) {
	return ((struct OracleCore*) core)->stateSize;
}

static bool _oracleSaveState(struct mCore* core, void* state) {
	struct OracleCore* c = (struct OracleCore*) core;
	free(c->savedState);
	c->savedState = malloc(c->stateSize ? c->stateSize : 1);
	_oracleFillState(c, state);
	memcpy(c->savedState, state, c->stateSize);
	c->savedSize = c->stateSize;
	return true;
}

static bool _oracleLoadState(struct mCore* core, const void* state) {
	struct OracleCore* c = (struct OracleCore*) core;
	free(c->loadedState);
	c->loadedState = malloc(c->stateSize ? c->stateSize : 1);
	memcpy(c->loadedState, state, c->stateSize);
	c->loadedSize = c->stateSize;
	return c->loadResult != 0;
}

static bool _oracleSaveExtraState(struct mCore* core, struct mStateExtdata* extdata) {
	struct OracleCore* c = (struct OracleCore*) core;
	if (c->extraSavePresent) {
		struct mStateExtdataItem item;
		item.size = c->extraSaveSize;
		item.clean = free;
		item.data = malloc(item.size > 0 ? (size_t) item.size : 1);
		if (item.size > 0) {
			memcpy(item.data, c->extraSave, (size_t) item.size);
		}
		mStateExtdataPut(extdata, (enum mStateExtdataTag) c->extraTag, &item);
	}
	return true;
}

static bool _oracleLoadExtraState(struct mCore* core, const struct mStateExtdata* extdata) {
	struct OracleCore* c = (struct OracleCore*) core;
	struct mStateExtdataItem item;
	++c->extraLoadCalls;
	free(c->extraLoaded);
	c->extraLoaded = NULL;
	c->extraLoadedSize = 0;
	if (mStateExtdataGet(extdata, (enum mStateExtdataTag) c->extraTag, &item) && item.data) {
		c->extraLoaded = malloc(item.size > 0 ? (size_t) item.size : 1);
		if (item.size > 0) {
			memcpy(c->extraLoaded, item.data, (size_t) item.size);
		}
		c->extraLoadedSize = item.size;
	}
	return true;
}

static void _oracleCurrentVideoSize(const struct mCore* core, unsigned* width, unsigned* height) {
	(void) core;
	*width = 0;
	*height = 0;
}

void* oracle_core_new(uint32_t stateSize, uint32_t seed, uint32_t extraTag,
                      const uint8_t* extra, int32_t extraSize, int extraPresent,
                      int loadResult) {
	struct OracleCore* c = calloc(1, sizeof(*c));
	c->stateSize = stateSize;
	c->seed = seed;
	c->loadResult = loadResult ? 1 : 0;
	c->extraTag = extraTag;
	c->extraSaveSize = extraSize;
	c->extraSavePresent = extraPresent ? 1 : 0;
	if (extraSize > 0) {
		c->extraSave = malloc((size_t) extraSize);
		memcpy(c->extraSave, extra, (size_t) extraSize);
	}

	c->d.stateSize = _oracleStateSize;
	c->d.saveState = _oracleSaveState;
	c->d.loadState = _oracleLoadState;
	c->d.saveExtraState = _oracleSaveExtraState;
	c->d.loadExtraState = _oracleLoadExtraState;
	c->d.currentVideoSize = _oracleCurrentVideoSize;
	return c;
}

void oracle_core_free(void* p) {
	struct OracleCore* c = p;
	if (!c) {
		return;
	}
	free(c->savedState);
	free(c->loadedState);
	free(c->extraSave);
	free(c->extraLoaded);
	free(c);
}

int oracle_core_save(void* p, const uint8_t* prefix, size_t prefixLen, int64_t seekTo,
                     int32_t flags, uint8_t** out, size_t* outLen) {
	struct OracleCore* c = p;
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (prefixLen) {
		vf->write(vf, prefix, prefixLen);
	}
	vf->seek(vf, (off_t) seekTo, SEEK_SET);
	bool ok = mCoreSaveStateNamed(&c->d, vf, flags);
	*out = _dumpVFile(vf, outLen);
	vf->close(vf);
	return ok;
}

int oracle_core_load(void* p, const uint8_t* bytes, size_t len, int32_t flags) {
	struct OracleCore* c = p;
	struct VFile* vf = VFileMemChunk(bytes, len);
	bool ok = mCoreLoadStateNamed(&c->d, vf, flags);
	vf->close(vf);
	return ok;
}

int oracle_core_extract_state(void* p, const uint8_t* bytes, size_t len, void* extdata,
                              uint8_t** outState, size_t* outSize) {
	struct OracleCore* c = p;
	struct VFile* vf = VFileMemChunk(bytes, len);
	void* state = mCoreExtractState(&c->d, vf, extdata);
	*outState = NULL;
	*outSize = 0;
	bool ok = state != NULL;
	if (state) {
		size_t size = c->stateSize;
		*outState = malloc(size ? size : 1);
		memcpy(*outState, state, size);
		*outSize = size;
		mappedMemoryFree(state, c->stateSize);
	}
	vf->close(vf);
	return ok;
}

int oracle_core_extract_extdata(void* p, const uint8_t* bytes, size_t len, void* extdata) {
	struct OracleCore* c = p;
	struct VFile* vf = VFileMemChunk(bytes, len);
	bool ok = mCoreExtractExtdata(&c->d, vf, extdata);
	vf->close(vf);
	return ok;
}

const uint8_t* oracle_core_saved_state(void* p, size_t* size) {
	struct OracleCore* c = p;
	*size = c->savedSize;
	return c->savedState;
}

const uint8_t* oracle_core_loaded_state(void* p, size_t* size) {
	struct OracleCore* c = p;
	*size = c->loadedSize;
	return c->loadedState;
}

const uint8_t* oracle_core_extra_loaded(void* p, int32_t* size) {
	struct OracleCore* c = p;
	*size = c->extraLoadedSize;
	return c->extraLoaded;
}

int oracle_core_extra_load_calls(void* p) {
	return ((struct OracleCore*) p)->extraLoadCalls;
}

void oracle_free(void* p) {
	free(p);
}
