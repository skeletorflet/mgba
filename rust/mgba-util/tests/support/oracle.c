#include <mgba-util/audio-buffer.h>
#include <mgba-util/circle-buffer.h>
#include <mgba-util/md5.h>
#include <mgba-util/ring-fifo.h>
#include <mgba-util/sha1.h>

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
