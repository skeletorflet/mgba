#include <mgba/core/cache-set.h>
#include <mgba/core/bitmap-cache.h>
#include <mgba/core/map-cache.h>
#include <mgba/core/tile-cache.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_MAX_MAPS 4
#define ORACLE_MAX_BITMAPS 4
#define ORACLE_MAX_TILES 4

struct Oracle {
	struct mCacheSet set;

	uint8_t* vram;
	size_t vramSize;

	struct mTileCache mapTiles[ORACLE_MAX_MAPS];
	struct mBitmapCacheEntry* bitmapEntries[ORACLE_MAX_BITMAPS];
	int parserModes[ORACLE_MAX_MAPS];
};

static void oracleParser(struct mMapCache* cache, struct mMapCacheEntry* entry, void* vram) {
	struct Oracle* oracle = cache->context;
	int parserMode = 0;
	size_t modeIndex;
	for (modeIndex = 0; modeIndex < oracle->set.maps.size; ++modeIndex) {
		if (cache == &oracle->set.maps.vector[modeIndex]) {
			parserMode = oracle->parserModes[modeIndex];
		}
	}
	uint32_t paletteMask = (1u << mMapCacheSystemInfoGetPaletteCount(cache->sysConfig)) - 1;
	if (parserMode == 0) {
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

static void oracleUpdateMapTileVram(struct Oracle* oracle) {
	size_t i;
	for (i = 0; i < ORACLE_MAX_MAPS; ++i) {
		if (oracle->vram) {
			oracle->mapTiles[i].vram = (uint16_t*) &oracle->vram[oracle->mapTiles[i].tileBase];
		} else {
			oracle->mapTiles[i].vram = NULL;
		}
	}
}

static struct mMapCache* oracleMap(const struct Oracle* oracle, int index) {
	return mMapCacheSetGetPointer((struct mMapCacheSet*) &oracle->set.maps, index);
}

static struct mBitmapCache* oracleBitmap(const struct Oracle* oracle, int index) {
	return mBitmapCacheSetGetPointer((struct mBitmapCacheSet*) &oracle->set.bitmaps, index);
}

static struct mTileCache* oracleTile(const struct Oracle* oracle, int index) {
	return mTileCacheSetGetPointer((struct mTileCacheSet*) &oracle->set.tiles, index);
}

void* oracle_cache_new(size_t nMaps, size_t nBitmaps, size_t nTiles) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	size_t i;
	for (i = 0; i < ORACLE_MAX_MAPS; ++i) {
		mTileCacheInit(&oracle->mapTiles[i]);
	}
	mCacheSetInit(&oracle->set, nMaps, nBitmaps, nTiles);
	return oracle;
}

void oracle_cache_free(void* handle) {
	struct Oracle* oracle = handle;
	size_t i;
	if (!oracle) {
		return;
	}
	mCacheSetDeinit(&oracle->set);
	for (i = 0; i < ORACLE_MAX_MAPS; ++i) {
		mTileCacheDeinit(&oracle->mapTiles[i]);
	}
	for (i = 0; i < ORACLE_MAX_BITMAPS; ++i) {
		free(oracle->bitmapEntries[i]);
	}
	free(oracle->vram);
	free(oracle);
}

void oracle_assign_vram(void* handle, const uint8_t* data, size_t length) {
	struct Oracle* oracle = handle;
	free(oracle->vram);
	oracle->vram = malloc(length ? length : 1);
	memcpy(oracle->vram, data, length);
	oracle->vramSize = length;
	mCacheSetAssignVRAM(&oracle->set, oracle->vram);
	oracleUpdateMapTileVram(oracle);
}

void oracle_configure_map(void* handle, int index, uint32_t mapConfig, uint32_t mapSys,
                          uint32_t mapStart, uint32_t tileStart, uint32_t tileConfig,
                          uint32_t tileSys, uint32_t tileBase, uint32_t paletteBase,
                          int parserMode) {
	struct Oracle* oracle = handle;
	struct mMapCache* map = &(*oracleMap(oracle, index));
	oracle->parserModes[index] = parserMode;
	map->context = oracle;
	map->mapParser = oracleParser;
	map->tileCache = &oracle->mapTiles[index];

	mMapCacheConfigure(map, mapConfig);
	mMapCacheConfigureSystem(map, mapSys);
	mMapCacheConfigureMap(map, mapStart);
	map->tileStart = tileStart;

	mTileCacheConfigure(&oracle->mapTiles[index], tileConfig);
	mTileCacheConfigureSystem(&oracle->mapTiles[index], tileSys, tileBase, paletteBase);
	oracleUpdateMapTileVram(oracle);
}

void oracle_configure_bitmap(void* handle, int index, uint32_t config, uint32_t sys,
                             uint32_t buffer, uint32_t bitsStart0, uint32_t bitsStart1) {
	struct Oracle* oracle = handle;
	struct mBitmapCache* bitmap = &(*oracleBitmap(oracle, index));
	mBitmapCacheConfigure(bitmap, config);
	mBitmapCacheConfigureSystem(bitmap, sys);
	bitmap->bitsStart[0] = bitsStart0;
	bitmap->bitsStart[1] = bitsStart1;
	bitmap->buffer = buffer;

	size_t count = (size_t) mBitmapCacheSystemInfoGetHeight(bitmap->sysConfig) *
	               mBitmapCacheSystemInfoGetBuffers(bitmap->sysConfig);
	free(oracle->bitmapEntries[index]);
	oracle->bitmapEntries[index] = calloc(count ? count : 1, sizeof(struct mBitmapCacheEntry));
}

void oracle_configure_tile(void* handle, int index, uint32_t config, uint32_t sys,
                           uint32_t tileBase, uint32_t paletteBase) {
	struct Oracle* oracle = handle;
	struct mTileCache* tile = &(*oracleTile(oracle, index));
	mTileCacheConfigure(tile, config);
	mTileCacheConfigureSystem(tile, sys, tileBase, paletteBase);
}

void oracle_set_bitmap_buffer(void* handle, int index, uint32_t buffer) {
	struct Oracle* oracle = handle;
	(*oracleBitmap(oracle, index)).buffer = buffer;
}

void oracle_write_vram(void* handle, uint32_t address, uint8_t value) {
	struct Oracle* oracle = handle;
	if (address < oracle->vramSize) {
		oracle->vram[address] = value;
	}
	mCacheSetWriteVRAM(&oracle->set, address);
}

void oracle_write_palette(void* handle, uint32_t entry, uint16_t value) {
	struct Oracle* oracle = handle;
	mCacheSetWritePalette(&oracle->set, entry, mColorFrom555(value));
}

static size_t oracleMapTileCount(const struct mMapCache* map) {
	size_t tiles = (size_t) 1 << mMapCacheSystemInfoGetTilesWide(map->sysConfig);
	tiles *= (size_t) 1 << mMapCacheSystemInfoGetTilesHigh(map->sysConfig);
	return tiles;
}

uint32_t oracle_map_status_size(const void* handle, int index) {
	const struct Oracle* oracle = handle;
	return (uint32_t) (oracleMapTileCount(&(*oracleMap(oracle, index))) *
	                   sizeof(struct mMapCacheEntry));
}

void oracle_map_status_dump(const void* handle, int index, void* out) {
	const struct Oracle* oracle = handle;
	const struct mMapCache* map = &(*oracleMap(oracle, index));
	memcpy(out, map->status, oracleMapTileCount(map) * sizeof(struct mMapCacheEntry));
}

uint32_t oracle_map_cache_count(const void* handle, int index) {
	const struct Oracle* oracle = handle;
	return (uint32_t) (oracleMapTileCount(&(*oracleMap(oracle, index))) * 64);
}

void oracle_map_cache_dump(const void* handle, int index, uint32_t* out) {
	const struct Oracle* oracle = handle;
	size_t tiles = oracleMapTileCount(&(*oracleMap(oracle, index)));
	memcpy(out, (*oracleMap(oracle, index)).cache, tiles * 64 * sizeof(*out));
}

void oracle_map_clean_row(void* handle, int index, uint32_t y) {
	struct Oracle* oracle = handle;
	mMapCacheCleanRow(&(*oracleMap(oracle, index)), y);
}

void oracle_map_row_dump(const void* handle, int index, uint32_t y, uint32_t* out) {
	const struct Oracle* oracle = handle;
	const struct mMapCache* map = &(*oracleMap(oracle, index));
	size_t width = (size_t) 8 << mMapCacheSystemInfoGetTilesWide(map->sysConfig);
	memcpy(out, &map->cache[y * width], width * sizeof(*out));
}

uint32_t oracle_map_start(const void* handle, int index) {
	const struct Oracle* oracle = handle;
	return (*oracleMap(oracle, index)).mapStart;
}

uint32_t oracle_map_size(const void* handle, int index) {
	const struct Oracle* oracle = handle;
	return (*oracleMap(oracle, index)).mapSize;
}

static size_t oracleBitmapEntryCount(const struct mBitmapCache* bitmap) {
	return (size_t) mBitmapCacheSystemInfoGetHeight(bitmap->sysConfig) *
	       mBitmapCacheSystemInfoGetBuffers(bitmap->sysConfig);
}

uint32_t oracle_bitmap_status_count(const void* handle, int index) {
	const struct Oracle* oracle = handle;
	return (uint32_t) oracleBitmapEntryCount(&(*oracleBitmap(oracle, index)));
}

void oracle_bitmap_status_dump(const void* handle, int index, uint32_t* out) {
	const struct Oracle* oracle = handle;
	const struct mBitmapCache* bitmap = &(*oracleBitmap(oracle, index));
	size_t count = oracleBitmapEntryCount(bitmap);
	size_t i;
	for (i = 0; i < count; ++i) {
		out[i * 3 + 0] = bitmap->status[i].paletteVersion;
		out[i * 3 + 1] = bitmap->status[i].vramVersion;
		out[i * 3 + 2] = bitmap->status[i].vramClean;
	}
}

uint32_t oracle_bitmap_cache_count(const void* handle, int index) {
	const struct Oracle* oracle = handle;
	const struct mBitmapCache* bitmap = &(*oracleBitmap(oracle, index));
	return (uint32_t) (mBitmapCacheSystemInfoGetWidth(bitmap->sysConfig) *
	                   oracleBitmapEntryCount(bitmap));
}

void oracle_bitmap_cache_dump(const void* handle, int index, uint32_t* out) {
	const struct Oracle* oracle = handle;
	const struct mBitmapCache* bitmap = &(*oracleBitmap(oracle, index));
	memcpy(out, bitmap->cache, oracle_bitmap_cache_count(handle, index) * sizeof(*out));
}

uint32_t oracle_bitmap_palette_count(const void* handle, int index) {
	const struct Oracle* oracle = handle;
	const struct mBitmapCache* bitmap = &(*oracleBitmap(oracle, index));
	if (!mBitmapCacheSystemInfoIsUsesPalette(bitmap->sysConfig)) {
		return 0;
	}
	return (uint32_t) 1 << (1u << mBitmapCacheSystemInfoGetEntryBPP(bitmap->sysConfig));
}

void oracle_bitmap_palette_dump(const void* handle, int index, uint32_t* out) {
	const struct Oracle* oracle = handle;
	const struct mBitmapCache* bitmap = &(*oracleBitmap(oracle, index));
	memcpy(out, bitmap->palette, oracle_bitmap_palette_count(handle, index) * sizeof(*out));
}

uint32_t oracle_bitmap_global_palette_version(const void* handle, int index) {
	const struct Oracle* oracle = handle;
	return (*oracleBitmap(oracle, index)).globalPaletteVersion;
}

void oracle_bitmap_clean_row(void* handle, int index, uint32_t y) {
	struct Oracle* oracle = handle;
	mBitmapCacheCleanRow(&(*oracleBitmap(oracle, index)), oracle->bitmapEntries[index], y);
}

void oracle_bitmap_row_dump(const void* handle, int index, uint32_t y, uint32_t* out) {
	const struct Oracle* oracle = handle;
	const struct mBitmapCache* bitmap = &(*oracleBitmap(oracle, index));
	memcpy(out, mBitmapCacheGetRow((struct mBitmapCache*) bitmap, y),
	       (size_t) mBitmapCacheSystemInfoGetWidth(bitmap->sysConfig) * sizeof(*out));
}

int oracle_tile_get(void* handle, int index, uint32_t tileId, uint32_t paletteId,
                    uint32_t* out) {
	struct Oracle* oracle = handle;
	const mColor* tile = mTileCacheGetTile(&(*oracleTile(oracle, index)), tileId, paletteId);
	if (!tile) {
		return 0;
	}
	memcpy(out, tile, 64 * sizeof(*out));
	return 1;
}

uint32_t oracle_tile_palette_count(const void* handle, int index) {
	const struct Oracle* oracle = handle;
	const struct mTileCache* tile = &(*oracleTile(oracle, index));
	uint32_t palettes = 1u << mTileCacheSystemInfoGetPaletteCount(tile->sysConfig);
	uint32_t entries = 1u << (1u << mTileCacheSystemInfoGetPaletteBPP(tile->sysConfig));
	return palettes * entries;
}

void oracle_tile_palette_dump(const void* handle, int index, uint32_t* out) {
	const struct Oracle* oracle = handle;
	const struct mTileCache* tile = &(*oracleTile(oracle, index));
	memcpy(out, tile->palette, oracle_tile_palette_count(handle, index) * sizeof(*out));
}
