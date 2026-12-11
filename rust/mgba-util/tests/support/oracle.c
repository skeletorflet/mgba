#include <mgba-util/audio-buffer.h>
#include <mgba-util/circle-buffer.h>
#include <mgba-util/md5.h>
#include <mgba-util/ring-fifo.h>
#include <mgba-util/sha1.h>
#include <mgba-util/string.h>
#include <mgba-util/vector.h>
#include <mgba-util/table.h>
#include <mgba-util/formatting.h>
#include <mgba-util/configuration.h>
#include <mgba/core/timing.h>
#include <mgba-util/vfs.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

void oracle_md5(const void* data, size_t len, unsigned char* out) {
	struct MD5Context ctx;
	md5Init(&ctx);
	md5Update(&ctx, data, len);
	md5Finalize(&ctx);
	memcpy(out, ctx.digest, 16);
}

void oracle_sha1(const void* data, size_t len, unsigned char* out) {
	struct SHA1Context ctx;
	sha1Init(&ctx);
	sha1Update(&ctx, data, len);
	sha1Finalize(out, &ctx);
}

/* RingFIFO */

void* oracle_ring_new(size_t capacity) {
	struct RingFIFO* fifo = malloc(sizeof(*fifo));
	RingFIFOInit(fifo, capacity);
	return fifo;
}

void oracle_ring_free(void* fifo) {
	RingFIFODeinit(fifo);
	free(fifo);
}

size_t oracle_ring_capacity(void* fifo) {
	return RingFIFOCapacity(fifo);
}

size_t oracle_ring_size(void* fifo) {
	return RingFIFOSize(fifo);
}

void oracle_ring_clear(void* fifo) {
	RingFIFOClear(fifo);
}

size_t oracle_ring_write(void* fifo, const void* data, size_t length) {
	return RingFIFOWrite(fifo, data, length);
}

size_t oracle_ring_read(void* fifo, void* out, size_t length) {
	return RingFIFORead(fifo, out, length);
}

/* mCircleBuffer */

void* oracle_circle_new(unsigned capacity) {
	struct mCircleBuffer* buffer = malloc(sizeof(*buffer));
	mCircleBufferInit(buffer, capacity);
	return buffer;
}

void oracle_circle_free(void* buffer) {
	mCircleBufferDeinit(buffer);
	free(buffer);
}

size_t oracle_circle_capacity(void* buffer) {
	return mCircleBufferCapacity(buffer);
}

size_t oracle_circle_size(void* buffer) {
	return mCircleBufferSize(buffer);
}

void oracle_circle_clear(void* buffer) {
	mCircleBufferClear(buffer);
}

size_t oracle_circle_write(void* buffer, const void* data, size_t length) {
	return mCircleBufferWrite(buffer, data, length);
}

size_t oracle_circle_force(void* buffer, const void* data, size_t length) {
	return mCircleBufferWriteForce(buffer, data, length);
}

size_t oracle_circle_truncate(void* buffer, const void* data, size_t length) {
	return mCircleBufferWriteTruncate(buffer, data, length);
}

size_t oracle_circle_read(void* buffer, void* out, size_t length) {
	return mCircleBufferRead(buffer, out, length);
}

size_t oracle_circle_dump(void* buffer, void* out, size_t length, size_t offset) {
	return mCircleBufferDump(buffer, out, length, offset);
}

int oracle_circle_write8(void* buffer, int8_t value) {
	return mCircleBufferWrite8(buffer, value);
}

int oracle_circle_write16(void* buffer, int16_t value) {
	return mCircleBufferWrite16(buffer, value);
}

int oracle_circle_write32(void* buffer, int32_t value) {
	return mCircleBufferWrite32(buffer, value);
}

int oracle_circle_read8(void* buffer, int8_t* out) {
	return mCircleBufferRead8(buffer, out);
}

int oracle_circle_read16(void* buffer, int16_t* out) {
	return mCircleBufferRead16(buffer, out);
}

int oracle_circle_read32(void* buffer, int32_t* out) {
	return mCircleBufferRead32(buffer, out);
}

/* mAudioBuffer */

void* oracle_audio_new(size_t frames, unsigned channels) {
	struct mAudioBuffer* buffer = malloc(sizeof(*buffer));
	mAudioBufferInit(buffer, frames, channels);
	return buffer;
}

void oracle_audio_free(void* buffer) {
	mAudioBufferDeinit(buffer);
	free(buffer);
}

size_t oracle_audio_capacity(void* buffer) {
	return mAudioBufferCapacity(buffer);
}

size_t oracle_audio_available(void* buffer) {
	return mAudioBufferAvailable(buffer);
}

int oracle_audio_full(void* buffer) {
	return mAudioBufferFull(buffer);
}

void oracle_audio_clear(void* buffer) {
	mAudioBufferClear(buffer);
}

size_t oracle_audio_write(void* buffer, const int16_t* samples, size_t frames) {
	return mAudioBufferWrite(buffer, samples, frames);
}

size_t oracle_audio_read(void* buffer, int16_t* samples, size_t frames) {
	return mAudioBufferRead(buffer, samples, frames);
}

size_t oracle_audio_dump(void* buffer, int16_t* samples, size_t frames, size_t offset) {
	return mAudioBufferDump(buffer, samples, frames, offset);
}

int16_t oracle_audio_peek(void* buffer, unsigned channel, size_t offset) {
	return mAudioBufferPeek(buffer, channel, offset);
}

/* src/util/string.c */

static char* _dup0(const uint8_t* data, size_t len) {
	char* copy = malloc(len + 1);
	memcpy(copy, data, len);
	copy[len] = '\0';
	return copy;
}

uint32_t oracle_utf8_char(const uint8_t* data, size_t len, size_t* consumed) {
	const char* cursor = (const char*) data;
	size_t remaining = len;
	uint32_t value = utf8Char(&cursor, &remaining);
	*consumed = (size_t) (cursor - (const char*) data);
	return value;
}

uint32_t oracle_utf16_char(const uint16_t* data, size_t units, size_t* consumed_units) {
	const uint16_t* cursor = data;
	size_t remaining = units * 2;
	uint32_t value = utf16Char(&cursor, &remaining);
	*consumed_units = (size_t) (cursor - data);
	return value;
}

size_t oracle_to_utf8(uint32_t unichar, uint8_t* out) {
	return toUtf8(unichar, (char*) out);
}

size_t oracle_to_utf16(uint32_t unichar, uint16_t* out) {
	return toUtf16(unichar, out);
}

int32_t oracle_utfcmp(const uint16_t* utf16, size_t units, const uint8_t* utf8, size_t len) {
	return utfcmp(utf16, (const char*) utf8, units * 2, len);
}

int oracle_utf16to8(const uint16_t* utf16, size_t units, uint8_t* out, size_t cap, size_t* outlen) {
	char* result = utf16to8(utf16, units * 2);
	if (!result) {
		return 0;
	}
	size_t len = strlen(result);
	if (len <= cap) {
		memcpy(out, result, len);
		*outlen = len;
	}
	free(result);
	return len <= cap;
}

int oracle_utf8to16(const uint8_t* utf8, size_t len, uint16_t* out, size_t cap_units, size_t* outunits) {
	uint16_t* result = utf8to16((const char*) utf8, len);
	if (!result) {
		return 0;
	}
	size_t units = 0;
	while (result[units]) {
		++units;
	}
	if (units <= cap_units) {
		memcpy(out, result, units * 2);
		*outunits = units;
	}
	free(result);
	return units <= cap_units;
}

int oracle_latin1_to_utf8(const uint8_t* latin1, size_t len, uint8_t* out, size_t cap, size_t* outlen) {
	char* result = latin1ToUtf8((const char*) latin1, len);
	if (!result) {
		return 0;
	}
	size_t out_len = strlen(result);
	if (out_len <= cap) {
		memcpy(out, result, out_len);
		*outlen = out_len;
	}
	free(result);
	return out_len <= cap;
}

size_t oracle_utf8strlen(const uint8_t* data, size_t len) {
	char* copy = _dup0(data, len);
	size_t result = utf8strlen(copy);
	free(copy);
	return result;
}

int oracle_startswith(const uint8_t* string, size_t string_len, const uint8_t* start, size_t start_len) {
	char* a = _dup0(string, string_len);
	char* b = _dup0(start, start_len);
	int result = startswith(a, b);
	free(a);
	free(b);
	return result;
}

int oracle_endswith(const uint8_t* string, size_t string_len, const uint8_t* end, size_t end_len) {
	char* a = _dup0(string, string_len);
	char* b = _dup0(end, end_len);
	int result = endswith(a, b);
	free(a);
	free(b);
	return result;
}

int64_t oracle_strnrstr(const uint8_t* haystack, size_t haystack_len, const uint8_t* needle, size_t needle_len, size_t len) {
	char* a = _dup0(haystack, haystack_len);
	char* b = _dup0(needle, needle_len);
	char* result = strnrstr(a, b, len);
	int64_t offset = result ? (int64_t) (result - a) : -1;
	free(a);
	free(b);
	return offset;
}

int oracle_parse_quoted(const uint8_t* data, size_t len, size_t parsed_len, uint8_t* out, size_t cap, size_t* outlen) {
	char* input = _dup0(data, len);
	char* parsed = calloc(1, parsed_len + 1);
	ssize_t result = parseQuotedString(input, (ssize_t) len, parsed, (ssize_t) parsed_len);
	if (result >= 0 && (size_t) result <= cap) {
		memcpy(out, parsed, (size_t) result);
		*outlen = (size_t) result;
	}
	free(input);
	free(parsed);
	return (int) result;
}

int oracle_wildcard(const uint8_t* search, size_t search_len, const uint8_t* string, size_t string_len) {
	char* a = _dup0(search, search_len);
	char* b = _dup0(string, string_len);
	int result = wildcard(a, b);
	free(a);
	free(b);
	return result;
}

int oracle_rtrim(const uint8_t* data, size_t len, uint8_t* out, size_t cap, size_t* outlen) {
	char* copy = _dup0(data, len);
	rtrim(copy);
	size_t out_len = strlen(copy);
	if (out_len <= cap) {
		memcpy(out, copy, out_len);
		*outlen = out_len;
	}
	free(copy);
	return out_len <= cap;
}

int oracle_hex32(const uint8_t* line, size_t len, uint32_t* out, size_t* consumed) {
	if (len < 8) {
		return 0;
	}
	const char* end = hex32((const char*) line, out);
	if (!end) {
		return 0;
	}
	*consumed = (size_t) (end - (const char*) line);
	return 1;
}

int oracle_hex16(const uint8_t* line, size_t len, uint16_t* out, size_t* consumed) {
	if (len < 4) {
		return 0;
	}
	const char* end = hex16((const char*) line, out);
	if (!end) {
		return 0;
	}
	*consumed = (size_t) (end - (const char*) line);
	return 1;
}

int oracle_hex4(const uint8_t* line, size_t len, uint8_t* out, size_t* consumed) {
	if (len < 1) {
		return 0;
	}
	const char* end = hex4((const char*) line, out);
	if (!end) {
		return 0;
	}
	*consumed = (size_t) (end - (const char*) line);
	return 1;
}

/* IntList vector macros */

void* oracle_vint_new(size_t capacity) {
	struct IntList* vector = malloc(sizeof(*vector));
	IntListInit(vector, capacity);
	return vector;
}

void oracle_vint_free(void* vector) {
	IntListDeinit(vector);
	free(vector);
}

size_t oracle_vint_size(void* vector) {
	return IntListSize(vector);
}

void oracle_vint_append(void* vector, int value) {
	*IntListAppend(vector) = value;
}

int oracle_vint_resize(void* vector, ssize_t change) {
	if ((ssize_t) IntListSize(vector) + change < 0) {
		return 0;
	}
	IntListResize(vector, change);
	return 1;
}

int oracle_vint_shift(void* vector, size_t location, size_t difference) {
	if (location >= IntListSize(vector) || location + difference > IntListSize(vector)) {
		return 0;
	}
	IntListShift(vector, location, difference);
	return 1;
}

int oracle_vint_unshift(void* vector, size_t location, size_t difference) {
	if (location >= IntListSize(vector) || location + difference > IntListSize(vector)) {
		return 0;
	}
	IntListUnshift(vector, location, difference);
	return 1;
}

void oracle_vint_clear(void* vector) {
	IntListClear(vector);
}

int oracle_vint_get(void* vector, size_t location) {
	return *IntListGetPointer(vector, location);
}

void oracle_vint_copy(void* dest, void* src) {
	IntListCopy(dest, src);
}

size_t oracle_vint_capacity(void* vector) {
	struct IntList* list = vector;
	return list->capacity;
}

/* Table and HashTable */

void* oracle_table_new(size_t initial) {
	struct Table* table = malloc(sizeof(*table));
	TableInit(table, initial, NULL);
	return table;
}

void oracle_table_free(void* table) {
	TableDeinit(table);
	free(table);
}

size_t oracle_table_size(void* table) {
	return TableSize(table);
}

void oracle_table_insert(void* table, uint32_t key, intptr_t value) {
	TableInsert(table, key, (void*) value);
}

intptr_t oracle_table_lookup(void* table, uint32_t key) {
	return (intptr_t) TableLookup(table, key);
}

void oracle_table_remove(void* table, uint32_t key) {
	TableRemove(table, key);
}

void oracle_table_clear(void* table) {
	TableClear(table);
}

struct TableDump {
	uint32_t* keys;
	intptr_t* values;
	size_t count;
	size_t capacity;
};

static void _table_dump_cb(uint32_t key, void* value, void* user) {
	struct TableDump* dump = user;
	if (dump->count < dump->capacity) {
		dump->keys[dump->count] = key;
		dump->values[dump->count] = (intptr_t) value;
	}
	++dump->count;
}

size_t oracle_table_dump(void* table, uint32_t* keys, intptr_t* values, size_t capacity) {
	struct TableDump dump = { keys, values, 0, capacity };
	TableEnumerate(table, _table_dump_cb, &dump);
	return dump.count;
}

void* oracle_hash_new(size_t initial) {
	struct Table* table = malloc(sizeof(*table));
	HashTableInit(table, initial, NULL);
	return table;
}

void oracle_hash_free(void* table) {
	HashTableDeinit(table);
	free(table);
}

size_t oracle_hash_size(void* table) {
	return HashTableSize(table);
}

void oracle_hash_insert(void* table, const void* key, size_t keylen, intptr_t value) {
	HashTableInsertBinary(table, key, keylen, (void*) value);
}

intptr_t oracle_hash_lookup(void* table, const void* key, size_t keylen) {
	return (intptr_t) HashTableLookupBinary(table, key, keylen);
}

void oracle_hash_remove(void* table, const void* key, size_t keylen) {
	HashTableRemoveBinary(table, key, keylen);
}

void oracle_hash_clear(void* table) {
	HashTableClear(table);
}

struct HashDump {
	uint8_t* keys;
	size_t keyStride;
	size_t* keyLens;
	intptr_t* values;
	size_t count;
	size_t capacity;
};

static void _hash_dump_cb(const char* key, size_t keylen, void* value, void* user) {
	struct HashDump* dump = user;
	if (dump->count < dump->capacity) {
		memcpy(dump->keys + dump->count * dump->keyStride, key, keylen);
		dump->keyLens[dump->count] = keylen;
		dump->values[dump->count] = (intptr_t) value;
	}
	++dump->count;
}

size_t oracle_hash_dump(void* table, uint8_t* keys, size_t keyStride, size_t* keyLens, intptr_t* values, size_t capacity) {
	struct HashDump dump = { keys, keyStride, keyLens, values, 0, capacity };
	HashTableEnumerateBinary(table, _hash_dump_cb, &dump);
	return dump.count;
}

/* VFS: memory chunk and FIFO */

ssize_t VFileReadline(struct VFile* vf, char* buffer, size_t size) {
	if (!size) {
		return -1;
	}
	size_t i = 0;
	while (i + 1 < size) {
		char c;
		if (vf->read(vf, &c, 1) <= 0) {
			break;
		}
		buffer[i++] = c;
		if (c == '\n') {
			break;
		}
	}
	buffer[i] = 0;
	return i ? (ssize_t) i : -1;
}

void* oracle_vfs_mem_new(const void* data, size_t len) {
	return VFileMemChunk(data, len);
}

void oracle_vfs_close(void* vf) {
	((struct VFile*) vf)->close(vf);
}

int64_t oracle_vfs_seek(void* vf, int64_t offset, int whence) {
	return ((struct VFile*) vf)->seek(vf, offset, whence);
}

int64_t oracle_vfs_read(void* vf, void* out, size_t len) {
	return ((struct VFile*) vf)->read(vf, out, len);
}

int64_t oracle_vfs_write(void* vf, const void* data, size_t len) {
	return ((struct VFile*) vf)->write(vf, data, len);
}

int64_t oracle_vfs_size(void* vf) {
	return ((struct VFile*) vf)->size(vf);
}

void oracle_vfs_truncate(void* vf, size_t size) {
	((struct VFile*) vf)->truncate(vf, size);
}

struct OracleFifo {
	struct mCircleBuffer buffer;
	struct VFile* vf;
};

void* oracle_vfs_fifo_new(unsigned capacity) {
	struct OracleFifo* fifo = malloc(sizeof(*fifo));
	mCircleBufferInit(&fifo->buffer, capacity);
	fifo->vf = VFileFIFO(&fifo->buffer);
	return fifo;
}

void oracle_vfs_fifo_free(void* context) {
	struct OracleFifo* fifo = context;
	fifo->vf->close(fifo->vf);
	mCircleBufferDeinit(&fifo->buffer);
	free(fifo);
}

void* oracle_vfs_fifo_file(void* context) {
	return ((struct OracleFifo*) context)->vf;
}

void* oracle_vfs_fd_create(const char* path) {
	return VFileOpenFD(path, O_RDWR | O_CREAT | O_TRUNC);
}

int oracle_ftostr_u(float value, char* out, size_t cap) {
	return ftostr_u(out, cap, value);
}

/* Configuration */

void* oracle_config_new(void) {
	struct Configuration* config = malloc(sizeof(*config));
	ConfigurationInit(config);
	return config;
}

void oracle_config_free(void* config) {
	ConfigurationDeinit(config);
	free(config);
}

void oracle_config_set(void* config, const char* section, const char* key, const char* value) {
	ConfigurationSetValue(config, section, key, value);
}

int oracle_config_get(void* config, const char* section, const char* key, char* out, size_t cap) {
	const char* value = ConfigurationGetValue(config, section, key);
	if (!value) {
		return 0;
	}
	size_t len = strlen(value);
	if (len > cap) {
		len = cap;
	}
	memcpy(out, value, len);
	out[len] = '\0';
	return 1;
}

void oracle_config_set_int(void* config, const char* section, const char* key, int value) {
	ConfigurationSetIntValue(config, section, key, value);
}

void oracle_config_set_uint(void* config, const char* section, const char* key, unsigned value) {
	ConfigurationSetUIntValue(config, section, key, value);
}

void oracle_config_set_float(void* config, const char* section, const char* key, float value) {
	ConfigurationSetFloatValue(config, section, key, value);
}

int oracle_config_has_section(void* config, const char* section) {
	return ConfigurationHasSection(config, section);
}

void oracle_config_delete_section(void* config, const char* section) {
	ConfigurationDeleteSection(config, section);
}

void oracle_config_clear_value(void* config, const char* section, const char* key) {
	ConfigurationClearValue(config, section, key);
}

struct ConfigDump {
	char* out;
	size_t capacity;
	size_t length;
};

static void _config_key_cb(const char* key, const char* value, void* user) {
	struct ConfigDump* dump = user;
	size_t keyLen = strlen(key) + 1;
	size_t valueLen = strlen(value) + 1;
	if (dump->length + keyLen + valueLen <= dump->capacity) {
		memcpy(dump->out + dump->length, key, keyLen);
		memcpy(dump->out + dump->length + keyLen, value, valueLen);
	}
	dump->length += keyLen + valueLen;
}

size_t oracle_config_dump(void* config, const char* section, char* out, size_t capacity) {
	struct ConfigDump dump = { out, capacity, 0 };
	ConfigurationEnumerate(config, section, _config_key_cb, &dump);
	return dump.length;
}

static void _config_section_cb(const char* section, void* user) {
	struct ConfigDump* dump = user;
	size_t len = strlen(section) + 1;
	if (dump->length + len <= dump->capacity) {
		memcpy(dump->out + dump->length, section, len);
	}
	dump->length += len;
}

size_t oracle_config_dump_sections(void* config, char* out, size_t capacity) {
	struct ConfigDump dump = { out, capacity, 0 };
	ConfigurationEnumerateSections(config, _config_section_cb, &dump);
	return dump.length;
}

int oracle_config_read(void* config, const char* text, size_t len) {
	struct VFile* vf = VFileMemChunk(text, len);
	bool ok = ConfigurationReadVFile(config, vf);
	vf->close(vf);
	return ok;
}

int oracle_config_write(void* config, char* out, size_t capacity, size_t* outlen) {
	struct VFile* vf = VFileMemChunk(NULL, 0);
	bool ok = ConfigurationWriteVFile(config, vf);
	ssize_t size = vf->size(vf);
	*outlen = 0;
	if (ok && size >= 0 && (size_t) size <= capacity) {
		vf->seek(vf, 0, SEEK_SET);
		*outlen = vf->read(vf, out, (size_t) size);
	}
	vf->close(vf);
	return ok;
}

/* mTiming */

struct OracleTimingEventContext {
	struct OracleTiming* owner;
	int id;
};

struct OracleTiming {
	struct mTiming timing;
	int32_t relative;
	int32_t nextEvent;
	struct mTimingEvent events[32];
	struct OracleTimingEventContext contexts[32];
	int logId[1024];
	int32_t logLate[1024];
	int logCount;
};

static void _oracleTimingCallback(struct mTiming* timing, void* context, uint32_t late) {
	UNUSED(timing);
	struct OracleTimingEventContext* ctx = context;
	struct OracleTiming* oracle = ctx->owner;
	if (oracle->logCount < 1024) {
		oracle->logId[oracle->logCount] = ctx->id;
		oracle->logLate[oracle->logCount] = (int32_t) late;
	}
	++oracle->logCount;
}

void* oracle_timing_new(void) {
	struct OracleTiming* oracle = calloc(1, sizeof(*oracle));
	mTimingInit(&oracle->timing, &oracle->relative, &oracle->nextEvent);
	int i;
	for (i = 0; i < 32; ++i) {
		oracle->contexts[i].owner = oracle;
		oracle->contexts[i].id = i;
		oracle->events[i].context = &oracle->contexts[i];
		oracle->events[i].callback = _oracleTimingCallback;
		oracle->events[i].name = "event";
		oracle->events[i].priority = 0;
	}
	return oracle;
}

void oracle_timing_free(void* context) {
	free(context);
}

void oracle_timing_set_priority(void* context, int id, unsigned priority) {
	struct OracleTiming* oracle = context;
	oracle->events[id].priority = priority;
}

void oracle_timing_set_relative(void* context, int32_t relative) {
	((struct OracleTiming*) context)->relative = relative;
}

int32_t oracle_timing_relative(void* context) {
	return ((struct OracleTiming*) context)->relative;
}

void oracle_timing_schedule(void* context, int id, int32_t when) {
	struct OracleTiming* oracle = context;
	mTimingSchedule(&oracle->timing, &oracle->events[id], when);
}

void oracle_timing_schedule_absolute(void* context, int id, int32_t when) {
	struct OracleTiming* oracle = context;
	mTimingScheduleAbsolute(&oracle->timing, &oracle->events[id], when);
}

void oracle_timing_deschedule(void* context, int id) {
	struct OracleTiming* oracle = context;
	mTimingDeschedule(&oracle->timing, &oracle->events[id]);
}

int oracle_timing_is_scheduled(void* context, int id) {
	struct OracleTiming* oracle = context;
	return mTimingIsScheduled(&oracle->timing, &oracle->events[id]);
}

void oracle_timing_interrupt(void* context) {
	mTimingInterrupt(&((struct OracleTiming*) context)->timing);
}

void oracle_timing_clear(void* context) {
	mTimingClear(&((struct OracleTiming*) context)->timing);
}

int32_t oracle_timing_tick(void* context, int32_t cycles) {
	return mTimingTick(&((struct OracleTiming*) context)->timing, cycles);
}

int32_t oracle_timing_current(void* context) {
	return mTimingCurrentTime(&((struct OracleTiming*) context)->timing);
}

uint64_t oracle_timing_global(void* context) {
	return mTimingGlobalTime(&((struct OracleTiming*) context)->timing);
}

int32_t oracle_timing_next(void* context) {
	return mTimingNextEvent(&((struct OracleTiming*) context)->timing);
}

int32_t oracle_timing_until(void* context, int id) {
	struct OracleTiming* oracle = context;
	return mTimingUntil(&oracle->timing, &oracle->events[id]);
}

int32_t oracle_timing_next_event_value(void* context) {
	return ((struct OracleTiming*) context)->nextEvent;
}

uint32_t oracle_timing_master(void* context) {
	return ((struct OracleTiming*) context)->timing.masterCycles;
}

int oracle_timing_log_count(void* context) {
	return ((struct OracleTiming*) context)->logCount;
}

int oracle_timing_log_id(void* context, int index) {
	return ((struct OracleTiming*) context)->logId[index];
}

int32_t oracle_timing_log_late(void* context, int index) {
	return ((struct OracleTiming*) context)->logLate[index];
}

void oracle_timing_clear_log(void* context) {
	((struct OracleTiming*) context)->logCount = 0;
}

size_t oracle_timing_root_count(void* context) {
	struct OracleTiming* oracle = context;
	size_t count = 0;
	struct mTimingEvent* event;
	for (event = oracle->timing.root; event; event = event->next) {
		++count;
	}
	return count;
}

size_t oracle_timing_reroot_count(void* context) {
	struct OracleTiming* oracle = context;
	size_t count = 0;
	struct mTimingEvent* event;
	for (event = oracle->timing.reroot; event; event = event->next) {
		++count;
	}
	return count;
}

size_t oracle_timing_dump_root(void* context, int* ids, size_t capacity) {
	struct OracleTiming* oracle = context;
	size_t count = 0;
	struct mTimingEvent* event;
	for (event = oracle->timing.root; event; event = event->next) {
		if (count < capacity) {
			struct OracleTimingEventContext* ctx = event->context;
			ids[count] = ctx->id;
		}
		++count;
	}
	return count;
}

size_t oracle_timing_dump_reroot(void* context, int* ids, size_t capacity) {
	struct OracleTiming* oracle = context;
	size_t count = 0;
	struct mTimingEvent* event;
	for (event = oracle->timing.reroot; event; event = event->next) {
		if (count < capacity) {
			struct OracleTimingEventContext* ctx = event->context;
			ids[count] = ctx->id;
		}
		++count;
	}
	return count;
}
