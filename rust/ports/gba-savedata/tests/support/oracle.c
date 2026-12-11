/* Test oracle for the GBA savedata port.
 *
 * Compiles the unmodified src/gba/savedata.c against a fake core: an in-memory VFile standing
 * in for the save medium, a single-event timing scheduler and the two core-callback list
 * accessors the mCALLBACKS_INVOKE macro needs. The oracle exposes every savedata field the
 * differential tests compare, plus the serialized savestate. */

#include <mgba/core/core.h>
#include <mgba/core/interface.h>
#include <mgba/core/timing.h>
#include <mgba/internal/defines.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/savedata.h>
#include <mgba/internal/gba/serialize.h>
#include <mgba-util/memory.h>
#include <mgba-util/vfs.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* ------------------------------------------------------------------------- */
/* Logging: savedata.c only logs.                                             */

int mLogGenerateCategory(const char* name, const char* id) {
	UNUSED(name);
	UNUSED(id);
	return 0;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	UNUSED(category);
	UNUSED(level);
	UNUSED(format);
}

/* ------------------------------------------------------------------------- */
/* Vector accessors for mCoreCallbacksList (no vector.c in the link).          */

size_t mCoreCallbacksListSize(const struct mCoreCallbacksList* vector) {
	return vector->size;
}

const struct mCoreCallbacks* mCoreCallbacksListGetConstPointer(
    const struct mCoreCallbacksList* vector, size_t location) {
	return &vector->vector[location];
}

/* ------------------------------------------------------------------------- */
/* Memory helpers used by the no-VFile paths.                                 */

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size);
}

void mappedMemoryFree(void* memory, size_t size) {
	UNUSED(size);
	free(memory);
}

/* ------------------------------------------------------------------------- */
/* Timing: one event is either armed or not.                                  */

void mTimingSchedule(struct mTiming* timing, struct mTimingEvent* event, int32_t when) {
	event->when = timing->masterCycles + (uint32_t) *timing->relativeCycles + (uint32_t) when;
	event->next = (struct mTimingEvent*) 1;
}

void mTimingDeschedule(struct mTiming* timing, struct mTimingEvent* event) {
	UNUSED(timing);
	event->next = NULL;
}

bool mTimingIsScheduled(const struct mTiming* timing, const struct mTimingEvent* event) {
	UNUSED(timing);
	return event->next != NULL;
}

int32_t mTimingCurrentTime(const struct mTiming* timing) {
	return (int32_t) (timing->masterCycles + (uint32_t) *timing->relativeCycles);
}

/* ------------------------------------------------------------------------- */
/* Oracle state.                                                              */

struct OracleVFile;

struct Oracle {
	struct GBA gba;
	int32_t relativeCycles;
	struct OracleVFile* vf;
	struct GBASerializedState* state;
	struct mCoreCallbacks callbacks;
	bool hasState;
	uint32_t blocksChanged;
	uint32_t syncs;
	bool writeable;
};

static void oracleMemoryBlocksChanged(void* context);

/* ------------------------------------------------------------------------- */
/* In-memory VFile.                                                           */

struct OracleVFile {
	struct VFile d;
	struct Oracle* owner;
	uint8_t* data;
	size_t size;
	size_t capacity;
	size_t offset;
};

static void vfReserve(struct OracleVFile* vf, size_t size) {
	if (size <= vf->capacity) {
		if (size > vf->size) {
			memset(&vf->data[vf->size], 0, size - vf->size);
		}
		vf->size = size;
		return;
	}
	size_t capacity = vf->capacity ? vf->capacity : 0x100;
	while (capacity < size) {
		capacity <<= 1;
	}
	uint8_t* data = calloc(1, capacity);
	if (vf->data) {
		memcpy(data, vf->data, vf->size);
		free(vf->data);
	}
	vf->data = data;
	vf->capacity = capacity;
	vf->size = size;
}

static bool vfClose(struct VFile* vf) {
	UNUSED(vf);
	return true;
}

static off_t vfSeek(struct VFile* vf, off_t offset, int whence) {
	struct OracleVFile* mem = (struct OracleVFile*) vf;
	int64_t position;
	switch (whence) {
	case SEEK_SET:
		position = offset;
		break;
	case SEEK_CUR:
		position = (int64_t) mem->offset + offset;
		break;
	case SEEK_END:
		position = (int64_t) mem->size + offset;
		break;
	default:
		return -1;
	}
	if (position < 0 || (uint64_t) position > mem->size) {
		return -1;
	}
	mem->offset = (size_t) position;
	return (off_t) position;
}

static ssize_t vfRead(struct VFile* vf, void* buffer, size_t size) {
	struct OracleVFile* mem = (struct OracleVFile*) vf;
	if (mem->offset >= mem->size) {
		return 0;
	}
	size_t available = mem->size - mem->offset;
	if (size > available) {
		size = available;
	}
	memcpy(buffer, &mem->data[mem->offset], size);
	mem->offset += size;
	return (ssize_t) size;
}

static ssize_t vfWrite(struct VFile* vf, const void* buffer, size_t size) {
	struct OracleVFile* mem = (struct OracleVFile*) vf;
	size_t end = mem->offset + size;
	if (end > mem->size) {
		vfReserve(mem, end);
	}
	memcpy(&mem->data[mem->offset], buffer, size);
	mem->offset = end;
	return (ssize_t) size;
}

static void* vfMap(struct VFile* vf, size_t size, int flags) {
	struct OracleVFile* mem = (struct OracleVFile*) vf;
	UNUSED(flags);
	if (size > mem->size) {
		return NULL;
	}
	return mem->data;
}

static void vfUnmap(struct VFile* vf, void* memory, size_t size) {
	UNUSED(vf);
	UNUSED(memory);
	UNUSED(size);
}

static void vfTruncate(struct VFile* vf, size_t size) {
	struct OracleVFile* mem = (struct OracleVFile*) vf;
	vfReserve(mem, size);
}

static ssize_t vfSize(struct VFile* vf) {
	return (ssize_t) ((struct OracleVFile*) vf)->size;
}

static bool vfSync(struct VFile* vf, void* buffer, size_t size) {
	UNUSED(buffer);
	UNUSED(size);
	++((struct OracleVFile*) vf)->owner->syncs;
	return true;
}

static struct OracleVFile* vfCreate(const uint8_t* bytes, size_t size) {
	struct OracleVFile* mem = calloc(1, sizeof(*mem));
	if (!mem) {
		abort();
	}
	mem->owner = NULL;
	mem->d.close = vfClose;
	mem->d.seek = vfSeek;
	mem->d.read = vfRead;
	mem->d.write = vfWrite;
	mem->d.map = vfMap;
	mem->d.unmap = vfUnmap;
	mem->d.truncate = vfTruncate;
	mem->d.size = vfSize;
	mem->d.sync = vfSync;
	if (size) {
		vfReserve(mem, size);
		memcpy(mem->data, bytes, size);
	}
	return mem;
}

void* oracle_new(const uint8_t* bytes, size_t size) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		abort();
	}
	oracle->gba.timing.relativeCycles = &oracle->relativeCycles;
	oracle->gba.memory.savedata.p = &oracle->gba;
	oracle->vf = vfCreate(bytes, size);
	oracle->vf->owner = oracle;
	oracle->writeable = true;
	oracle->callbacks.context = oracle;
	oracle->callbacks.memoryBlocksChanged = oracleMemoryBlocksChanged;
	oracle->gba.coreCallbacks.vector = &oracle->callbacks;
	oracle->gba.coreCallbacks.size = 1;
	oracle->gba.coreCallbacks.capacity = 1;
	GBASavedataInit(&oracle->gba.memory.savedata, &oracle->vf->d);
	return oracle;
}

void oracle_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	free(oracle->state);
	free(oracle->vf->data);
	free(oracle->vf);
	free(oracle);
}

static struct GBASavedata* savedata(void* handle) {
	return &((struct Oracle*) handle)->gba.memory.savedata;
}

void oracle_set_time(void* handle, int32_t time) {
	struct Oracle* oracle = handle;
	oracle->gba.timing.masterCycles = (uint32_t) time;
	oracle->relativeCycles = 0;
}

int32_t oracle_time(void* handle) {
	return mTimingCurrentTime(&((struct Oracle*) handle)->gba.timing);
}

void oracle_advance(void* handle, int32_t cycles) {
	struct Oracle* oracle = handle;
	oracle->gba.timing.masterCycles += (uint32_t) cycles;
}

void oracle_fire_dust(void* handle) {
	savedata(handle)->dust.next = NULL;
}

bool oracle_dust_scheduled(void* handle) {
	return mTimingIsScheduled(&((struct Oracle*) handle)->gba.timing, &savedata(handle)->dust);
}

uint32_t oracle_dust_when(void* handle) {
	return savedata(handle)->dust.when;
}

void oracle_reset(void* handle) {
	GBASavedataReset(savedata(handle));
}

void oracle_deinit(void* handle) {
	GBASavedataDeinit(savedata(handle));
}

void oracle_force_type(void* handle, int type) {
	GBASavedataForceType(savedata(handle), (enum GBASavedataType) type);
}

void oracle_init_flash(void* handle) {
	GBASavedataInitFlash(savedata(handle));
}

void oracle_init_eeprom(void* handle) {
	GBASavedataInitEEPROM(savedata(handle));
}

void oracle_init_sram(void* handle) {
	GBASavedataInitSRAM(savedata(handle));
}

void oracle_init_sram512(void* handle) {
	GBASavedataInitSRAM512(savedata(handle));
}

uint8_t oracle_read_flash(void* handle, uint16_t address) {
	return GBASavedataReadFlash(savedata(handle), address);
}

void oracle_write_flash(void* handle, uint16_t address, uint8_t value) {
	GBASavedataWriteFlash(savedata(handle), address, value);
}

uint16_t oracle_read_eeprom(void* handle) {
	return GBASavedataReadEEPROM(savedata(handle));
}

void oracle_write_eeprom(void* handle, uint16_t value, uint32_t size) {
	GBASavedataWriteEEPROM(savedata(handle), value, size);
}

size_t oracle_size(void* handle) {
	return GBASavedataSize(savedata(handle));
}

void oracle_clean(void* handle, uint32_t frameCount) {
	GBASavedataClean(savedata(handle), frameCount);
}

int oracle_type(void* handle) {
	return (int) savedata(handle)->type;
}

int oracle_command(void* handle) {
	return (int) savedata(handle)->command;
}

int oracle_flash_state(void* handle) {
	return (int) savedata(handle)->flashState;
}

int oracle_read_bits(void* handle) {
	return savedata(handle)->readBitsRemaining;
}

uint32_t oracle_read_address(void* handle) {
	return savedata(handle)->readAddress;
}

uint32_t oracle_write_address(void* handle) {
	return savedata(handle)->writeAddress;
}

size_t oracle_bank(void* handle) {
	struct GBASavedata* sd = savedata(handle);
	if (!sd->data || !sd->currentBank) {
		return (size_t) -1;
	}
	return (size_t) (sd->currentBank - sd->data);
}

uint32_t oracle_settling(void* handle) {
	return savedata(handle)->settling;
}

int oracle_mapped(void* handle) {
	return savedata(handle)->data != NULL;
}

void oracle_mark_dirty(void* handle) {
	savedata(handle)->dirty |= mSAVEDATA_DIRT_NEW;
}

int oracle_dirty(void* handle) {
	return savedata(handle)->dirty;
}

uint32_t oracle_dirt_age(void* handle) {
	return savedata(handle)->dirtAge;
}

uint32_t oracle_blocks_changed(void* handle) {
	return ((struct Oracle*) handle)->blocksChanged;
}

uint32_t oracle_syncs(void* handle) {
	return ((struct Oracle*) handle)->syncs;
}

void oracle_set_writeable(void* handle, bool writeable) {
	struct Oracle* oracle = handle;
	oracle->writeable = writeable;
	savedata(handle)->mapMode = writeable ? MAP_WRITE : MAP_READ;
}

size_t oracle_save_size(void* handle) {
	return ((struct Oracle*) handle)->vf->size;
}

uint8_t oracle_save_at(void* handle, size_t offset) {
	struct OracleVFile* vf = ((struct Oracle*) handle)->vf;
	if (offset >= vf->size) {
		return 0;
	}
	return vf->data[offset];
}

void oracle_save_dump(void* handle, uint8_t* out, size_t size) {
	struct OracleVFile* vf = ((struct Oracle*) handle)->vf;
	if (size > vf->size) {
		size = vf->size;
	}
	memcpy(out, vf->data, size);
}

/* ------------------------------------------------------------------------- */
/* Savestate.                                                                 */

static struct GBASerializedState* oracleState(struct Oracle* oracle) {
	if (!oracle->state) {
		oracle->state = calloc(1, sizeof(*oracle->state));
		if (!oracle->state) {
			abort();
		}
	}
	return oracle->state;
}

void oracle_serialize(void* handle) {
	struct Oracle* oracle = handle;
	GBASavedataSerialize(savedata(handle), oracleState(oracle));
	oracle->hasState = true;
}

void oracle_copy_state(void* dest, void* src) {
	struct Oracle* out = dest;
	struct Oracle* in = src;
	memcpy(oracleState(out), oracleState(in), sizeof(*out->state));
	out->hasState = true;
}

void oracle_deserialize(void* handle) {
	struct Oracle* oracle = handle;
	GBASavedataDeserialize(savedata(handle), oracleState(oracle));
}

int oracle_state_type(void* handle) {
	return ((struct Oracle*) handle)->state->savedata.type;
}

int oracle_state_command(void* handle) {
	return ((struct Oracle*) handle)->state->savedata.command;
}

int oracle_state_flash_state(void* handle) {
	return GBASerializedSavedataFlagsGetFlashState(
	    ((struct Oracle*) handle)->state->savedata.flags);
}

int oracle_state_flash_bank(void* handle) {
	return GBASerializedSavedataFlagsGetFlashBank(
	    ((struct Oracle*) handle)->state->savedata.flags);
}

int oracle_state_dust_settling(void* handle) {
	return GBASerializedSavedataFlagsIsDustSettling(
	    ((struct Oracle*) handle)->state->savedata.flags);
}

uint32_t oracle_state_settling_dust(void* handle) {
	return ((struct Oracle*) handle)->state->savedata.settlingDust;
}

int oracle_state_read_bits(void* handle) {
	return ((struct Oracle*) handle)->state->savedata.readBitsRemaining;
}

uint32_t oracle_state_read_address(void* handle) {
	return ((struct Oracle*) handle)->state->savedata.readAddress;
}

uint32_t oracle_state_write_address(void* handle) {
	return ((struct Oracle*) handle)->state->savedata.writeAddress;
}

uint32_t oracle_state_settling(void* handle) {
	return ((struct Oracle*) handle)->state->savedata.settlingSector;
}

/* mCALLBACKS_INVOKE walks gba.coreCallbacks; the oracle installs one entry so the
 * memoryBlocksChanged callback bookkeeping is observable. */

static void oracleMemoryBlocksChanged(void* context) {
	++((struct Oracle*) context)->blocksChanged;
}
