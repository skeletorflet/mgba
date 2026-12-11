/* Test oracle for the GBA input platform info port.
 *
 * Compiles the unmodified src/gba/input.c and dumps GBAInputInfo, then drives a real
 * mInputMap initialized from it so the Rust platform info and map behavior can be compared. */

#include <mgba/core/input.h>
#include <mgba/internal/gba/input.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

const char* oracle_gba_platform_name(void) {
	return GBAInputInfo.platformName;
}

int oracle_gba_key_count(void) {
	return (int) GBAInputInfo.nKeys;
}

const char* oracle_gba_key_id(int index) {
	if (index < 0 || (size_t) index >= GBAInputInfo.nKeys) {
		return NULL;
	}
	return GBAInputInfo.keyId[index];
}

int oracle_gba_hat_up(void) {
	return GBAInputInfo.hat.up;
}

int oracle_gba_hat_right(void) {
	return GBAInputInfo.hat.right;
}

int oracle_gba_hat_down(void) {
	return GBAInputInfo.hat.down;
}

int oracle_gba_hat_left(void) {
	return GBAInputInfo.hat.left;
}

const int* oracle_gba_key_values(void) {
	static const int keys[] = {
		GBA_KEY_A,
		GBA_KEY_B,
		GBA_KEY_SELECT,
		GBA_KEY_START,
		GBA_KEY_RIGHT,
		GBA_KEY_LEFT,
		GBA_KEY_UP,
		GBA_KEY_DOWN,
		GBA_KEY_R,
		GBA_KEY_L,
	};
	return keys;
}

int oracle_gba_key_none(void) {
	return GBA_KEY_NONE;
}

int oracle_gba_key_max(void) {
	return GBA_KEY_MAX;
}

void* oracle_gba_map_new(void) {
	struct mInputMap* map = calloc(1, sizeof(*map));
	if (!map) {
		return NULL;
	}
	mInputMapInit(map, &GBAInputInfo);
	return map;
}

void oracle_gba_map_free(void* handle) {
	struct mInputMap* map = handle;
	if (!map) {
		return;
	}
	mInputMapDeinit(map);
	free(map);
}

int oracle_gba_map_num_maps(void* handle) {
	return (int) ((struct mInputMap*) handle)->numMaps;
}

int oracle_gba_map_info_is_global(void* handle) {
	return ((struct mInputMap*) handle)->info == &GBAInputInfo;
}

const char* oracle_gba_map_platform_name(void* handle) {
	return ((struct mInputMap*) handle)->info->platformName;
}

void oracle_gba_map_bind_key(void* handle, uint32_t type, int key, int input) {
	mInputBindKey((struct mInputMap*) handle, type, key, input);
}

int oracle_gba_map_key(void* handle, uint32_t type, int key) {
	return mInputMapKey((struct mInputMap*) handle, type, key);
}

int oracle_gba_map_key_bits(void* handle, uint32_t type, uint32_t bits, unsigned offset) {
	return mInputMapKeyBits((struct mInputMap*) handle, type, bits, offset);
}

int oracle_gba_map_query_binding(void* handle, uint32_t type, int input) {
	return mInputQueryBinding((struct mInputMap*) handle, type, input);
}
