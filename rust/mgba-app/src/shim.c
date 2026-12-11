/* C shim between the Rust frontend and mGBA's C core.
 *
 * Keeps the complex mCore struct and its function pointers on the C side; the Rust side only
 * sees plain functions and buffers. */
#include <mgba/core/core.h>
#include <mgba/core/config.h>
#include <mgba/core/interface.h>
#include <mgba-util/audio-buffer.h>
#include <mgba-util/image.h>

#include <stdlib.h>
#include <string.h>

#define MGBA_RS_VIDEO_STRIDE 256
#define MGBA_RS_VIDEO_HEIGHT 160
#define MGBA_RS_AUDIO_FRAMES 4096

struct MgbaRs {
	struct mCore* core;
	mColor* video;
	unsigned width;
	unsigned height;
};

void* mgba_rs_open(const char* path) {
	if (!path) {
		return NULL;
	}
	struct mCore* core = mCoreFind(path);
	if (!core) {
		return NULL;
	}
	mCoreInitConfig(core, "mgba-app");
	if (!core->init(core)) {
		mCoreConfigDeinit(&core->config);
		core->deinit(core);
		free(core);
		return NULL;
	}

	struct MgbaRs* ctx = calloc(1, sizeof(*ctx));
	if (!ctx) {
		mCoreConfigDeinit(&core->config);
		core->deinit(core);
		free(core);
		return NULL;
	}
	ctx->core = core;
	ctx->video = calloc(MGBA_RS_VIDEO_STRIDE * MGBA_RS_VIDEO_HEIGHT, sizeof(mColor));
	if (!ctx->video) {
		free(ctx);
		mCoreConfigDeinit(&core->config);
		core->deinit(core);
		free(core);
		return NULL;
	}
	core->setVideoBuffer(core, ctx->video, MGBA_RS_VIDEO_STRIDE);
	core->setAudioBufferSize(core, MGBA_RS_AUDIO_FRAMES);

	if (!mCoreLoadFile(core, path)) {
		free(ctx->video);
		free(ctx);
		mCoreConfigDeinit(&core->config);
		core->deinit(core);
		free(core);
		return NULL;
	}
	core->reset(core);
	core->currentVideoSize(core, &ctx->width, &ctx->height);
	return ctx;
}

void mgba_rs_close(struct MgbaRs* ctx) {
	if (!ctx) {
		return;
	}
	mCoreConfigDeinit(&ctx->core->config);
	ctx->core->deinit(ctx->core);
	free(ctx->core);
	free(ctx->video);
	free(ctx);
}

void mgba_rs_run_frame(struct MgbaRs* ctx) {
	ctx->core->runFrame(ctx->core);
	ctx->core->currentVideoSize(ctx->core, &ctx->width, &ctx->height);
}

void mgba_rs_set_keys(struct MgbaRs* ctx, unsigned keys) {
	ctx->core->setKeys(ctx->core, keys);
}

const uint32_t* mgba_rs_video(struct MgbaRs* ctx, unsigned* width, unsigned* height, unsigned* stride) {
	*width = ctx->width;
	*height = ctx->height;
	*stride = MGBA_RS_VIDEO_STRIDE;
	return (const uint32_t*) ctx->video;
}

size_t mgba_rs_read_audio(struct MgbaRs* ctx, int16_t* out, size_t max_frames) {
	struct mAudioBuffer* buffer = ctx->core->getAudioBuffer(ctx->core);
	size_t available = mAudioBufferAvailable(buffer);
	if (available > max_frames) {
		available = max_frames;
	}
	if (!available) {
		return 0;
	}
	return mAudioBufferRead(buffer, out, available);
}

unsigned mgba_rs_audio_rate(struct MgbaRs* ctx) {
	return ctx->core->audioSampleRate(ctx->core);
}

double mgba_rs_fps(struct MgbaRs* ctx) {
	return (double) ctx->core->frequency(ctx->core) / (double) ctx->core->frameCycles(ctx->core);
}
