#include <mgba/core/input.h>

#include <mgba-util/configuration.h>
#include <mgba-util/vfs.h>

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct OracleInput {
	struct mInputMap map;
	struct mInputPlatformInfo info;
	struct Configuration config;
	char** keys;
	char* platformName;
};

static char* copyString(const char* string) {
	if (!string) {
		return NULL;
	}
	size_t len = strlen(string) + 1;
	char* copy = malloc(len);
	if (copy) {
		memcpy(copy, string, len);
	}
	return copy;
}

static int copyOut(const char* value, char* out, size_t capacity) {
	if (!value) {
		return -1;
	}
	size_t len = strlen(value);
	if (out && capacity) {
		size_t n = len < capacity - 1 ? len : capacity - 1;
		memcpy(out, value, n);
		out[n] = '\0';
	}
	return (int) len;
}

void* oracle_input_new(const char* platformName, const char* const* keyIds, int nKeys,
	int hatUp, int hatRight, int hatDown, int hatLeft) {
	struct OracleInput* o = calloc(1, sizeof(*o));
	if (!o) {
		return NULL;
	}
	o->keys = calloc(nKeys ? (size_t) nKeys : 1, sizeof(char*));
	if (!o->keys) {
		free(o);
		return NULL;
	}
	int i;
	for (i = 0; i < nKeys; ++i) {
		o->keys[i] = copyString(keyIds[i]);
	}
	o->platformName = copyString(platformName);
	o->info.platformName = o->platformName;
	o->info.keyId = (const char**) o->keys;
	o->info.nKeys = (size_t) nKeys;
	o->info.hat = (struct mInputHatBindings) { hatUp, hatRight, hatDown, hatLeft };
	mInputMapInit(&o->map, &o->info);
	ConfigurationInit(&o->config);
	return o;
}

void oracle_input_free(void* handle) {
	struct OracleInput* o = handle;
	if (!o) {
		return;
	}
	mInputMapDeinit(&o->map);
	ConfigurationDeinit(&o->config);
	size_t i;
	for (i = 0; i < o->info.nKeys; ++i) {
		free(o->keys[i]);
	}
	free(o->keys);
	free(o->platformName);
	free(o);
}

int oracle_input_key_count(void* handle) {
	struct OracleInput* o = handle;
	return (int) o->info.nKeys;
}

void oracle_input_bind_key(void* handle, uint32_t type, int key, int input) {
	struct OracleInput* o = handle;
	mInputBindKey(&o->map, type, key, input);
}

void oracle_input_unbind_key(void* handle, uint32_t type, int input) {
	struct OracleInput* o = handle;
	mInputUnbindKey(&o->map, type, input);
}

void oracle_input_unbind_all_keys(void* handle, uint32_t type) {
	struct OracleInput* o = handle;
	mInputUnbindAllKeys(&o->map, type);
}

int oracle_input_key(void* handle, uint32_t type, int key) {
	struct OracleInput* o = handle;
	return mInputMapKey(&o->map, type, key);
}

int oracle_input_key_bits(void* handle, uint32_t type, uint32_t bits, unsigned offset) {
	struct OracleInput* o = handle;
	return mInputMapKeyBits(&o->map, type, bits, offset);
}

int oracle_input_query_binding(void* handle, uint32_t type, int input) {
	struct OracleInput* o = handle;
	return mInputQueryBinding(&o->map, type, input);
}

void oracle_input_bind_axis(void* handle, uint32_t type, int axis, int high, int low,
	int deadHigh, int deadLow) {
	struct OracleInput* o = handle;
	struct mInputAxis description = { high, low, (int16_t) deadHigh, (int16_t) deadLow };
	mInputBindAxis(&o->map, type, axis, &description);
}

void oracle_input_unbind_axis(void* handle, uint32_t type, int axis) {
	struct OracleInput* o = handle;
	mInputUnbindAxis(&o->map, type, axis);
}

void oracle_input_unbind_all_axes(void* handle, uint32_t type) {
	struct OracleInput* o = handle;
	mInputUnbindAllAxes(&o->map, type);
}

int oracle_input_map_axis(void* handle, uint32_t type, int axis, int value) {
	struct OracleInput* o = handle;
	return mInputMapAxis(&o->map, type, axis, (int16_t) value);
}

int oracle_input_map_axis_bit(void* handle, uint32_t type, int axis, int value) {
	struct OracleInput* o = handle;
	return mInputMapAxisBit(&o->map, type, axis, (int16_t) value);
}

int oracle_input_clear_axis(void* handle, uint32_t type, int axis, int keys) {
	struct OracleInput* o = handle;
	return mInputClearAxis(&o->map, type, axis, keys);
}

int oracle_input_query_axis(void* handle, uint32_t type, int axis, int* high, int* low,
	int* deadHigh, int* deadLow) {
	struct OracleInput* o = handle;
	const struct mInputAxis* description = mInputQueryAxis(&o->map, type, axis);
	if (!description) {
		return 0;
	}
	if (high) {
		*high = description->highDirection;
	}
	if (low) {
		*low = description->lowDirection;
	}
	if (deadHigh) {
		*deadHigh = description->deadHigh;
	}
	if (deadLow) {
		*deadLow = description->deadLow;
	}
	return 1;
}

struct AxisDump {
	int* axes;
	int* high;
	int* low;
	int* deadHigh;
	int* deadLow;
	int max;
	int count;
};

static void axisDumpHandler(int axis, const struct mInputAxis* description, void* user) {
	struct AxisDump* dump = user;
	if (dump->count < dump->max) {
		dump->axes[dump->count] = axis;
		dump->high[dump->count] = description->highDirection;
		dump->low[dump->count] = description->lowDirection;
		dump->deadHigh[dump->count] = description->deadHigh;
		dump->deadLow[dump->count] = description->deadLow;
	}
	++dump->count;
}

int oracle_input_enumerate_axes(void* handle, uint32_t type, int* axes, int* high, int* low,
	int* deadHigh, int* deadLow, int max) {
	struct OracleInput* o = handle;
	struct AxisDump dump = { axes, high, low, deadHigh, deadLow, max, 0 };
	mInputEnumerateAxes(&o->map, type, axisDumpHandler, &dump);
	return dump.count;
}

void oracle_input_bind_hat(void* handle, uint32_t type, int id, int up, int right, int down,
	int left) {
	struct OracleInput* o = handle;
	struct mInputHatBindings bindings = { up, right, down, left };
	mInputBindHat(&o->map, type, id, &bindings);
}

int oracle_input_query_hat(void* handle, uint32_t type, int id, int* up, int* right, int* down,
	int* left) {
	struct OracleInput* o = handle;
	struct mInputHatBindings bindings;
	if (!mInputQueryHat(&o->map, type, id, &bindings)) {
		return 0;
	}
	if (up) {
		*up = bindings.up;
	}
	if (right) {
		*right = bindings.right;
	}
	if (down) {
		*down = bindings.down;
	}
	if (left) {
		*left = bindings.left;
	}
	return 1;
}

int oracle_input_map_hat(void* handle, uint32_t type, int id, int direction) {
	struct OracleInput* o = handle;
	return mInputMapHat(&o->map, type, id, direction);
}

void oracle_input_unbind_hat(void* handle, uint32_t type, int id) {
	struct OracleInput* o = handle;
	mInputUnbindHat(&o->map, type, id);
}

void oracle_input_unbind_all_hats(void* handle, uint32_t type) {
	struct OracleInput* o = handle;
	mInputUnbindAllHats(&o->map, type);
}

int oracle_input_config_read(void* handle, const void* text, size_t size) {
	struct OracleInput* o = handle;
	ConfigurationDeinit(&o->config);
	ConfigurationInit(&o->config);
	struct VFile* vf = VFileMemChunk(text, size);
	if (!vf) {
		return 0;
	}
	bool ok = ConfigurationReadVFile(&o->config, vf);
	vf->close(vf);
	return ok;
}

int oracle_input_config_write(void* handle, char* out, size_t capacity) {
	struct OracleInput* o = handle;
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (!vf) {
		return -1;
	}
	ConfigurationWriteVFile(&o->config, vf);
	off_t size = vf->size(vf);
	if (size < 0) {
		vf->close(vf);
		return -1;
	}
	if (out && capacity) {
		vf->seek(vf, 0, SEEK_SET);
		size_t want = (size_t) size;
		size_t n = want < capacity - 1 ? want : capacity - 1;
		ssize_t read = vf->read(vf, out, n);
		n = read < 0 ? 0 : (size_t) read;
		out[n] = '\0';
	}
	vf->close(vf);
	return (int) size;
}

void oracle_input_config_set(void* handle, const char* section, const char* key,
	const char* value) {
	struct OracleInput* o = handle;
	ConfigurationSetValue(&o->config, section, key, value);
}

int oracle_input_config_get(void* handle, const char* section, const char* key, char* out,
	size_t capacity) {
	struct OracleInput* o = handle;
	return copyOut(ConfigurationGetValue(&o->config, section, key), out, capacity);
}

int oracle_input_load(void* handle, uint32_t type) {
	struct OracleInput* o = handle;
	return mInputMapLoad(&o->map, type, &o->config);
}

int oracle_input_save(void* handle, uint32_t type) {
	struct OracleInput* o = handle;
	mInputMapSave(&o->map, type, &o->config);
	return 1;
}

int oracle_input_profile_load(void* handle, uint32_t type, const char* profile) {
	struct OracleInput* o = handle;
	return mInputProfileLoad(&o->map, type, &o->config, profile);
}

int oracle_input_profile_save(void* handle, uint32_t type, const char* profile) {
	struct OracleInput* o = handle;
	mInputProfileSave(&o->map, type, &o->config, profile);
	return 1;
}

int oracle_input_get_preferred_type(void* handle, const char* platform, uint32_t type,
	int player, char* out, size_t capacity) {
	struct OracleInput* o = handle;
	return copyOut(mInputGetPreferredDeviceType(&o->config, platform, type, player), out,
		capacity);
}

int oracle_input_get_preferred_serial(void* handle, const char* platform, uint32_t type,
	int player, char* out, size_t capacity) {
	struct OracleInput* o = handle;
	return copyOut(mInputGetPreferredDeviceSerial(&o->config, platform, type, player), out,
		capacity);
}

void oracle_input_set_preferred_type(void* handle, const char* platform, uint32_t type,
	int player, const char* value) {
	struct OracleInput* o = handle;
	mInputSetPreferredDeviceType(&o->config, platform, type, player, value);
}

void oracle_input_set_preferred_serial(void* handle, const char* platform, uint32_t type,
	int player, const char* value) {
	struct OracleInput* o = handle;
	mInputSetPreferredDeviceSerial(&o->config, platform, type, player, value);
}

int oracle_input_get_custom(void* handle, const char* platform, uint32_t type, const char* key,
	const char* profile, char* out, size_t capacity) {
	struct OracleInput* o = handle;
	return copyOut(mInputGetCustomValue(&o->config, platform, type, key, profile), out, capacity);
}

void oracle_input_set_custom(void* handle, const char* platform, uint32_t type, const char* key,
	const char* value, const char* profile) {
	struct OracleInput* o = handle;
	mInputSetCustomValue(&o->config, platform, type, key, value, profile);
}
