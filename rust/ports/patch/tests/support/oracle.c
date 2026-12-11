/* Test oracle: exposes the C patch parser and applier over an in-memory VFile. */

#include <mgba-util/common.h>
#include <mgba-util/crc32.h>
#include <mgba-util/patch.h>
#include <mgba-util/vfs.h>

/* A read-only, seekable view over the patch bytes. This mirrors the seek/read/size
 * implementation of VFileFromConstMemory (src/util/vfs/vfs-mem.c) closely enough for
 * the patch code, which never writes through the VFile. */
struct OracleVFile {
	struct VFile d;
	const uint8_t* data;
	size_t size;
	size_t pos;
};

static off_t _oracleSeek(struct VFile* vf, off_t offset, int whence) {
	struct OracleVFile* file = (struct OracleVFile*) vf;
	int64_t position;
	switch (whence) {
	case SEEK_SET:
		if (offset < 0) {
			return -1;
		}
		position = offset;
		break;
	case SEEK_CUR:
		position = (int64_t) file->pos + offset;
		break;
	case SEEK_END:
		position = (int64_t) file->size + offset;
		break;
	default:
		return -1;
	}
	if (position < 0 || (uint64_t) position > file->size) {
		return -1;
	}
	file->pos = (size_t) position;
	return (off_t) position;
}

static ssize_t _oracleRead(struct VFile* vf, void* buffer, size_t size) {
	struct OracleVFile* file = (struct OracleVFile*) vf;
	if (file->pos >= file->size) {
		return 0;
	}
	if (size > file->size - file->pos) {
		size = file->size - file->pos;
	}
	if (size) {
		memcpy(buffer, file->data + file->pos, size);
		file->pos += size;
	}
	return (ssize_t) size;
}

static ssize_t _oracleSize(struct VFile* vf) {
	struct OracleVFile* file = (struct OracleVFile*) vf;
	return (ssize_t) file->size;
}

struct OraclePatch {
	struct Patch patch;
	struct OracleVFile* vf;
	uint8_t* data;
};

void* oracle_patch_load(const uint8_t* data, size_t size) {
	if (!data || !size) {
		return NULL;
	}
	struct OraclePatch* patch = calloc(1, sizeof(*patch));
	if (!patch) {
		return NULL;
	}
	patch->data = malloc(size);
	patch->vf = calloc(1, sizeof(*patch->vf));
	if (!patch->data || !patch->vf) {
		free(patch->data);
		free(patch->vf);
		free(patch);
		return NULL;
	}
	memcpy(patch->data, data, size);
	patch->vf->data = patch->data;
	patch->vf->size = size;
	patch->vf->pos = 0;
	patch->vf->d.seek = _oracleSeek;
	patch->vf->d.read = _oracleRead;
	patch->vf->d.size = _oracleSize;

	if (!loadPatch(&patch->vf->d, &patch->patch)) {
		free(patch->data);
		free(patch->vf);
		free(patch);
		return NULL;
	}
	return patch;
}

void oracle_patch_free(void* handle) {
	struct OraclePatch* patch = handle;
	if (!patch) {
		return;
	}
	free(patch->data);
	free(patch->vf);
	free(patch);
}

size_t oracle_patch_output_size(void* handle, size_t inSize) {
	struct OraclePatch* patch = handle;
	if (!patch->patch.outputSize) {
		return 0;
	}
	return patch->patch.outputSize(&patch->patch, inSize);
}

int oracle_patch_apply(void* handle, const uint8_t* in, size_t inSize, uint8_t* out, size_t outSize) {
	struct OraclePatch* patch = handle;
	if (!patch->patch.applyPatch) {
		return 0;
	}
	return patch->patch.applyPatch(&patch->patch, in, inSize, out, outSize) ? 1 : 0;
}

uint32_t oracle_crc32(const uint8_t* data, size_t size) {
	return doCrc32(data, size);
}
