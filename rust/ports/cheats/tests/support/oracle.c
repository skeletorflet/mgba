#include <mgba/core/cheats.h>

#include <mgba/core/core.h>
#include <mgba/core/log.h>
#include <mgba/internal/gb/cheats.h>
#include <mgba/internal/gba/cheats.h>
#include <mgba/internal/gba/gba.h>
#include <mgba-util/string.h>
#include <mgba-util/vfs.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/*
 * Stubs for the parts of the emulator the cheat code references. The oracle only needs the
 * cheat device itself; breakpoints, logging and the core memory-block lookup are inert.
 */

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

int mLogGenerateCategory(const char* name, const char* id) {
	(void) name;
	(void) id;
	return 0;
}

void GBASetBreakpoint(struct GBA* gba, struct mCPUComponent* component, uint32_t address,
	enum ExecutionMode mode, uint32_t* opcode) {
	(void) gba;
	(void) component;
	(void) address;
	(void) mode;
	(void) opcode;
}

void GBAClearBreakpoint(struct GBA* gba, uint32_t address, enum ExecutionMode mode,
	uint32_t opcode) {
	(void) gba;
	(void) address;
	(void) mode;
	(void) opcode;
}

static const struct mCoreMemoryBlock _block = {
	.start = 0,
	.end = 0xFFFFFFFF,
	.size = 0xFFFFFFFF,
	.maxSegment = 4,
};

const struct mCoreMemoryBlock* mCoreGetMemoryBlockInfo(const struct mCore* core, uint32_t address) {
	(void) core;
	(void) address;
	return &_block;
}

struct FakeCore {
	struct mCore d;
	uint8_t mem[0x10000];
};

static size_t _busIndex(uint32_t address) {
	return address & 0xFFFF;
}

static size_t _rawIndex(uint32_t address, int segment) {
	return (address + (uint32_t) segment * 0x4001) & 0xFFFF;
}

static uint32_t _read8(struct FakeCore* core, size_t index) {
	return core->mem[index];
}

static uint32_t _busRead8(struct mCore* core, uint32_t address) {
	return _read8((struct FakeCore*) core, _busIndex(address));
}

static uint32_t _busRead16(struct mCore* core, uint32_t address) {
	return _busRead8(core, address) | (_busRead8(core, address + 1) << 8);
}

static uint32_t _busRead32(struct mCore* core, uint32_t address) {
	return _busRead16(core, address) | (_busRead16(core, address + 2) << 16);
}

static void _write8(struct FakeCore* core, size_t index, uint8_t value) {
	core->mem[index] = value;
}

static void _busWrite8(struct mCore* core, uint32_t address, uint8_t value) {
	_write8((struct FakeCore*) core, _busIndex(address), value);
}

static void _busWrite16(struct mCore* core, uint32_t address, uint16_t value) {
	_busWrite8(core, address, value & 0xFF);
	_busWrite8(core, address + 1, value >> 8);
}

static void _busWrite32(struct mCore* core, uint32_t address, uint32_t value) {
	_busWrite16(core, address, value & 0xFFFF);
	_busWrite16(core, address + 2, value >> 16);
}

static uint32_t _rawRead8(struct mCore* core, uint32_t address, int segment) {
	return _read8((struct FakeCore*) core, _rawIndex(address, segment));
}

static uint32_t _rawRead16(struct mCore* core, uint32_t address, int segment) {
	return _rawRead8(core, address, segment) | (_rawRead8(core, address + 1, segment) << 8);
}

static uint32_t _rawRead32(struct mCore* core, uint32_t address, int segment) {
	return _rawRead16(core, address, segment) | (_rawRead16(core, address + 2, segment) << 16);
}

static void _rawWrite8(struct mCore* core, uint32_t address, int segment, uint8_t value) {
	_write8((struct FakeCore*) core, _rawIndex(address, segment), value);
}

static void _rawWrite16(struct mCore* core, uint32_t address, int segment, uint16_t value) {
	_rawWrite8(core, address, segment, value & 0xFF);
	_rawWrite8(core, address + 1, segment, value >> 8);
}

static void _rawWrite32(struct mCore* core, uint32_t address, int segment, uint32_t value) {
	_rawWrite16(core, address, segment, value & 0xFFFF);
	_rawWrite16(core, address + 2, segment, value >> 16);
}

struct Oracle {
	struct mCheatDevice* device;
	struct FakeCore* core;
};

static struct mCheatSet* _setAt(struct Oracle* o, size_t index) {
	return *mCheatSetsGetPointer(&o->device->cheats, index);
}

void* oracle_cheats_new(int platform, const void* memory, size_t size) {
	struct Oracle* o = calloc(1, sizeof(*o));
	if (!o) {
		return NULL;
	}
	o->core = calloc(1, sizeof(*o->core));
	if (!o->core) {
		free(o);
		return NULL;
	}
	if (size > sizeof(o->core->mem)) {
		size = sizeof(o->core->mem);
	}
	if (memory) {
		memcpy(o->core->mem, memory, size);
	}
	o->core->d.busRead8 = _busRead8;
	o->core->d.busRead16 = _busRead16;
	o->core->d.busRead32 = _busRead32;
	o->core->d.busWrite8 = _busWrite8;
	o->core->d.busWrite16 = _busWrite16;
	o->core->d.busWrite32 = _busWrite32;
	o->core->d.rawRead8 = _rawRead8;
	o->core->d.rawRead16 = _rawRead16;
	o->core->d.rawRead32 = _rawRead32;
	o->core->d.rawWrite8 = _rawWrite8;
	o->core->d.rawWrite16 = _rawWrite16;
	o->core->d.rawWrite32 = _rawWrite32;

	if (platform == 1) {
		o->device = GBACheatDeviceCreate();
	} else {
		o->device = GBCheatDeviceCreate();
	}
	o->device->p = &o->core->d;
	return o;
}

void oracle_cheats_free(struct Oracle* o) {
	if (!o) {
		return;
	}
	if (o->device) {
		mCheatDeviceDestroy(o->device);
	}
	free(o->core);
	free(o);
}

size_t oracle_set_count(struct Oracle* o) {
	return mCheatSetsSize(&o->device->cheats);
}

int oracle_create_set(struct Oracle* o, const char* name) {
	struct mCheatSet* set = o->device->createSet(o->device, name);
	// The C vectors only zero their initial capacity. Grow and clear them up front so fields
	// the parsers leave unset are deterministic, matching the Rust defaults.
	mCheatListEnsureCapacity(&set->list, 64);
	memset(set->list.vector, 0, set->list.capacity * sizeof(*set->list.vector));
	mCheatPatchListEnsureCapacity(&set->romPatches, 64);
	memset(set->romPatches.vector, 0,
		set->romPatches.capacity * sizeof(*set->romPatches.vector));
	mCheatAddSet(o->device, set);
	return (int) (mCheatSetsSize(&o->device->cheats) - 1);
}

void oracle_remove_set(struct Oracle* o, size_t index) {
	struct mCheatSet* set = _setAt(o, index);
	mCheatRemoveSet(o->device, set);
	mCheatSetDeinit(set);
}

void oracle_clear(struct Oracle* o) {
	mCheatDeviceClear(o->device);
}

int oracle_add_line(struct Oracle* o, size_t index, const char* line, int type) {
	return mCheatAddLine(_setAt(o, index), line, type) ? 1 : 0;
}

void oracle_set_enabled(struct Oracle* o, size_t index, int enabled) {
	_setAt(o, index)->enabled = enabled != 0;
}

int oracle_set_enabled_value(struct Oracle* o, size_t index) {
	return _setAt(o, index)->enabled ? 1 : 0;
}

int oracle_set_name(struct Oracle* o, size_t index, char* out, size_t capacity) {
	struct mCheatSet* set = _setAt(o, index);
	const char* name = set->name ? set->name : "";
	size_t len = strlen(name);
	if (out && capacity) {
		size_t n = len < capacity - 1 ? len : capacity - 1;
		memcpy(out, name, n);
		out[n] = '\0';
	}
	return (int) len;
}

size_t oracle_cheat_count(struct Oracle* o, size_t index) {
	return mCheatListSize(&_setAt(o, index)->list);
}

int64_t oracle_cheat_field(struct Oracle* o, size_t index, size_t cheatIndex, int field) {
	struct mCheat* cheat = mCheatListGetPointer(&_setAt(o, index)->list, cheatIndex);
	switch (field) {
	case 0:
		return cheat->type;
	case 1:
		return cheat->width;
	case 2:
		return cheat->address;
	case 3:
		return cheat->operand;
	case 4:
		return cheat->repeat;
	case 5:
		return cheat->negativeRepeat;
	case 6:
		return cheat->addressOffset;
	case 7:
		return cheat->operandOffset;
	default:
		return 0;
	}
}

void oracle_add_cheat(struct Oracle* o, size_t index, int type, int width, uint32_t address,
	uint32_t operand, uint32_t repeat, uint32_t negativeRepeat, int32_t addressOffset,
	int32_t operandOffset) {
	struct mCheat* cheat = mCheatListAppend(&_setAt(o, index)->list);
	memset(cheat, 0, sizeof(*cheat));
	cheat->type = (enum mCheatType) type;
	cheat->width = width;
	cheat->address = address;
	cheat->operand = operand;
	cheat->repeat = repeat;
	cheat->negativeRepeat = negativeRepeat;
	cheat->addressOffset = addressOffset;
	cheat->operandOffset = operandOffset;
}

size_t oracle_patch_count(struct Oracle* o, size_t index) {
	return mCheatPatchListSize(&_setAt(o, index)->romPatches);
}

int64_t oracle_patch_field(struct Oracle* o, size_t index, size_t patchIndex, int field) {
	struct mCheatPatch* patch =
		mCheatPatchListGetPointer(&_setAt(o, index)->romPatches, patchIndex);
	switch (field) {
	case 0:
		return patch->address;
	case 1:
		return patch->segment;
	case 2:
		return patch->value;
	case 3:
		return patch->width;
	case 4:
		return patch->applied ? 1 : 0;
	case 5:
		return patch->checkValue;
	case 6:
		return patch->check ? 1 : 0;
	default:
		return 0;
	}
}

void oracle_add_patch(struct Oracle* o, size_t index, uint32_t address, int segment,
	uint32_t value, int width, int applied, uint32_t checkValue, int check) {
	struct mCheatPatch* patch = mCheatPatchListAppend(&_setAt(o, index)->romPatches);
	memset(patch, 0, sizeof(*patch));
	patch->address = address;
	patch->segment = segment;
	patch->value = value;
	patch->width = width;
	patch->applied = applied != 0;
	patch->checkValue = checkValue;
	patch->check = check != 0;
}

size_t oracle_line_count(struct Oracle* o, size_t index) {
	return StringListSize(&_setAt(o, index)->lines);
}

int oracle_line_get(struct Oracle* o, size_t index, size_t line, char* out, size_t capacity) {
	const char* text = *StringListGetPointer(&_setAt(o, index)->lines, line);
	size_t len = strlen(text);
	if (out && capacity) {
		size_t n = len < capacity - 1 ? len : capacity - 1;
		memcpy(out, text, n);
		out[n] = '\0';
	}
	return (int) len;
}

int oracle_parse_file(struct Oracle* o, const void* data, size_t size) {
	struct VFile* vf = VFileFromConstMemory(data, size);
	if (!vf) {
		return 0;
	}
	int result = mCheatParseFile(o->device, vf) ? 1 : 0;
	vf->close(vf);
	return result;
}

int oracle_parse_libretro(struct Oracle* o, const void* data, size_t size) {
	struct VFile* vf = VFileFromConstMemory(data, size);
	if (!vf) {
		return 0;
	}
	int result = mCheatParseLibretroFile(o->device, vf) ? 1 : 0;
	vf->close(vf);
	return result;
}

int oracle_parse_ezf(struct Oracle* o, const void* data, size_t size) {
	struct VFile* vf = VFileFromConstMemory(data, size);
	if (!vf) {
		return 0;
	}
	int result = mCheatParseEZFChtFile(o->device, vf) ? 1 : 0;
	vf->close(vf);
	return result;
}

int oracle_save_file(struct Oracle* o, void* output, size_t capacity) {
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (!vf) {
		return -1;
	}
	mCheatSaveFile(o->device, vf);
	ssize_t size = vf->size(vf);
	if (size < 0) {
		size = 0;
	}
	vf->seek(vf, 0, SEEK_SET);
	if (output && capacity) {
		ssize_t read = vf->read(vf, output, (size_t) size > capacity ? capacity : (size_t) size);
		(void) read;
	}
	vf->close(vf);
	return (int) size;
}

void oracle_refresh(struct Oracle* o, size_t index) {
	mCheatRefresh(o->device, _setAt(o, index));
}

void oracle_press_button(struct Oracle* o, int down) {
	mCheatPressButton(o->device, down != 0);
}

void oracle_memory(struct Oracle* o, void* output, size_t size) {
	if (size > sizeof(o->core->mem)) {
		size = sizeof(o->core->mem);
	}
	memcpy(output, o->core->mem, size);
}
