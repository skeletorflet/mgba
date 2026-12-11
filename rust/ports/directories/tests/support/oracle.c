#include <mgba/core/config.h>
#include <mgba/core/directories.h>
#include <mgba-util/vfs.h>

#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

// `projectName` is generated into version.c by the build system; config.c uses it when no
// portable.ini redirects the configuration directory.
const char* const projectName = "mGBA";

enum {
	SLOT_BASE = 0,
	SLOT_ARCHIVE = 1,
	SLOT_SAVE = 2,
	SLOT_PATCH = 3,
	SLOT_STATE = 4,
	SLOT_SCREENSHOT = 5,
	SLOT_CHEATS = 6,
};

static struct VDir* slotDir(struct mDirectorySet* dirs, int slot) {
	switch (slot) {
	case SLOT_BASE:
		return dirs->base;
	case SLOT_ARCHIVE:
		return dirs->archive;
	case SLOT_SAVE:
		return dirs->save;
	case SLOT_PATCH:
		return dirs->patch;
	case SLOT_STATE:
		return dirs->state;
	case SLOT_SCREENSHOT:
		return dirs->screenshot;
	case SLOT_CHEATS:
		return dirs->cheats;
	default:
		return NULL;
	}
}

static bool acceptAll(struct VFile* vf) {
	UNUSED(vf);
	return true;
}

static bool rejectAll(struct VFile* vf) {
	UNUSED(vf);
	return false;
}

static bool acceptLarge(struct VFile* vf) {
	return vf->size(vf) > 3;
}

static int readFile(struct VFile* vf, char* out, size_t outSize) {
	if (!vf) {
		return -1;
	}
	if (!outSize) {
		vf->close(vf);
		return 0;
	}
	ssize_t read = vf->read(vf, out, outSize);
	vf->close(vf);
	if (read < 0) {
		return -1;
	}
	return (int) read;
}

void* oracle_dirs_new(void) {
	struct mDirectorySet* dirs = calloc(1, sizeof(*dirs));
	mDirectorySetInit(dirs);
	return dirs;
}

void oracle_dirs_free(void* handle) {
	struct mDirectorySet* dirs = handle;
	if (!dirs) {
		return;
	}
	mDirectorySetDeinit(dirs);
	free(dirs);
}

int oracle_dirs_attach_base(void* handle, const char* path) {
	struct mDirectorySet* dirs = handle;
	struct VDir* base = VDirOpen(path);
	mDirectorySetAttachBase(dirs, base);
	return base != NULL;
}

void oracle_dirs_detach_base(void* handle) {
	mDirectorySetDetachBase(handle);
}

void oracle_dirs_deinit(void* handle) {
	mDirectorySetDeinit(handle);
}

int oracle_dirs_open_path(void* handle, const char* path, int filterMode, char* out, size_t outSize) {
	struct mDirectorySet* dirs = handle;
	bool (*filter)(struct VFile*) = acceptAll;
	switch (filterMode) {
	case 1:
		filter = rejectAll;
		break;
	case 2:
		filter = acceptLarge;
		break;
	default:
		break;
	}
	struct VFile* vf = mDirectorySetOpenPath(dirs, path, filter);
	return readFile(vf, out, outSize);
}

int oracle_dirs_open_suffix(void* handle, int slot, const char* suffix, int mode, char* out, size_t outSize) {
	struct mDirectorySet* dirs = handle;
	struct VDir* dir = slotDir(dirs, slot);
	if (!dir) {
		return -1;
	}
	struct VFile* vf = mDirectorySetOpenSuffix(dirs, dir, suffix, mode);
	return readFile(vf, out, outSize);
}

int oracle_dirs_write_suffix(void* handle, int slot, const char* suffix, int mode,
                             const void* data, size_t size) {
	struct mDirectorySet* dirs = handle;
	struct VDir* dir = slotDir(dirs, slot);
	if (!dir) {
		return -1;
	}
	struct VFile* vf = mDirectorySetOpenSuffix(dirs, dir, suffix, mode);
	if (!vf) {
		return -1;
	}
	ssize_t written = vf->write(vf, data, size);
	vf->close(vf);
	return (int) written;
}

int oracle_dirs_open_in(void* handle, int slot, const char* name, int mode, char* out, size_t outSize) {
	struct mDirectorySet* dirs = handle;
	struct VDir* dir = slotDir(dirs, slot);
	if (!dir) {
		return -1;
	}
	struct VFile* vf = dir->openFile(dir, name, mode);
	return readFile(vf, out, outSize);
}

int oracle_dirs_slot_state(void* handle, int slot) {
	struct mDirectorySet* dirs = handle;
	struct VDir* dir = slotDir(dirs, slot);
	if (!dir) {
		return -1;
	}
	if (slot == SLOT_BASE) {
		return 1;
	}
	if (dirs->base && dir == dirs->base) {
		return 1;
	}
	return 0;
}

int oracle_dirs_base_name(void* handle, char* out, size_t outSize) {
	struct mDirectorySet* dirs = handle;
	if (!outSize) {
		return 0;
	}
	size_t len = strlen(dirs->baseName);
	if (len >= outSize) {
		len = outSize - 1;
	}
	memcpy(out, dirs->baseName, len);
	out[len] = '\0';
	return (int) len;
}

void oracle_dirs_map_options(void* handle, const char* savegame, const char* savestate,
                             const char* screenshot, const char* patch, const char* cheats) {
	struct mDirectorySet* dirs = handle;
	struct mCoreOptions options;
	memset(&options, 0, sizeof(options));
	options.savegamePath = (char*) savegame;
	options.savestatePath = (char*) savestate;
	options.screenshotPath = (char*) screenshot;
	options.patchPath = (char*) patch;
	options.cheatsPath = (char*) cheats;
	mDirectorySetMapOptions(dirs, &options);
}
