/* Includes the core cheat device so the oracle can inspect `struct mCheatPatchedMem`,
 * which is private to that translation unit. */

#include <mgba/core/cheats.h>

#include "../../../../../src/core/cheats.c"

size_t oracle_device_unpatched_count(struct mCheatDevice* device) {
	return TableSize(&device->unpatchedMemory);
}

int64_t oracle_device_unpatched_field(struct mCheatDevice* device, size_t index, int field) {
	struct TableIterator iter;
	if (!TableIteratorStart(&device->unpatchedMemory, &iter)) {
		return -1;
	}
	size_t i = 0;
	while (i < index) {
		if (!TableIteratorNext(&device->unpatchedMemory, &iter)) {
			return -1;
		}
		++i;
	}
	uint32_t key = TableIteratorGetKey(&device->unpatchedMemory, &iter);
	struct mCheatPatchedMem* value = TableIteratorGetValue(&device->unpatchedMemory, &iter);
	switch (field) {
	case 0:
		return key;
	case 1:
		return value->originalValue;
	case 2:
		return value->refs;
	case 3:
		return value->dirty ? 1 : 0;
	default:
		return -1;
	}
}
