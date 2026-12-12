/* Differential-test oracle for the host-side e-Reader scanner.
 *
 * `struct EReaderAnchor` and `struct EReaderBlock` live inside `#ifdef USE_FFMPEG` in the C
 * source and are not exported by a header. Including the unmodified translation unit here gives
 * this file the private structs and the only definition of the e-Reader symbols in the test
 * binary; `oracle.c` supplies the machine and the non-scanner wrappers.
 */

#include <mgba/gba/interface.h>
#include <mgba-util/image.h>
#include <mgba/internal/gba/cart/ereader.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* The scanner needs the one FFmpeg entry point `_eReaderScanDownsample` calls. This oracle
 * never exercises the scaler: the differential test hands both implementations the same
 * already-downsampled buffer through `oracle_scan_set_buffer`. Nearest-neighbour keeps the
 * symbol (and the load functions) linkable. */
void FFmpegScale(const void* input, int iwidth, int iheight, unsigned istride,
                 void* output, int owidth, int oheight, unsigned ostride,
                 enum mColorFormat format, int quality) {
	const uint8_t* source = input;
	uint8_t* destination = output;
	(void) format;
	(void) quality;
	(void) istride;
	int x, y;
	for (y = 0; y < oheight; ++y) {
		int sourceY = (int) ((int64_t) y * iheight / oheight);
		for (x = 0; x < owidth; ++x) {
			int sourceX = (int) ((int64_t) x * iwidth / owidth);
			destination[(size_t) y * ostride + x] = source[(size_t) sourceY * iwidth + sourceX];
		}
	}
}

#include "gba/cart/ereader.c"

struct EReaderScan* oracle_scan_create(unsigned width, unsigned height) {
	return EReaderScanCreate(width, height);
}

void oracle_scan_destroy(struct EReaderScan* scan) {
	EReaderScanDestroy(scan);
}

void oracle_scan_set_buffer(struct EReaderScan* scan, const uint8_t* pixels, unsigned width, unsigned height) {
	free(scan->buffer);
	scan->buffer = malloc(width * height ? (size_t) width * height : 1);
	memcpy(scan->buffer, pixels, (size_t) width * height);
	scan->width = width;
	scan->height = height;
	scan->scale = 400;
	scan->min = 255;
	scan->max = 0;
	scan->mean = 128;
	scan->anchorThreshold = 128;
}

int oracle_scan_card(struct EReaderScan* scan) {
	return EReaderScanCard(scan);
}

static void _putU32(uint8_t** cursor, uint32_t value) {
	memcpy(*cursor, &value, 4);
	*cursor += 4;
}

static void _putF32(uint8_t** cursor, float value) {
	memcpy(*cursor, &value, 4);
	*cursor += 4;
}

/* Canonical little-endian snapshot; `tests/scan_differential.rs` builds the same layout from the
 * Rust `Scan` and compares byte for byte.
 *
 * u32 width, height, scale; u8 min, max, mean, anchorThreshold;
 * u32 anchorCount;
 *   per anchor: f32 x, y, top, bottom, left, right; u32 neighborCount; u32 neighbor[].
 * u32 blockCount;
 *   per block: f32 x[4], y[4]; u8 rawdots[1296]; u32 histogram[256];
 *              u8 threshold, min, max; u32 errors, missing, extra;
 *              u8 hFlip, vFlip; u8 dots[1296]; u16 id, next.
 */
size_t oracle_scan_snapshot(const struct EReaderScan* scan, uint8_t* out, size_t size) {
	size_t needed = 4 * 3 + 4 + 4;
	size_t i;
	for (i = 0; i < EReaderAnchorListSize(&scan->anchors); ++i) {
		const struct EReaderAnchor* anchor = EReaderAnchorListGetConstPointer(&scan->anchors, i);
		needed += 4 * 6 + 4 + 4 * anchor->nNeighbors;
	}
	needed += 4;
	for (i = 0; i < EReaderBlockListSize(&scan->blocks); ++i) {
		needed += 4 * 8 + 1296 + 4 * 256 + 3 + 4 * 3 + 2 + 1296 + 4;
	}
	if (!out || size < needed) {
		return needed;
	}
	uint8_t* cursor = out;
	_putU32(&cursor, scan->width);
	_putU32(&cursor, scan->height);
	_putU32(&cursor, scan->scale);
	*cursor++ = scan->min;
	*cursor++ = scan->max;
	*cursor++ = scan->mean;
	*cursor++ = scan->anchorThreshold;
	_putU32(&cursor, (uint32_t) EReaderAnchorListSize(&scan->anchors));
	for (i = 0; i < EReaderAnchorListSize(&scan->anchors); ++i) {
		const struct EReaderAnchor* anchor = EReaderAnchorListGetConstPointer(&scan->anchors, i);
		_putF32(&cursor, anchor->x);
		_putF32(&cursor, anchor->y);
		_putF32(&cursor, anchor->top);
		_putF32(&cursor, anchor->bottom);
		_putF32(&cursor, anchor->left);
		_putF32(&cursor, anchor->right);
		_putU32(&cursor, (uint32_t) anchor->nNeighbors);
		size_t j;
		for (j = 0; j < anchor->nNeighbors; ++j) {
			_putU32(&cursor, (uint32_t) EReaderAnchorListIndex(&scan->anchors, anchor->neighbors[j]));
		}
	}
	_putU32(&cursor, (uint32_t) EReaderBlockListSize(&scan->blocks));
	for (i = 0; i < EReaderBlockListSize(&scan->blocks); ++i) {
		const struct EReaderBlock* block = EReaderBlockListGetConstPointer(&scan->blocks, i);
		size_t j;
		for (j = 0; j < 4; ++j) {
			_putF32(&cursor, block->x[j]);
		}
		for (j = 0; j < 4; ++j) {
			_putF32(&cursor, block->y[j]);
		}
		memcpy(cursor, block->rawdots, sizeof(block->rawdots));
		cursor += sizeof(block->rawdots);
		for (j = 0; j < 256; ++j) {
			_putU32(&cursor, block->histogram[j]);
		}
		*cursor++ = block->threshold;
		*cursor++ = block->min;
		*cursor++ = block->max;
		_putU32(&cursor, block->errors);
		_putU32(&cursor, block->missing);
		_putU32(&cursor, block->extra);
		*cursor++ = block->hFlip ? 1 : 0;
		*cursor++ = block->vFlip ? 1 : 0;
		for (j = 0; j < 36 * 36; ++j) {
			*cursor++ = block->dots[j] ? 1 : 0;
		}
		uint16_t id = block->id;
		uint16_t next = block->next;
		memcpy(cursor, &id, 2);
		cursor += 2;
		memcpy(cursor, &next, 2);
		cursor += 2;
	}
	return needed;
}
