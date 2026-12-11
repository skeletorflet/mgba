#include <mgba/core/config.h>
#include <mgba-util/configuration.h>
#include <mgba-util/vfs.h>

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// `projectName` and `binaryName` are generated into version.c by the build system; config.c
// uses them for the configuration directory.
const char* const projectName = "mGBA";
const char* const binaryName = "mgba";

enum {
	TABLE_CUSTOM = 0,
	TABLE_DEFAULTS = 1,
	TABLE_OVERRIDES = 2,
};

static struct Configuration* tableFor(struct mCoreConfig* config, int table) {
	switch (table) {
	case TABLE_DEFAULTS:
		return &config->defaultsTable;
	case TABLE_OVERRIDES:
		return &config->overridesTable;
	default:
		return &config->configTable;
	}
}

static const char* sectionFor(const struct mCoreConfig* config, int usePort) {
	return usePort ? config->port : NULL;
}

static void append(char* out, size_t outSize, size_t* used, const char* fmt, ...) {
	if (*used + 1 >= outSize) {
		return;
	}
	va_list args;
	va_start(args, fmt);
	int written = vsnprintf(out + *used, outSize - *used, fmt, args);
	va_end(args);
	if (written < 0) {
		return;
	}
	if ((size_t) written >= outSize - *used) {
		*used = outSize - 1;
	} else {
		*used += (size_t) written;
	}
}

static void appendString(char* out, size_t outSize, size_t* used, const char* label, const char* value) {
	append(out, outSize, used, "%s=", label);
	if (!value) {
		append(out, outSize, used, "-\n");
		return;
	}
	for (const unsigned char* c = (const unsigned char*) value; *c; ++c) {
		append(out, outSize, used, "%02x", *c);
	}
	append(out, outSize, used, "\n");
}

void* oracle_config_new(const char* port) {
	struct mCoreConfig* config = calloc(1, sizeof(*config));
	if (!config) {
		return NULL;
	}
	mCoreConfigInit(config, port);
	return config;
}

void oracle_config_free(void* handle) {
	struct mCoreConfig* config = handle;
	if (!config) {
		return;
	}
	mCoreConfigDeinit(config);
	free(config);
}

void oracle_config_set(void* handle, int table, int usePort, const char* key, const char* value) {
	struct mCoreConfig* config = handle;
	ConfigurationSetValue(tableFor(config, table), sectionFor(config, usePort), key, value);
}

void oracle_config_set_int(void* handle, int table, int usePort, const char* key, int value) {
	struct mCoreConfig* config = handle;
	ConfigurationSetIntValue(tableFor(config, table), sectionFor(config, usePort), key, value);
}

void oracle_config_set_uint(void* handle, int table, int usePort, const char* key, unsigned value) {
	struct mCoreConfig* config = handle;
	ConfigurationSetUIntValue(tableFor(config, table), sectionFor(config, usePort), key, value);
}

void oracle_config_set_float(void* handle, int table, int usePort, const char* key, float value) {
	struct mCoreConfig* config = handle;
	ConfigurationSetFloatValue(tableFor(config, table), sectionFor(config, usePort), key, value);
}

void oracle_config_api_set(void* handle, int level, const char* key, const char* value) {
	struct mCoreConfig* config = handle;
	switch (level) {
	case 1:
		mCoreConfigSetDefaultValue(config, key, value);
		break;
	case 2:
		mCoreConfigSetOverrideValue(config, key, value);
		break;
	default:
		mCoreConfigSetValue(config, key, value);
		break;
	}
}

void oracle_config_api_set_int(void* handle, int level, const char* key, int value) {
	struct mCoreConfig* config = handle;
	switch (level) {
	case 1:
		mCoreConfigSetDefaultIntValue(config, key, value);
		break;
	case 2:
		mCoreConfigSetOverrideIntValue(config, key, value);
		break;
	default:
		mCoreConfigSetIntValue(config, key, value);
		break;
	}
}

void oracle_config_api_set_uint(void* handle, int level, const char* key, unsigned value) {
	struct mCoreConfig* config = handle;
	switch (level) {
	case 1:
		mCoreConfigSetDefaultUIntValue(config, key, value);
		break;
	case 2:
		mCoreConfigSetOverrideUIntValue(config, key, value);
		break;
	default:
		mCoreConfigSetUIntValue(config, key, value);
		break;
	}
}

void oracle_config_api_set_float(void* handle, int level, const char* key, float value) {
	struct mCoreConfig* config = handle;
	switch (level) {
	case 1:
		mCoreConfigSetDefaultFloatValue(config, key, value);
		break;
	case 2:
		mCoreConfigSetOverrideFloatValue(config, key, value);
		break;
	default:
		mCoreConfigSetFloatValue(config, key, value);
		break;
	}
}

const char* oracle_config_get(void* handle, const char* key) {
	return mCoreConfigGetValue(handle, key);
}

int oracle_config_get_bool(void* handle, const char* key, int* out) {
	bool value;
	if (!mCoreConfigGetBoolValue(handle, key, &value)) {
		return 0;
	}
	*out = value;
	return 1;
}

int oracle_config_get_int(void* handle, const char* key, int* out) {
	return mCoreConfigGetIntValue(handle, key, out);
}

int oracle_config_get_uint(void* handle, const char* key, unsigned* out) {
	return mCoreConfigGetUIntValue(handle, key, out);
}

int oracle_config_get_float(void* handle, const char* key, float* out) {
	return mCoreConfigGetFloatValue(handle, key, out);
}

void oracle_config_copy(void* destination, void* source, const char* key) {
	mCoreConfigCopyValue(destination, source, key);
}

int oracle_config_table_get(void* handle, int which, const char* key, char* out, size_t outSize) {
	struct Configuration* table;
	switch (which) {
	case 1:
		table = mCoreConfigGetOverrides(handle);
		break;
	case 2:
		table = (struct Configuration*) mCoreConfigGetOverridesConst(handle);
		break;
	default:
		table = mCoreConfigGetInput(handle);
		break;
	}
	const char* value = ConfigurationGetValue(table, NULL, key);
	if (!value) {
		out[0] = '\0';
		return 0;
	}
	size_t length = strlen(value);
	if (length >= outSize) {
		length = outSize ? outSize - 1 : 0;
	}
	if (length) {
		memcpy(out, value, length);
	}
	out[length] = '\0';
	return 1;
}

int oracle_config_load(void* handle, const void* data, size_t size) {
	struct VFile* vf = VFileMemChunk(data, size);
	if (!vf) {
		return 0;
	}
	bool result = mCoreConfigLoadVFile(handle, vf);
	vf->close(vf);
	return result;
}

int oracle_config_save(void* handle, void* out, size_t outSize) {
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (!vf) {
		return -1;
	}
	mCoreConfigSaveVFile(handle, vf);
	size_t size = vf->size(vf);
	size_t copy = size < outSize ? size : outSize;
	vf->seek(vf, 0, SEEK_SET);
	if (copy) {
		vf->read(vf, out, copy);
	}
	vf->close(vf);
	return (int) size;
}

struct EnumerateData {
	char* out;
	size_t outSize;
	size_t used;
};

static void enumerateHandler(const char* key, const char* value, enum mCoreConfigLevel level, void* user) {
	struct EnumerateData* data = user;
	append(data->out, data->outSize, &data->used, "%d\t%s\t%s\n", (int) level, key, value);
}

void oracle_config_enumerate(void* handle, const char* prefix, char* out, size_t outSize) {
	struct EnumerateData data = { out, outSize, 0 };
	out[0] = '\0';
	mCoreConfigEnumerate(handle, prefix, enumerateHandler, &data);
}

void* oracle_opts_new(void) {
	return calloc(1, sizeof(struct mCoreOptions));
}

void oracle_opts_free(void* opts) {
	if (!opts) {
		return;
	}
	mCoreConfigFreeOpts(opts);
	free(opts);
}

void oracle_config_map(void* handle, void* opts) {
	mCoreConfigMap(handle, opts);
}

void oracle_opts_dump(void* opts, char* out, size_t outSize) {
	struct mCoreOptions* options = opts;
	size_t used = 0;
	out[0] = '\0';
	appendString(out, outSize, &used, "bios", options->bios);
	append(out, outSize, &used, "skipBios=%d\n", options->skipBios);
	append(out, outSize, &used, "useBios=%d\n", options->useBios);
	append(out, outSize, &used, "logLevel=%d\n", options->logLevel);
	append(out, outSize, &used, "frameskip=%d\n", options->frameskip);
	append(out, outSize, &used, "rewindEnable=%d\n", options->rewindEnable);
	append(out, outSize, &used, "rewindBufferCapacity=%d\n", options->rewindBufferCapacity);
	append(out, outSize, &used, "rewindBufferInterval=%d\n", options->rewindBufferInterval);
	uint32_t fpsBits;
	memcpy(&fpsBits, &options->fpsTarget, sizeof(fpsBits));
	append(out, outSize, &used, "fpsTarget=%08x\n", fpsBits);
	append(out, outSize, &used, "audioBuffers=%zu\n", options->audioBuffers);
	append(out, outSize, &used, "sampleRate=%u\n", options->sampleRate);
	append(out, outSize, &used, "fullscreen=%d\n", options->fullscreen);
	append(out, outSize, &used, "width=%d\n", options->width);
	append(out, outSize, &used, "height=%d\n", options->height);
	append(out, outSize, &used, "lockAspectRatio=%d\n", options->lockAspectRatio);
	append(out, outSize, &used, "lockIntegerScaling=%d\n", options->lockIntegerScaling);
	append(out, outSize, &used, "interframeBlending=%d\n", options->interframeBlending);
	append(out, outSize, &used, "resampleVideo=%d\n", options->resampleVideo);
	append(out, outSize, &used, "suspendScreensaver=%d\n", options->suspendScreensaver);
	appendString(out, outSize, &used, "shader", options->shader);
	appendString(out, outSize, &used, "savegamePath", options->savegamePath);
	appendString(out, outSize, &used, "savestatePath", options->savestatePath);
	appendString(out, outSize, &used, "screenshotPath", options->screenshotPath);
	appendString(out, outSize, &used, "patchPath", options->patchPath);
	appendString(out, outSize, &used, "cheatsPath", options->cheatsPath);
	append(out, outSize, &used, "volume=%d\n", options->volume);
	append(out, outSize, &used, "mute=%d\n", options->mute);
	append(out, outSize, &used, "videoSync=%d\n", options->videoSync);
	append(out, outSize, &used, "audioSync=%d\n", options->audioSync);
}

void oracle_config_load_defaults(void* handle, const void* opts) {
	mCoreConfigLoadDefaults(handle, opts);
}

void oracle_config_portable_ini_path(char* out, size_t outSize) {
	mCoreConfigPortableIniPath(out, outSize);
}

void oracle_config_portable_path(char* out, size_t outSize) {
	mCoreConfigPortablePath(out, outSize);
}

int oracle_config_is_portable(void) {
	return mCoreConfigIsPortable();
}
