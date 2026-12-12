/* Test oracle for the No-Intro database port.
 *
 * Calls the real `src/feature/sqlite3/no-intro.c` with a minimal in-memory `struct VFile`, so the
 * ClrMamePro parser sees exactly the byte stream the Rust port reads from `&mut dyn Read`.
 * Lookups return the same fields `struct NoIntroGame` exposes.
 */

#include <mgba-util/vfs.h>

#include "feature/sqlite3/no-intro.h"

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct OracleMemoryFile {
	struct VFile d;
	const uint8_t* data;
	size_t size;
	size_t offset;
};

static ssize_t _oracleMemoryRead(struct VFile* vf, void* buffer, size_t size) {
	struct OracleMemoryFile* file = (struct OracleMemoryFile*) vf;
	size_t available = file->size - file->offset;
	if (size > available) {
		size = available;
	}
	if (size) {
		memcpy(buffer, file->data + file->offset, size);
	}
	file->offset += size;
	return (ssize_t) size;
}

/* Same algorithm as VFileReadline in src/util/vfs.c. */
static ssize_t _oracleMemoryReadline(struct VFile* vf, char* buffer, size_t size) {
	size_t bytesRead = 0;
	while (bytesRead < size - 1) {
		ssize_t newRead = _oracleMemoryRead(vf, &buffer[bytesRead], 1);
		if (newRead <= 0) {
			break;
		}
		bytesRead += newRead;
		if (buffer[bytesRead - 1] == '\n') {
			break;
		}
	}
	buffer[bytesRead] = '\0';
	return (ssize_t) bytesRead;
}

struct OracleGame {
	char name[1024];
	char rom_name[1024];
	int name_is_null;
	int rom_name_is_null;
	uint64_t size;
	uint32_t crc32;
	uint8_t md5[16];
	uint8_t sha1[20];
	int verified;
};

static void _copyString(const char* source, char* destination, size_t size) {
	if (!source) {
		return;
	}
	size_t length = strlen(source);
	if (length >= size) {
		length = size - 1;
	}
	memcpy(destination, source, length);
	destination[length] = '\0';
}

static void _extract(const struct NoIntroGame* game, struct OracleGame* out) {
	memset(out, 0, sizeof(*out));
	out->name_is_null = !game->name;
	out->rom_name_is_null = !game->romName;
	_copyString(game->name, out->name, sizeof(out->name));
	_copyString(game->romName, out->rom_name, sizeof(out->rom_name));
	out->size = game->size;
	out->crc32 = game->crc32;
	memcpy(out->md5, game->md5, sizeof(out->md5));
	memcpy(out->sha1, game->sha1, sizeof(out->sha1));
	out->verified = game->verified;
}

void* oracle_load(const char* path) {
	return NoIntroDBLoad(path);
}

void oracle_destroy(void* db) {
	if (db) {
		NoIntroDBDestroy((struct NoIntroDB*) db);
	}
}

int oracle_import(void* db, const void* data, size_t size) {
	struct OracleMemoryFile file;
	memset(&file, 0, sizeof(file));
	file.d.read = _oracleMemoryRead;
	file.d.readline = _oracleMemoryReadline;
	file.data = (const uint8_t*) data;
	file.size = size;
	file.offset = 0;
	return NoIntroDBLoadClrMamePro((struct NoIntroDB*) db, &file.d) ? 1 : 0;
}

int oracle_lookup_crc(void* db, uint32_t crc32, struct OracleGame* out) {
	struct NoIntroGame game;
	memset(&game, 0, sizeof(game));
	if (!NoIntroDBLookupGameByCRC((struct NoIntroDB*) db, crc32, &game)) {
		return 0;
	}
	_extract(&game, out);
	return 1;
}

int oracle_lookup_md5(void* db, const uint8_t* md5, struct OracleGame* out) {
	struct NoIntroGame game;
	memset(&game, 0, sizeof(game));
	if (!NoIntroDBLookupGameByMD5((struct NoIntroDB*) db, md5, &game)) {
		return 0;
	}
	_extract(&game, out);
	return 1;
}

int oracle_lookup_sha1(void* db, const uint8_t* sha1, struct OracleGame* out) {
	struct NoIntroGame game;
	memset(&game, 0, sizeof(game));
	if (!NoIntroDBLookupGameBySHA1((struct NoIntroDB*) db, sha1, &game)) {
		return 0;
	}
	_extract(&game, out);
	return 1;
}
