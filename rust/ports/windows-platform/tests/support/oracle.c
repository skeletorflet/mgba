#include <mgba-util/memory.h>
#include <mgba-util/vfs.h>

#include <stdint.h>
#include <string.h>

/* Flat wrappers around the C VDir/VFile function tables. */

void* oracle_vdir_open(const char* path) {
	return VDirOpen(path);
}

int oracle_vdir_close(void* vd) {
	if (!vd) {
		return 0;
	}
	return ((struct VDir*) vd)->close((struct VDir*) vd) ? 1 : 0;
}

void oracle_vdir_rewind(void* vd) {
	((struct VDir*) vd)->rewind((struct VDir*) vd);
}

/* Advances the directory and copies the current entry out atomically, because the
 * `VDirEntry` pointer is reused by the next call to `listNext`. */
int oracle_vdir_next(void* vd, char* name, size_t size, int* type) {
	struct VDir* dir = vd;
	struct VDirEntry* entry = dir->listNext(dir);
	if (!entry) {
		return 0;
	}
	const char* entryName = entry->name(entry);
	if (name && size) {
		size_t length = strlen(entryName);
		if (length >= size) {
			length = size - 1;
		}
		memcpy(name, entryName, length);
		name[length] = '\0';
	}
	if (type) {
		*type = (int) entry->type(entry);
	}
	return 1;
}

void* oracle_vdir_open_file(void* vd, const char* path, int mode) {
	return ((struct VDir*) vd)->openFile((struct VDir*) vd, path, mode);
}

void* oracle_vdir_open_dir(void* vd, const char* path) {
	return ((struct VDir*) vd)->openDir((struct VDir*) vd, path);
}

int oracle_vdir_delete_file(void* vd, const char* path) {
	return ((struct VDir*) vd)->deleteFile((struct VDir*) vd, path) ? 1 : 0;
}

int oracle_vdir_create(const char* path) {
	return VDirCreate(path) ? 1 : 0;
}

int64_t oracle_vfile_close(void* vf) {
	if (!vf) {
		return 0;
	}
	return ((struct VFile*) vf)->close((struct VFile*) vf) ? 1 : 0;
}

int64_t oracle_vfile_seek(void* vf, int64_t offset, int whence) {
	return (int64_t) ((struct VFile*) vf)->seek((struct VFile*) vf, (off_t) offset, whence);
}

int64_t oracle_vfile_read(void* vf, void* buffer, size_t size) {
	return (int64_t) ((struct VFile*) vf)->read((struct VFile*) vf, buffer, size);
}

int64_t oracle_vfile_write(void* vf, const void* buffer, size_t size) {
	return (int64_t) ((struct VFile*) vf)->write((struct VFile*) vf, buffer, size);
}

int64_t oracle_vfile_size(void* vf) {
	return (int64_t) ((struct VFile*) vf)->size((struct VFile*) vf);
}

void oracle_vfile_truncate(void* vf, size_t size) {
	((struct VFile*) vf)->truncate((struct VFile*) vf, size);
}

void* oracle_vfile_map(void* vf, size_t size, int flags) {
	return ((struct VFile*) vf)->map((struct VFile*) vf, size, flags);
}

void oracle_vfile_unmap(void* vf, void* memory, size_t size) {
	((struct VFile*) vf)->unmap((struct VFile*) vf, memory, size);
}

void* oracle_anonymous_memory_map(size_t size) {
	return anonymousMemoryMap(size);
}

void oracle_mapped_memory_free(void* memory, size_t size) {
	mappedMemoryFree(memory, size);
}
