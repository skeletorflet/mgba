/* Test oracle: drives the C SFO writer and returns the bytes it produced.
 *
 * SfoAddStrValue stores the caller's pointers, so the oracle keeps copies of every
 * name/value string alive until the table is deinitialized.
 */

#include <mgba-util/common.h>
#include <mgba-util/sfo.h>
#include <mgba-util/table.h>
#include <mgba-util/vfs.h>

struct OracleSfo {
	struct Table table;
	char** owned;
	size_t nOwned;
	size_t ownedCapacity;
};

static char* _oracleOwn(struct OracleSfo* sfo, const char* str) {
	size_t len = strlen(str) + 1;
	char* copy = malloc(len);
	if (!copy) {
		return NULL;
	}
	memcpy(copy, str, len);
	if (sfo->nOwned == sfo->ownedCapacity) {
		size_t capacity = sfo->ownedCapacity ? sfo->ownedCapacity * 2 : 16;
		char** grown = realloc(sfo->owned, capacity * sizeof(*grown));
		if (!grown) {
			free(copy);
			return NULL;
		}
		sfo->owned = grown;
		sfo->ownedCapacity = capacity;
	}
	sfo->owned[sfo->nOwned++] = copy;
	return copy;
}

void* oracle_sfo_init(void) {
	struct OracleSfo* sfo = calloc(1, sizeof(*sfo));
	if (!sfo) {
		return NULL;
	}
	SfoInit(&sfo->table);
	return sfo;
}

void oracle_sfo_deinit(void* handle) {
	struct OracleSfo* sfo = handle;
	if (!sfo) {
		return;
	}
	SfoDeinit(&sfo->table);
	size_t i;
	for (i = 0; i < sfo->nOwned; ++i) {
		free(sfo->owned[i]);
	}
	free(sfo->owned);
	free(sfo);
}

void oracle_sfo_clear(void* handle) {
	struct OracleSfo* sfo = handle;
	HashTableClear(&sfo->table);
}

int oracle_sfo_add_u32(void* handle, const char* name, uint32_t value) {
	struct OracleSfo* sfo = handle;
	char* nameCopy = _oracleOwn(sfo, name);
	if (!nameCopy) {
		return 0;
	}
	return SfoAddU32Value(&sfo->table, nameCopy, value) ? 1 : 0;
}

int oracle_sfo_add_str(void* handle, const char* name, const char* value) {
	struct OracleSfo* sfo = handle;
	char* nameCopy = _oracleOwn(sfo, name);
	char* valueCopy = _oracleOwn(sfo, value);
	if (!nameCopy || !valueCopy) {
		return 0;
	}
	return SfoAddStrValue(&sfo->table, nameCopy, valueCopy) ? 1 : 0;
}

int oracle_sfo_set_title(void* handle, const char* title) {
	struct OracleSfo* sfo = handle;
	char* titleCopy = _oracleOwn(sfo, title);
	if (!titleCopy) {
		return 0;
	}
	return SfoSetTitle(&sfo->table, titleCopy) ? 1 : 0;
}

int oracle_sfo_write(void* handle, uint8_t** out, size_t* size) {
	struct OracleSfo* sfo = handle;
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (!vf) {
		*out = NULL;
		*size = 0;
		return 0;
	}
	bool ok = SfoWrite(&sfo->table, vf);
	ssize_t length = vf->size(vf);
	*size = length > 0 ? (size_t) length : 0;
	*out = NULL;
	if (*size) {
		*out = malloc(*size);
		if (*out) {
			vf->seek(vf, 0, SEEK_SET);
			vf->read(vf, *out, *size);
		}
	}
	vf->close(vf);
	return ok ? 1 : 0;
}

void oracle_sfo_free_bytes(uint8_t* bytes) {
	free(bytes);
}
