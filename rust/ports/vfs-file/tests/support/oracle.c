#include <mgba-util/vfs.h>

#include <stdint.h>

void* oracle_vfile_open(const char* path, const char* mode) {
	return VFileFOpen(path, mode);
}

int oracle_vfile_close(void* vf) {
	if (!vf) {
		return 0;
	}
	return ((struct VFile*) vf)->close((struct VFile*) vf);
}

int64_t oracle_vfile_seek(void* vf, int64_t offset, int whence) {
	return (int64_t) ((struct VFile*) vf)->seek((struct VFile*) vf, (off_t) offset, whence);
}

int64_t oracle_vfile_read(void* vf, void* buffer, size_t size) {
	return (int64_t) ((struct VFile*) vf)->read((struct VFile*) vf, buffer, size);
}

int64_t oracle_vfile_readline(void* vf, char* buffer, size_t size) {
	return (int64_t) ((struct VFile*) vf)->readline((struct VFile*) vf, buffer, size);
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

int oracle_vfile_sync(void* vf, const void* buffer, size_t size) {
	return ((struct VFile*) vf)->sync((struct VFile*) vf, (void*) buffer, size);
}
