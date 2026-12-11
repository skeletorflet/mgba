/* Test oracle for the GBA GameShark/Xploder snapshot port.
 *
 * src/gba/sharkport.c is the real C implementation. This file supplies the rest of the machine:
 * a fake cartridge header, the save medium bytes, the savedata type/size helpers and an
 * in-memory VFile for both the snapshot and the save medium. It also freezes time()/localtime()
 * (redirected by build.rs) so GBASavedataExportSharkPort emits deterministic timestamp bytes.
 *
 * sharkport.c only uses savedata->type, GBASavedataSize, GBASavedataForceType,
 * savedata->data, savedata->vf->sync and the VFile read/seek/size calls. The two savedata
 * helpers are reproduced here so the link stays limited to the unit under test; the oracle keeps
 * the save medium in one fixed 128 KiB buffer, which covers every type.
 */

#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/sharkport.h>
#include <mgba-util/vfs.h>

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define ORACLE_SAVE_CAPACITY GBA_SIZE_FLASH1M
#define ORACLE_ROM_CAPACITY 0x100
#define ORACLE_FIXED_EPOCH ((time_t) 1765440000)

struct Oracle;

struct OracleVFile {
	struct VFile d;
	uint8_t* data;
	size_t size;
	size_t capacity;
	size_t offset;
};

struct OracleSaveVFile {
	struct VFile d;
	struct Oracle* owner;
};

struct Oracle {
	struct GBA gba;
	uint32_t rom[ORACLE_ROM_CAPACITY / 4];
	uint8_t saveData[ORACLE_SAVE_CAPACITY];
	struct OracleSaveVFile saveVf;
	uint32_t syncs;
	size_t syncSize;
};

/* ------------------------------------------------------------------------- */
/* Deterministic clock. build.rs rewrites time/localtime to these names.      */

time_t oracle_fixed_time(time_t* out) {
	if (out) {
		*out = ORACLE_FIXED_EPOCH;
	}
	return ORACLE_FIXED_EPOCH;
}

struct tm* oracle_fixed_localtime(const time_t* clock) {
	(void) clock;
	static struct tm value;
	memset(&value, 0, sizeof(value));
	value.tm_year = 126; /* 2026 */
	value.tm_mon = 11; /* December */
	value.tm_mday = 11;
	value.tm_hour = 12;
	value.tm_min = 34;
	value.tm_sec = 56;
	value.tm_isdst = 0;
	return &value;
}

/* ------------------------------------------------------------------------- */
/* In-memory VFile with disk-like seek: offsets past EOF are allowed.        */

static void vfReserve(struct OracleVFile* vf, size_t size) {
	if (size <= vf->capacity) {
		if (size > vf->size) {
			memset(vf->data + vf->size, 0, size - vf->size);
		}
		vf->size = size;
		return;
	}
	size_t capacity = vf->capacity ? vf->capacity : 0x100;
	while (capacity < size) {
		capacity <<= 1;
	}
	uint8_t* data = calloc(1, capacity);
	if (!data) {
		abort();
	}
	if (vf->data) {
		memcpy(data, vf->data, vf->size);
		free(vf->data);
	}
	vf->data = data;
	vf->capacity = capacity;
	vf->size = size;
}

static bool vfClose(struct VFile* vf) {
	(void) vf;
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
	if (position < 0) {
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
	memcpy(buffer, mem->data + mem->offset, size);
	mem->offset += size;
	return (ssize_t) size;
}

static ssize_t vfWrite(struct VFile* vf, const void* buffer, size_t size) {
	struct OracleVFile* mem = (struct OracleVFile*) vf;
	size_t end = mem->offset + size;
	if (end > mem->size) {
		vfReserve(mem, end);
	}
	memcpy(mem->data + mem->offset, buffer, size);
	mem->offset = end;
	return (ssize_t) size;
}

static void* vfMap(struct VFile* vf, size_t size, int flags) {
	struct OracleVFile* mem = (struct OracleVFile*) vf;
	(void) flags;
	return size <= mem->size ? mem->data : NULL;
}

static void vfUnmap(struct VFile* vf, void* memory, size_t size) {
	(void) vf;
	(void) memory;
	(void) size;
}

static void vfTruncate(struct VFile* vf, size_t size) {
	struct OracleVFile* mem = (struct OracleVFile*) vf;
	if (size > mem->size) {
		vfReserve(mem, size);
	} else {
		mem->size = size;
		if (mem->offset > size) {
			mem->offset = size;
		}
	}
}

static ssize_t vfSize(struct VFile* vf) {
	return (ssize_t) ((struct OracleVFile*) vf)->size;
}

static bool vfSync(struct VFile* vf, void* buffer, size_t size) {
	(void) vf;
	(void) buffer;
	(void) size;
	return true;
}

static struct OracleVFile* vfCreate(const uint8_t* bytes, size_t size) {
	struct OracleVFile* mem = calloc(1, sizeof(*mem));
	if (!mem) {
		abort();
	}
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
		if (bytes) {
			memcpy(mem->data, bytes, size);
		}
	}
	return mem;
}

static void vfFree(struct OracleVFile* vf) {
	free(vf->data);
	free(vf);
}

/* ------------------------------------------------------------------------- */
/* Savedata helpers the unit under test calls.                               */

size_t GBASavedataSize(const struct GBASavedata* savedata) {
	switch (savedata->type) {
	case GBA_SAVEDATA_SRAM:
		return GBA_SIZE_SRAM;
	case GBA_SAVEDATA_SRAM512:
		return GBA_SIZE_SRAM512;
	case GBA_SAVEDATA_FLASH512:
		return GBA_SIZE_FLASH512;
	case GBA_SAVEDATA_FLASH1M:
		return GBA_SIZE_FLASH1M;
	case GBA_SAVEDATA_EEPROM:
		return GBA_SIZE_EEPROM;
	case GBA_SAVEDATA_EEPROM512:
		return GBA_SIZE_EEPROM512;
	case GBA_SAVEDATA_FORCE_NONE:
		return 0;
	case GBA_SAVEDATA_AUTODETECT:
	default:
		if (savedata->vf) {
			return (size_t) savedata->vf->size(savedata->vf);
		}
		return 0;
	}
}

void GBASavedataForceType(struct GBASavedata* savedata, enum GBASavedataType type) {
	/* The real helper deinitializes and maps a new data buffer; the oracle keeps one fixed
	 * buffer that already spans every save type, so only the type changes. */
	if (savedata->type == type) {
		return;
	}
	savedata->type = type;
}

/* ------------------------------------------------------------------------- */
/* Save-medium backing VFile.                                                 */

static ssize_t saveSize(struct VFile* vf) {
	(void) vf;
	return ORACLE_SAVE_CAPACITY;
}

static bool saveSync(struct VFile* vf, void* buffer, size_t size) {
	struct OracleSaveVFile* save = (struct OracleSaveVFile*) vf;
	(void) buffer;
	++save->owner->syncs;
	save->owner->syncSize = size;
	return true;
}

/* ------------------------------------------------------------------------- */
/* Oracle lifecycle and state accessors.                                      */

void* oracle_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		abort();
	}
	oracle->gba.memory.rom = oracle->rom;
	oracle->gba.memory.savedata.data = oracle->saveData;
	oracle->gba.memory.savedata.type = GBA_SAVEDATA_AUTODETECT;
	oracle->gba.memory.savedata.vf = NULL;

	/* sharkport.c only asks the save-medium VFile for its size and sync; the other
	 * operation pointers stay NULL so no OracleVFile cast can be applied to it. */
	oracle->saveVf.d.size = saveSize;
	oracle->saveVf.d.sync = saveSync;
	oracle->saveVf.owner = oracle;
	return oracle;
}

void oracle_free(void* handle) {
	free(handle);
}

void oracle_set_cartridge(void* handle, const uint8_t* titleId, uint8_t checksum, uint16_t maker) {
	struct Oracle* oracle = handle;
	uint8_t* rom = (uint8_t*) oracle->rom;
	memset(oracle->rom, 0, sizeof(oracle->rom));
	memcpy(rom + 0xA0, titleId, 16);
	memcpy(rom + 0xB0, &maker, sizeof(maker));
	rom[0xBD] = checksum;
}

void oracle_set_savedata(void* handle, int type, const uint8_t* data, size_t size) {
	struct Oracle* oracle = handle;
	memset(oracle->saveData, 0, sizeof(oracle->saveData));
	if (size > sizeof(oracle->saveData)) {
		size = sizeof(oracle->saveData);
	}
	if (data && size) {
		memcpy(oracle->saveData, data, size);
	}
	oracle->gba.memory.savedata.type = (enum GBASavedataType) type;
}

void oracle_set_backing(void* handle, bool backing) {
	struct Oracle* oracle = handle;
	oracle->gba.memory.savedata.vf = backing ? &oracle->saveVf.d : NULL;
}

int oracle_type(void* handle) {
	return (int) ((struct Oracle*) handle)->gba.memory.savedata.type;
}

size_t oracle_savedata_size(void* handle) {
	return GBASavedataSize(&((struct Oracle*) handle)->gba.memory.savedata);
}

size_t oracle_savedata_data(void* handle, uint8_t* out, size_t capacity) {
	struct Oracle* oracle = handle;
	size_t size = sizeof(oracle->saveData);
	if (size > capacity) {
		size = capacity;
	}
	memcpy(out, oracle->saveData, size);
	return size;
}

uint32_t oracle_syncs(void* handle) {
	return ((struct Oracle*) handle)->syncs;
}

size_t oracle_sync_size(void* handle) {
	return ((struct Oracle*) handle)->syncSize;
}

/* ------------------------------------------------------------------------- */
/* Snapshot entry points.                                                     */

bool oracle_import_sharkport(void* handle, const uint8_t* bytes, size_t size, bool testChecksum) {
	struct Oracle* oracle = handle;
	struct OracleVFile* vf = vfCreate(bytes, size);
	bool result = GBASavedataImportSharkPort(&oracle->gba, &vf->d, testChecksum);
	vfFree(vf);
	return result;
}

bool oracle_import_gsv(void* handle, const uint8_t* bytes, size_t size, bool testChecksum) {
	struct Oracle* oracle = handle;
	struct OracleVFile* vf = vfCreate(bytes, size);
	bool result = GBASavedataImportGSV(&oracle->gba, &vf->d, testChecksum);
	vfFree(vf);
	return result;
}

bool oracle_export_sharkport(void* handle, uint8_t* out, size_t capacity, size_t* outSize) {
	struct Oracle* oracle = handle;
	struct OracleVFile* vf = vfCreate(NULL, 0);
	bool result = GBASavedataExportSharkPort(&oracle->gba, &vf->d);
	*outSize = vf->size;
	if (result && out && vf->size <= capacity) {
		memcpy(out, vf->data, vf->size);
	}
	vfFree(vf);
	return result;
}

int oracle_sharkport_payload_size(const uint8_t* bytes, size_t size) {
	struct OracleVFile* vf = vfCreate(bytes, size);
	int result = GBASavedataSharkPortPayloadSize(&vf->d);
	vfFree(vf);
	return result;
}

bool oracle_sharkport_get_payload(const uint8_t* bytes, size_t size, bool testChecksum,
                                  uint8_t* headerOut, uint8_t* payloadOut, size_t payloadCapacity,
                                  size_t* payloadSize) {
	struct OracleVFile* vf = vfCreate(bytes, size);
	uint8_t header[0x1C];
	size_t osize = 0;
	void* payload = GBASavedataSharkPortGetPayload(&vf->d, &osize, header, testChecksum);
	bool result = payload != NULL;
	*payloadSize = 0;
	if (result) {
		if (headerOut) {
			memcpy(headerOut, header, sizeof(header));
		}
		if (payloadOut && osize <= payloadCapacity) {
			memcpy(payloadOut, payload, osize);
		}
		*payloadSize = osize;
		free(payload);
	}
	vfFree(vf);
	return result;
}

int oracle_gsv_payload_size(const uint8_t* bytes, size_t size) {
	struct OracleVFile* vf = vfCreate(bytes, size);
	int result = GBASavedataGSVPayloadSize(&vf->d);
	vfFree(vf);
	return result;
}

bool oracle_gsv_get_payload(const uint8_t* bytes, size_t size, bool testChecksum,
                            uint8_t* identOut, uint8_t* payloadOut, size_t payloadCapacity,
                            size_t* payloadSize) {
	struct OracleVFile* vf = vfCreate(bytes, size);
	uint8_t ident[12];
	size_t osize = 0;
	void* payload = GBASavedataGSVGetPayload(&vf->d, &osize, ident, testChecksum);
	bool result = payload != NULL;
	*payloadSize = 0;
	if (result) {
		if (identOut) {
			memcpy(identOut, ident, sizeof(ident));
		}
		if (payloadOut && osize <= payloadCapacity) {
			memcpy(payloadOut, payload, osize);
		}
		*payloadSize = osize;
		free(payload);
	}
	vfFree(vf);
	return result;
}

size_t oracle_timestamp(uint8_t* out, size_t capacity) {
	time_t now = oracle_fixed_time(NULL);
	struct tm* tm = oracle_fixed_localtime(&now);
	char buffer[0x1C];
	size_t size = strftime(buffer + 4, sizeof(buffer) - 4, "%m/%d/%Y %I:%M:%S %p", tm);
	if (size > capacity) {
		size = capacity;
	}
	memcpy(out, buffer + 4, size);
	return size;
}
