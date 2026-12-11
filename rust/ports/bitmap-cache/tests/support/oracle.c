#include <mgba/core/bitmap-cache.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct OracleBitmap {
	struct mBitmapCache cache;
	struct mBitmapCacheEntry* entries;
	size_t entryCount;
	uint8_t* vram;
};

static size_t _entryCount(const struct mBitmapCache* cache) {
	return (size_t) mBitmapCacheSystemInfoGetHeight(cache->sysConfig) *
	       mBitmapCacheSystemInfoGetBuffers(cache->sysConfig);
}

static void _resetEntries(struct OracleBitmap* oracle) {
	free(oracle->entries);
	oracle->entryCount = _entryCount(&oracle->cache);
	oracle->entries = calloc(oracle->entryCount ? oracle->entryCount : 1, sizeof(*oracle->entries));
}

void* oracle_bitmap_new(void) {
	struct OracleBitmap* oracle = calloc(1, sizeof(*oracle));
	mBitmapCacheInit(&oracle->cache);
	return oracle;
}

void oracle_bitmap_free(void* handle) {
	struct OracleBitmap* oracle = handle;
	mBitmapCacheDeinit(&oracle->cache);
	free(oracle->entries);
	free(oracle->vram);
	free(oracle);
}

void oracle_bitmap_configure(void* handle, uint32_t config) {
	struct OracleBitmap* oracle = handle;
	mBitmapCacheConfigure(&oracle->cache, config);
}

void oracle_bitmap_configure_system(void* handle, uint32_t config) {
	struct OracleBitmap* oracle = handle;
	int changed = config != oracle->cache.sysConfig;
	mBitmapCacheConfigureSystem(&oracle->cache, config);
	if (changed) {
		_resetEntries(oracle);
	}
}

void oracle_bitmap_set_buffer(void* handle, uint8_t buffer) {
	struct OracleBitmap* oracle = handle;
	oracle->cache.buffer = buffer;
}

void oracle_bitmap_set_bits_start(void* handle, int index, uint32_t address) {
	struct OracleBitmap* oracle = handle;
	oracle->cache.bitsStart[index] = address;
}

void oracle_bitmap_set_vram(void* handle, const uint8_t* data, size_t length) {
	struct OracleBitmap* oracle = handle;
	free(oracle->vram);
	oracle->vram = malloc(length ? length : 1);
	memcpy(oracle->vram, data, length);
	oracle->cache.vram = oracle->vram;
}

void oracle_bitmap_write_vram(void* handle, uint32_t address) {
	struct OracleBitmap* oracle = handle;
	mBitmapCacheWriteVRAM(&oracle->cache, address);
}

void oracle_bitmap_write_palette(void* handle, uint32_t entry, uint32_t color) {
	struct OracleBitmap* oracle = handle;
	mBitmapCacheWritePalette(&oracle->cache, entry, color);
}

void oracle_bitmap_clean_row(void* handle, unsigned y) {
	struct OracleBitmap* oracle = handle;
	mBitmapCacheCleanRow(&oracle->cache, oracle->entries, y);
	/*
	 * The C functions memcmp the whole struct, including the three padding bytes after
	 * vramClean. Their values are unspecified, so normalize the caller-owned entries to zero
	 * padding to expose the field-level semantics the Rust port implements. The cache's internal
	 * status keeps the padding written by the C assignment, so its own comparisons are unchanged.
	 */
	size_t i;
	for (i = 0; i < oracle->entryCount; ++i) {
		((uint8_t*) &oracle->entries[i])[9] = 0;
		((uint8_t*) &oracle->entries[i])[10] = 0;
		((uint8_t*) &oracle->entries[i])[11] = 0;
	}
}

int oracle_bitmap_check_row(void* handle, unsigned y) {
	struct OracleBitmap* oracle = handle;
	return mBitmapCacheCheckRow(&oracle->cache, oracle->entries, y);
}

void oracle_bitmap_get_row(void* handle, unsigned y, uint32_t* out) {
	struct OracleBitmap* oracle = handle;
	unsigned width = mBitmapCacheSystemInfoGetWidth(oracle->cache.sysConfig);
	memcpy(out, mBitmapCacheGetRow(&oracle->cache, y), width * sizeof(*out));
}

uint32_t oracle_bitmap_width(void* handle) {
	struct OracleBitmap* oracle = handle;
	return mBitmapCacheSystemInfoGetWidth(oracle->cache.sysConfig);
}

uint32_t oracle_bitmap_height(void* handle) {
	struct OracleBitmap* oracle = handle;
	return mBitmapCacheSystemInfoGetHeight(oracle->cache.sysConfig);
}

uint32_t oracle_bitmap_buffers(void* handle) {
	struct OracleBitmap* oracle = handle;
	return mBitmapCacheSystemInfoGetBuffers(oracle->cache.sysConfig);
}

uint32_t oracle_bitmap_entry_bpp(void* handle) {
	struct OracleBitmap* oracle = handle;
	return mBitmapCacheSystemInfoGetEntryBPP(oracle->cache.sysConfig);
}

int oracle_bitmap_uses_palette(void* handle) {
	struct OracleBitmap* oracle = handle;
	return mBitmapCacheSystemInfoIsUsesPalette(oracle->cache.sysConfig);
}

int oracle_bitmap_should_store(void* handle) {
	struct OracleBitmap* oracle = handle;
	return mBitmapCacheConfigurationIsShouldStore(oracle->cache.config);
}

uint32_t oracle_bitmap_bits_size(void* handle) {
	struct OracleBitmap* oracle = handle;
	return oracle->cache.bitsSize;
}

uint32_t oracle_bitmap_stride(void* handle) {
	struct OracleBitmap* oracle = handle;
	return oracle->cache.stride;
}

uint32_t oracle_bitmap_global_palette_version(void* handle) {
	struct OracleBitmap* oracle = handle;
	return oracle->cache.globalPaletteVersion;
}

size_t oracle_bitmap_cache_dump(void* handle, uint32_t* out) {
	struct OracleBitmap* oracle = handle;
	if (!mBitmapCacheConfigurationIsShouldStore(oracle->cache.config)) {
		return 0;
	}
	size_t count = (size_t) mBitmapCacheSystemInfoGetWidth(oracle->cache.sysConfig) *
	               mBitmapCacheSystemInfoGetHeight(oracle->cache.sysConfig) *
	               mBitmapCacheSystemInfoGetBuffers(oracle->cache.sysConfig);
	memcpy(out, oracle->cache.cache, count * sizeof(*out));
	return count;
}

static size_t _dumpEntries(const struct mBitmapCacheEntry* entries, size_t count, uint32_t* out) {
	size_t i;
	for (i = 0; i < count; ++i) {
		out[i * 3 + 0] = entries[i].paletteVersion;
		out[i * 3 + 1] = entries[i].vramVersion;
		out[i * 3 + 2] = entries[i].vramClean;
	}
	return count;
}

size_t oracle_bitmap_status_dump(void* handle, uint32_t* out) {
	struct OracleBitmap* oracle = handle;
	if (!mBitmapCacheConfigurationIsShouldStore(oracle->cache.config)) {
		return 0;
	}
	return _dumpEntries(oracle->cache.status, _entryCount(&oracle->cache), out);
}

size_t oracle_bitmap_entries_dump(void* handle, uint32_t* out) {
	struct OracleBitmap* oracle = handle;
	return _dumpEntries(oracle->entries, oracle->entryCount, out);
}

size_t oracle_bitmap_palette_dump(void* handle, uint32_t* out) {
	struct OracleBitmap* oracle = handle;
	if (!mBitmapCacheConfigurationIsShouldStore(oracle->cache.config) ||
	    !mBitmapCacheSystemInfoIsUsesPalette(oracle->cache.sysConfig)) {
		return 0;
	}
	size_t count = (size_t) 1 << (1 << mBitmapCacheSystemInfoGetEntryBPP(oracle->cache.sysConfig));
	memcpy(out, oracle->cache.palette, count * sizeof(*out));
	return count;
}

size_t oracle_bitmap_entries_count(void* handle) {
	struct OracleBitmap* oracle = handle;
	return oracle->entryCount;
}
