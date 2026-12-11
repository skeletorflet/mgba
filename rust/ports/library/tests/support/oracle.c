/* Test oracle for the game library port.
 *
 * Exercises the real `src/core/library.c` (built with USE_SQLITE3) and dumps the entries it
 * returns. Platform detection, metadata extraction and checksums come from a fake `struct mCore`
 * installed through `mCoreFindVF`, which mirrors the `RomProbe` seam of the Rust port. The fake
 * core recognizes a ROM by content magic only, so file extensions never influence the result.
 */

#include <mgba/core/core.h>
#include <mgba/core/library.h>
#include <mgba-util/crc32.h>
#include <mgba-util/md5.h>
#include <mgba-util/sha1.h>
#include <mgba-util/vfs.h>

#include <sqlite3.h>

#include "feature/sqlite3/no-intro.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_HEADER_SIZE 0x150

struct OracleCore {
	struct mCore d;
	struct VFile* vf;
	uint8_t* data;
	size_t size;
	enum mPlatform platform;
	char code[5];
};

static void _oracleInit(struct mCore* core) {
	UNUSED(core);
}

static void _oracleDeinit(struct mCore* core) {
	struct OracleCore* oracle = (struct OracleCore*) core;
	if (oracle->vf) {
		oracle->vf->close(oracle->vf);
	}
	free(oracle->data);
	free(oracle);
}

static bool _oracleLoadROM(struct mCore* core, struct VFile* vf) {
	struct OracleCore* oracle = (struct OracleCore*) core;
	oracle->vf = vf;
	size_t size = vf->size(vf) > 0 ? (size_t) vf->size(vf) : 0;
	oracle->data = malloc(size ? size : 1);
	oracle->size = 0;
	vf->seek(vf, 0, SEEK_SET);
	if (size && oracle->data) {
		ssize_t read = vf->read(vf, oracle->data, size);
		if (read > 0) {
			oracle->size = (size_t) read;
		}
	}
	return true;
}

static void _oracleChecksum(const struct mCore* core, void* data, enum mCoreChecksumType type) {
	const struct OracleCore* oracle = (const struct OracleCore*) core;
	switch (type) {
	case mCHECKSUM_CRC32:
		*(uint32_t*) data = doCrc32(oracle->data, oracle->size);
		break;
	case mCHECKSUM_MD5:
		md5Buffer(oracle->data, oracle->size, data);
		break;
	case mCHECKSUM_SHA1:
		sha1Buffer(oracle->data, oracle->size, data);
		break;
	}
}

static void _oracleGetGameInfo(const struct mCore* core, struct mGameInfo* info) {
	const struct OracleCore* oracle = (const struct OracleCore*) core;
	memset(info, 0, sizeof(*info));
	strcpy(info->system, oracle->platform == mPLATFORM_GBA ? "GBA" : "GB");
	strcpy(info->code, oracle->code);
}

static enum mPlatform _corePlatform(const struct mCore* core) {
	const struct OracleCore* oracle = (const struct OracleCore*) core;
	return oracle->platform;
}

struct mCore* mCoreFindVF(struct VFile* vf) {
	if (!vf) {
		return NULL;
	}
	uint8_t header[ORACLE_HEADER_SIZE];
	memset(header, 0, sizeof(header));
	size_t size = vf->size(vf) > 0 ? (size_t) vf->size(vf) : 0;
	size_t toRead = size < sizeof(header) ? size : sizeof(header);
	vf->seek(vf, 0, SEEK_SET);
	ssize_t read = toRead ? vf->read(vf, header, toRead) : 0;
	vf->seek(vf, 0, SEEK_SET);
	size_t got = read > 0 ? (size_t) read : 0;

	enum mPlatform platform;
	size_t codeOffset;
	if (got >= 3 && memcmp(header, "GBA", 3) == 0) {
		platform = mPLATFORM_GBA;
		codeOffset = 0xAC;
	} else if (got >= 2 && memcmp(header, "GB", 2) == 0) {
		platform = mPLATFORM_GB;
		codeOffset = 0x13F;
	} else {
		return NULL;
	}

	struct OracleCore* oracle = calloc(1, sizeof(*oracle));
	struct mCore* core = &oracle->d;
	core->init = _oracleInit;
	core->deinit = _oracleDeinit;
	core->loadROM = _oracleLoadROM;
	core->checksum = _oracleChecksum;
	core->getGameInfo = _oracleGetGameInfo;
	core->platform = _corePlatform;
	oracle->platform = platform;
	if (got >= codeOffset + 4) {
		memcpy(oracle->code, &header[codeOffset], 4);
		oracle->code[4] = '\0';
	}
	return core;
}

/* -- Constraints, mirroring the sentinel semantics of struct mLibraryEntry --------------- */

struct OracleConstraints {
	const char* base;
	const char* filename;
	int platform;
	int platform_models;
	int64_t filesize;
	uint32_t crc32;
	uint8_t md5[16];
	uint8_t sha1[20];
	const char* internal_code;
};

static void* _constraints(const struct OracleConstraints* constraints, struct mLibraryEntry* entry) {
	if (!constraints) {
		return NULL;
	}
	memset(entry, 0, sizeof(*entry));
	entry->base = constraints->base;
	entry->filename = constraints->filename;
	entry->platform = (enum mPlatform) constraints->platform;
	entry->platformModels = constraints->platform_models;
	entry->filesize = (size_t) constraints->filesize;
	entry->crc32 = constraints->crc32;
	memcpy(entry->md5, constraints->md5, sizeof(entry->md5));
	memcpy(entry->sha1, constraints->sha1, sizeof(entry->sha1));
	if (constraints->internal_code) {
		strncpy(entry->internalCode, constraints->internal_code, sizeof(entry->internalCode) - 1);
	}
	return entry;
}

/* -- Library lifecycle ------------------------------------------------------------------- */

struct Oracle {
	struct mLibrary* library;
	struct NoIntroDB* gameDB;
};

void* oracle_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	oracle->library = mLibraryCreateEmpty();
	return oracle;
}

void oracle_free(void* p) {
	struct Oracle* oracle = p;
	if (!oracle) {
		return;
	}
	if (oracle->gameDB) {
		NoIntroDBDestroy(oracle->gameDB);
	}
	mLibraryDestroy(oracle->library);
	free(oracle);
}

void oracle_load_directory(void* p, const char* base, int recursive) {
	struct Oracle* oracle = p;
	mLibraryLoadDirectory(oracle->library, base, recursive != 0);
}

void oracle_clear(void* p) {
	struct Oracle* oracle = p;
	mLibraryClear(oracle->library);
}

size_t oracle_count(void* p, const struct OracleConstraints* constraints) {
	struct Oracle* oracle = p;
	struct mLibraryEntry entry;
	struct mLibraryEntry* e = _constraints(constraints, &entry);
	return mLibraryCount(oracle->library, e);
}

/* -- Entry dump -------------------------------------------------------------------------- */

struct Buffer {
	char* data;
	size_t length;
	size_t capacity;
};

static void _bufferReserve(struct Buffer* buffer, size_t extra) {
	if (buffer->length + extra + 1 <= buffer->capacity) {
		return;
	}
	size_t capacity = buffer->capacity ? buffer->capacity : 256;
	while (capacity < buffer->length + extra + 1) {
		capacity *= 2;
	}
	buffer->data = realloc(buffer->data, capacity);
	buffer->capacity = capacity;
}

static void _bufferAppend(struct Buffer* buffer, const char* text) {
	size_t length = strlen(text);
	_bufferReserve(buffer, length);
	memcpy(&buffer->data[buffer->length], text, length + 1);
	buffer->length += length;
}

static void _bufferAppendFormat(struct Buffer* buffer, const char* format, ...) {
	va_list args;
	va_start(args, format);
	va_list copy;
	va_copy(copy, args);
	int length = vsnprintf(NULL, 0, format, copy);
	va_end(copy);
	if (length > 0) {
		_bufferReserve(buffer, (size_t) length);
		vsnprintf(&buffer->data[buffer->length], (size_t) length + 1, format, args);
		buffer->length += (size_t) length;
	}
	va_end(args);
}

static void _appendHex(struct Buffer* buffer, const uint8_t* bytes, size_t length) {
	for (size_t i = 0; i < length; ++i) {
		_bufferAppendFormat(buffer, "%02x", bytes[i]);
	}
}

static void _appendEntry(struct Buffer* buffer, const struct mLibraryEntry* entry) {
	_bufferAppend(buffer, entry->base ? entry->base : "");
	_bufferAppend(buffer, "\t");
	_bufferAppend(buffer, entry->filename ? entry->filename : "");
	_bufferAppendFormat(buffer, "\t%d\t%d\t%lld\t%u\t", (int) entry->platform,
	                     entry->platformModels, (long long) entry->filesize,
	                     (unsigned) entry->crc32);
	_appendHex(buffer, entry->md5, sizeof(entry->md5));
	_bufferAppend(buffer, "\t");
	_appendHex(buffer, entry->sha1, sizeof(entry->sha1));
	_bufferAppendFormat(buffer, "\t%s\t%s\t%s\n", entry->internalCode, entry->internalTitle,
	                    entry->title ? entry->title : "");
}

char* oracle_dump(void* p, size_t numEntries, size_t offset,
                  const struct OracleConstraints* constraints) {
	struct Oracle* oracle = p;
	struct mLibraryEntry entry;
	struct mLibraryEntry* e = _constraints(constraints, &entry);
	struct mLibraryListing listing;
	mLibraryListingInit(&listing, 0);
	size_t count = mLibraryGetEntries(oracle->library, &listing, numEntries, offset, e);
	struct Buffer buffer = { 0 };
	for (size_t i = 0; i < count; ++i) {
		struct mLibraryEntry* current = mLibraryListingGetPointer(&listing, i);
		_appendEntry(&buffer, current);
		mLibraryEntryFree(current);
	}
	mLibraryListingDeinit(&listing);
	if (!buffer.data) {
		buffer.data = malloc(1);
		buffer.data[0] = '\0';
	}
	return buffer.data;
}

void oracle_free_string(char* string) {
	free(string);
}

/* -- Opening a file ---------------------------------------------------------------------- */

void* oracle_open(void* p, const struct OracleConstraints* constraints, size_t* length) {
	struct Oracle* oracle = p;
	struct mLibraryEntry entry;
	struct mLibraryEntry* e = _constraints(constraints, &entry);
	struct VFile* vf = mLibraryOpenVFile(oracle->library, e);
	if (!vf) {
		*length = 0;
		return NULL;
	}
	size_t size = vf->size(vf) > 0 ? (size_t) vf->size(vf) : 0;
	uint8_t* data = malloc(size ? size : 1);
	size_t read = 0;
	if (size) {
		vf->seek(vf, 0, SEEK_SET);
		ssize_t got = vf->read(vf, data, size);
		if (got > 0) {
			read = (size_t) got;
		}
	}
	vf->close(vf);
	*length = read;
	return data;
}

/* -- No-Intro game database -------------------------------------------------------------- */

struct GameRow {
	const char* name;
	const char* romName;
	uint32_t crc32;
	uint8_t md5[16];
	uint8_t sha1[20];
};

static bool _exec(sqlite3* db, const char* sql) {
	return sqlite3_exec(db, sql, NULL, NULL, NULL) == SQLITE_OK;
}

int oracle_build_game_db(const char* path, const struct GameRow* rows, size_t count) {
	sqlite3* db;
	if (sqlite3_open_v2(path, &db, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, NULL)) {
		return 0;
	}
	static const char schema[] =
		"PRAGMA foreign_keys = ON;"
		"\n CREATE TABLE IF NOT EXISTS gamedb ("
		"\n 	dbid INTEGER NOT NULL PRIMARY KEY ASC,"
		"\n 	name TEXT,"
		"\n 	version TEXT,"
		"\n 	CONSTRAINT versioning UNIQUE (name, version)"
		"\n );"
		"\n CREATE TABLE IF NOT EXISTS games ("
		"\n 	gid INTEGER NOT NULL PRIMARY KEY ASC,"
		"\n 	name TEXT,"
		"\n 	dbid INTEGER NOT NULL REFERENCES gamedb(dbid) ON DELETE CASCADE"
		"\n );"
		"\n CREATE TABLE IF NOT EXISTS roms ("
		"\n 	name TEXT,"
		"\n 	size INTEGER,"
		"\n 	crc32 INTEGER,"
		"\n 	md5 BLOB,"
		"\n 	sha1 BLOB,"
		"\n 	flags INTEGER DEFAULT 0,"
		"\n 	gid INTEGER NOT NULL REFERENCES games(gid) ON DELETE CASCADE"
		"\n );";
	if (!_exec(db, schema) ||
	    !_exec(db, "INSERT OR IGNORE INTO gamedb (dbid, name, version) VALUES (1, 'Test', '1');")) {
		sqlite3_close(db);
		return 0;
	}

	sqlite3_stmt* game;
	sqlite3_stmt* rom;
	if (sqlite3_prepare_v2(db, "INSERT INTO games (name, dbid) VALUES (?, 1);", -1, &game, NULL) ||
	    sqlite3_prepare_v2(db,
	        "INSERT INTO roms (name, size, crc32, md5, sha1, flags, gid) "
	        "VALUES (?, 0, ?, ?, ?, 0, ?);", -1, &rom, NULL)) {
		sqlite3_finalize(game);
		sqlite3_close(db);
		return 0;
	}

	int success = 1;
	for (size_t i = 0; i < count; ++i) {
		sqlite3_clear_bindings(game);
		sqlite3_reset(game);
		sqlite3_bind_text(game, 1, rows[i].name, -1, SQLITE_TRANSIENT);
		if (sqlite3_step(game) != SQLITE_DONE) {
			success = 0;
			break;
		}
		sqlite3_int64 gid = sqlite3_last_insert_rowid(db);

		sqlite3_clear_bindings(rom);
		sqlite3_reset(rom);
		sqlite3_bind_text(rom, 1, rows[i].romName, -1, SQLITE_TRANSIENT);
		sqlite3_bind_int(rom, 2, (int) rows[i].crc32);
		sqlite3_bind_blob(rom, 3, rows[i].md5, sizeof(rows[i].md5), SQLITE_TRANSIENT);
		sqlite3_bind_blob(rom, 4, rows[i].sha1, sizeof(rows[i].sha1), SQLITE_TRANSIENT);
		sqlite3_bind_int64(rom, 5, gid);
		if (sqlite3_step(rom) != SQLITE_DONE) {
			success = 0;
			break;
		}
	}

	sqlite3_finalize(game);
	sqlite3_finalize(rom);
	sqlite3_close(db);
	return success;
}

int oracle_attach_game_db(void* p, const char* path) {
	struct Oracle* oracle = p;
	if (oracle->gameDB) {
		NoIntroDBDestroy(oracle->gameDB);
		oracle->gameDB = NULL;
	}
	oracle->gameDB = NoIntroDBLoad(path);
	if (!oracle->gameDB) {
		return 0;
	}
	mLibraryAttachGameDB(oracle->library, oracle->gameDB);
	return 1;
}
