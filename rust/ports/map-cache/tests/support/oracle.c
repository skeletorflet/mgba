#include <mgba/core/map-cache.h>
#include <mgba/core/tile-cache.h>
#include <mgba-util/image.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_VRAM_SIZE 0x20000
#define ORACLE_MAX_TILES 4096

struct Oracle {
	struct mMapCache map;
	struct mTileCache tiles;
	uint8_t vram[ORACLE_VRAM_SIZE];
	struct mMapCacheEntry entries[ORACLE_MAX_TILES];
	int parserMode;
};

static void oracleParser(struct mMapCache* cache, struct mMapCacheEntry* entry, void* vram) {
	struct Oracle* oracle = (struct Oracle*) cache->context;
	uint32_t paletteMask = (1u << mMapCacheSystemInfoGetPaletteCount(cache->sysConfig)) - 1;
	if (oracle->parserMode == 0) {
		uint16_t map = *(const uint16_t*) vram;
		entry->tileId = map & 0x3FF;
		entry->flags = mMapCacheEntryFlagsSetPaletteId(entry->flags, ((map >> 12) & 0xF) & paletteMask);
		entry->flags = mMapCacheEntryFlagsSetHMirror(entry->flags, !!(map & 0x0400));
		entry->flags = mMapCacheEntryFlagsSetVMirror(entry->flags, !!(map & 0x0800));
	} else {
		entry->tileId = *(const uint8_t*) vram;
		entry->flags = mMapCacheEntryFlagsClearPaletteId(entry->flags);
		entry->flags = mMapCacheEntryFlagsClearHMirror(entry->flags);
		entry->flags = mMapCacheEntryFlagsClearVMirror(entry->flags);
	}
}

void* oracle_map_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	mMapCacheInit(&oracle->map);
	mTileCacheInit(&oracle->tiles);
	oracle->map.tileCache = &oracle->tiles;
	oracle->map.vram = oracle->vram;
	oracle->map.mapParser = oracleParser;
	return oracle;
}

void oracle_map_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	mMapCacheDeinit(&oracle->map);
	mTileCacheDeinit(&oracle->tiles);
	free(oracle);
}

void oracle_configure(const void* handle, uint32_t mapConfig, uint32_t mapSys,
                      uint32_t mapStart, uint32_t tileStart, uint32_t tileConfig,
                      uint32_t tileSys, uint32_t tileBase, uint32_t paletteBase,
                      int parserMode) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->parserMode = parserMode;
	oracle->map.context = oracle;
	memset(oracle->entries, 0, sizeof(oracle->entries));
	mMapCacheConfigure(&oracle->map, mapConfig);
	mMapCacheConfigureSystem(&oracle->map, mapSys);
	mMapCacheConfigureMap(&oracle->map, mapStart);
	oracle->map.tileStart = tileStart;
	mTileCacheConfigure(&oracle->tiles, tileConfig);
	mTileCacheConfigureSystem(&oracle->tiles, tileSys, tileBase, paletteBase);
	oracle->tiles.vram = (uint16_t*) &oracle->vram[tileBase];
}

void oracle_write_vram(void* handle, uint32_t address, uint8_t value) {
	struct Oracle* oracle = handle;
	if (address >= ORACLE_VRAM_SIZE) {
		return;
	}
	oracle->vram[address] = value;
	mMapCacheWriteVRAM(&oracle->map, address);
	mTileCacheWriteVRAM(&oracle->tiles, address);
}

void oracle_write_palette(void* handle, uint32_t entry, uint16_t value) {
	struct Oracle* oracle = handle;
	mTileCacheWritePalette(&oracle->tiles, entry, mColorFrom555(value));
}

void oracle_clean_tile(void* handle, unsigned x, unsigned y) {
	struct Oracle* oracle = handle;
	mMapCacheCleanTile(&oracle->map, oracle->entries, x, y);
}

int oracle_check_tile(void* handle, unsigned x, unsigned y) {
	struct Oracle* oracle = handle;
	return mMapCacheCheckTile(&oracle->map, oracle->entries, x, y);
}

void oracle_clean_row(void* handle, unsigned y) {
	struct Oracle* oracle = handle;
	mMapCacheCleanRow(&oracle->map, y);
}

uint32_t oracle_tile_id(const void* handle, unsigned x, unsigned y) {
	const struct Oracle* oracle = handle;
	return mMapCacheTileId((struct mMapCache*) &oracle->map, x, y);
}

uint32_t oracle_map_start(const void* handle) {
	const struct Oracle* oracle = handle;
	return oracle->map.mapStart;
}

uint32_t oracle_map_size(const void* handle) {
	const struct Oracle* oracle = handle;
	return oracle->map.mapSize;
}

uint32_t oracle_map_cache_count(const void* handle) {
	const struct Oracle* oracle = handle;
	size_t tiles = (1u << mMapCacheSystemInfoGetTilesWide(oracle->map.sysConfig));
	tiles *= (1u << mMapCacheSystemInfoGetTilesHigh(oracle->map.sysConfig));
	return (uint32_t) (tiles * 64);
}

uint32_t oracle_map_status_size(const void* handle) {
	const struct Oracle* oracle = handle;
	size_t tiles = (1u << mMapCacheSystemInfoGetTilesWide(oracle->map.sysConfig));
	tiles *= (1u << mMapCacheSystemInfoGetTilesHigh(oracle->map.sysConfig));
	return (uint32_t) (tiles * sizeof(struct mMapCacheEntry));
}

void oracle_dump_cache(const void* handle, uint32_t* out, uint32_t count) {
	const struct Oracle* oracle = handle;
	memcpy(out, oracle->map.cache, count * sizeof(*out));
}

void oracle_dump_status(const void* handle, void* out) {
	const struct Oracle* oracle = handle;
	memcpy(out, oracle->map.status, oracle_map_status_size(handle));
}

void oracle_dump_entries(const void* handle, void* out) {
	const struct Oracle* oracle = handle;
	memcpy(out, oracle->entries, oracle_map_status_size(handle));
}

void oracle_get_row(const void* handle, unsigned y, uint32_t* out, uint32_t count) {
	const struct Oracle* oracle = handle;
	const mColor* row = mMapCacheGetRow((struct mMapCache*) &oracle->map, y);
	memcpy(out, row, count * sizeof(*out));
}
