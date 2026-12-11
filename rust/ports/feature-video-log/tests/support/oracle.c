/* Test oracle for src/feature/video-logger.c and src/feature/video-backend.c.
 *
 * The real C units are compiled in and driven by a fake core on one side, and by the same
 * script through the Rust port on the other. Recorded logs are compared byte for byte;
 * playback sessions record every packet the sink sees plus the bytes they deliver.
 *
 * zlib comes from the libz-sys build the Rust side links through flate2, so both sides use the
 * same compressor.
 */

#include <mgba/core/core.h>
#include <mgba/feature/video-logger.h>
#include <mgba/feature/video-backend.h>
#include <mgba/gb/core.h>
#include <mgba/gba/core.h>

#include <mgba-util/geometry.h>
#include <mgba-util/memory.h>
#include <mgba-util/vfs.h>

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* -- Stubs for the surrounding build ------------------------------------- */

/* video-backend.c's constructor registers the VIDEO category. */
int mLogGenerateCategory(const char* name, const char* id) {
	(void) name;
	(void) id;
	return 0;
}

/* -- Fake core ----------------------------------------------------------- */

struct OracleCore {
	struct mCore d;
	struct mVideoLogger* logger;
	struct mVideoLogContext* context;
	uint8_t* state;
	size_t state_size;
	uint32_t seed;
	enum mPlatform platform_value;
	int start_calls;
	int end_calls;
	int load_calls;
};

static void _fill_state(const struct OracleCore* core, uint8_t* buffer, size_t size) {
	size_t i;
	for (i = 0; i < size; ++i) {
		buffer[i] = (uint8_t) ((core->seed + i * 37u + (i >> 3)) & 0xFF);
	}
}

static size_t _state_size(struct mCore* core) {
	return ((struct OracleCore*) core)->state_size;
}

static enum mPlatform _platform(const struct mCore* core) {
	return ((const struct OracleCore*) core)->platform_value;
}

static void _start_video_log(struct mCore* core, struct mVideoLogContext* context) {
	struct OracleCore* oracle = (struct OracleCore*) core;
	++oracle->start_calls;
	int channel_id = mVideoLoggerAddChannel(context);
	oracle->logger = malloc(sizeof(*oracle->logger));
	mVideoLoggerRendererCreate(oracle->logger, false);
	mVideoLoggerAttachChannel(oracle->logger, context, channel_id);
	oracle->logger->block = false;
	oracle->context = context;
}

static void _end_video_log(struct mCore* core) {
	struct OracleCore* oracle = (struct OracleCore*) core;
	++oracle->end_calls;
	free(oracle->logger);
	oracle->logger = NULL;
}

static struct OracleCore* _core_new(uint32_t seed, size_t state_size, enum mPlatform platform) {
	struct OracleCore* oracle = calloc(1, sizeof(*oracle));
	struct mCore* core = &oracle->d;
	core->platform = _platform;
	core->stateSize = _state_size;
	core->startVideoLog = _start_video_log;
	core->endVideoLog = _end_video_log;
	oracle->state_size = state_size;
	oracle->state = malloc(state_size ? state_size : 1);
	oracle->seed = seed;
	oracle->platform_value = platform;
	_fill_state(oracle, oracle->state, state_size);
	return oracle;
}

/* The savestate entry points video-logger.c calls. */
bool mCoreSaveStateNamed(struct mCore* core, struct VFile* vf, int flags) {
	(void) flags;
	struct OracleCore* oracle = (struct OracleCore*) core;
	vf->write(vf, oracle->state, oracle->state_size);
	return true;
}

bool mCoreLoadStateNamed(struct mCore* core, struct VFile* vf, int flags) {
	(void) flags;
	struct OracleCore* oracle = (struct OracleCore*) core;
	++oracle->load_calls;
	ssize_t read = vf->read(vf, oracle->state, oracle->state_size);
	(void) read;
	return true;
}

struct mCore* GBAVideoLogPlayerCreate(void) {
	return &_core_new(0, 0, mPLATFORM_GBA)->d;
}

struct mCore* GBVideoLogPlayerCreate(void) {
	return &_core_new(0, 0, mPLATFORM_GB)->d;
}

/* -- Helpers ------------------------------------------------------------- */

static uint8_t* _dump_vfile(struct VFile* vf, size_t* out_len) {
	ssize_t size = vf->size(vf);
	size_t length = size > 0 ? (size_t) size : 0;
	uint8_t* buffer = malloc(length ? length : 1);
	vf->seek(vf, 0, SEEK_SET);
	size_t got = length ? (size_t) vf->read(vf, buffer, length) : 0;
	if (got != length) {
		length = got;
	}
	*out_len = length;
	return buffer;
}

static uint32_t _fnv1a(const uint8_t* data, size_t length) {
	uint32_t hash = 2166136261u;
	size_t i;
	for (i = 0; i < length; ++i) {
		hash ^= data[i];
		hash *= 16777619u;
	}
	return hash;
}

/* -- Recorder ------------------------------------------------------------ */

struct OracleRec {
	struct OracleCore* core;
	struct mVideoLogContext* context;
	struct VFile* output;
	uint8_t* vram;
	size_t vram_size;
	uint8_t scratch[64];
};

static uint16_t* _vram_block(struct mVideoLogger* logger, uint32_t address) {
	struct OracleRec* rec = logger->context;
	return (uint16_t*) (rec->vram + address);
}

void* oracle_rec_new(uint32_t seed, size_t state_size, int compression, uint32_t vram_size,
                     uint32_t oam_size, uint32_t palette_size, uint32_t n_channels) {
	struct OracleRec* rec = calloc(1, sizeof(*rec));
	rec->core = _core_new(seed, state_size, mPLATFORM_GBA);
	rec->context = mVideoLogContextCreate(&rec->core->d);
	uint32_t extra;
	for (extra = 1; extra < n_channels; ++extra) {
		if (mVideoLoggerAddChannel(rec->context) < 0) {
			break;
		}
	}

	rec->vram_size = vram_size;
	size_t vram_alloc = (vram_size + 0xFFFu) & ~(size_t) 0xFFFu;
	if (!vram_alloc) {
		vram_alloc = 1;
	}
	rec->vram = malloc(vram_alloc);
	size_t i;
	for (i = 0; i < vram_alloc; ++i) {
		rec->vram[i] = (uint8_t) (i * 13u + seed);
	}

	struct mVideoLogger* logger = rec->core->logger;
	logger->vramBlock = _vram_block;
	logger->context = rec;
	logger->vramSize = vram_size;
	logger->oamSize = oam_size;
	logger->paletteSize = palette_size;
	mVideoLoggerRendererInit(logger);

	rec->output = VFileMemChunk(NULL, 0);
	mVideoLogContextSetOutput(rec->context, rec->output);
	mVideoLogContextSetCompression(rec->context, compression);
	mVideoLogContextWriteHeader(rec->context, &rec->core->d);
	return rec;
}

struct mVideoLogger* oracle_rec_logger(void* p) {
	struct OracleRec* rec = p;
	return rec->core->logger;
}

void oracle_rec_fill_vram(void* p, uint32_t offset, uint32_t length, uint32_t seed) {
	struct OracleRec* rec = p;
	uint32_t i;
	for (i = 0; i < length && offset + i < rec->vram_size; ++i) {
		rec->vram[offset + i] = (uint8_t) (seed + i * 7u);
	}
}

void oracle_rec_register(void* p, uint32_t address, uint16_t value) {
	struct OracleRec* rec = p;
	mVideoLoggerRendererWriteVideoRegister(rec->core->logger, address, value);
}

void oracle_rec_vram(void* p, uint32_t address) {
	struct OracleRec* rec = p;
	mVideoLoggerRendererWriteVRAM(rec->core->logger, address);
}

void oracle_rec_palette(void* p, uint32_t address, uint16_t value) {
	struct OracleRec* rec = p;
	mVideoLoggerRendererWritePalette(rec->core->logger, address, value);
}

void oracle_rec_oam(void* p, uint32_t address, uint16_t value) {
	struct OracleRec* rec = p;
	mVideoLoggerRendererWriteOAM(rec->core->logger, address, value);
}

void oracle_rec_scanline(void* p, int y) {
	struct OracleRec* rec = p;
	mVideoLoggerRendererDrawScanline(rec->core->logger, y);
}

void oracle_rec_range(void* p, int start_x, int end_x, int y) {
	struct OracleRec* rec = p;
	mVideoLoggerRendererDrawRange(rec->core->logger, start_x, end_x, y);
}

void oracle_rec_flush(void* p) {
	struct OracleRec* rec = p;
	mVideoLoggerRendererFlush(rec->core->logger);
}

void oracle_rec_frame(void* p) {
	struct OracleRec* rec = p;
	mVideoLoggerRendererFinishFrame(rec->core->logger);
}

void oracle_rec_buffer(void* p, uint32_t id, uint32_t offset, uint32_t length, uint32_t seed) {
	struct OracleRec* rec = p;
	uint32_t i;
	for (i = 0; i < length && i < sizeof(rec->scratch); ++i) {
		rec->scratch[i] = (uint8_t) (seed + i * 5u);
	}
	mVideoLoggerWriteBuffer(rec->core->logger, id, offset, length, rec->scratch);
}

int oracle_rec_add_channel(void* p) {
	struct OracleRec* rec = p;
	return mVideoLoggerAddChannel(rec->context);
}

int oracle_rec_attach(void* p, size_t channel_id) {
	struct OracleRec* rec = p;
	return mVideoLoggerAttachChannel(rec->core->logger, rec->context, channel_id);
}

uint8_t* oracle_rec_destroy(void* p, size_t* out_len) {
	struct OracleRec* rec = p;
	mVideoLogContextDestroy(&rec->core->d, rec->context, false);
	size_t length = 0;
	uint8_t* bytes = _dump_vfile(rec->output, &length);
	rec->output->close(rec->output);
	free(rec->vram);
	free(rec->core->state);
	free(rec->core);
	free(rec);
	*out_len = length;
	return bytes;
}

/* -- Playback ------------------------------------------------------------ */

enum { ORACLE_TRACE_INITIAL = 256 };

struct OraclePb {
	struct mVideoLogContext* context;
	struct mVideoLogger* logger;
	struct VFile* input;

	uint8_t* vram;
	uint8_t* palette;
	uint8_t* oam;
	size_t vram_size;
	size_t palette_size;
	size_t oam_size;

	uint32_t* trace;
	size_t trace_len;
	size_t trace_cap;
	int failed;
};

static void _trace(struct OraclePb* pb, uint32_t value) {
	if (pb->trace_len == pb->trace_cap) {
		size_t cap = pb->trace_cap ? pb->trace_cap * 2 : ORACLE_TRACE_INITIAL;
		pb->trace = realloc(pb->trace, cap * sizeof(*pb->trace));
		pb->trace_cap = cap;
	}
	pb->trace[pb->trace_len++] = value;
}

static bool _parse_packet(struct mVideoLogger* logger,
                          const struct mVideoLoggerDirtyInfo* item) {
	struct OraclePb* pb = logger->context;
	_trace(pb, item->type);
	_trace(pb, item->address);
	_trace(pb, item->value);
	_trace(pb, item->value2);

	switch (item->type) {
	case DIRTY_REGISTER:
		return true;
	case DIRTY_PALETTE:
		if ((size_t) item->address * 2 + 1 < pb->palette_size) {
			pb->palette[item->address * 2] = item->value & 0xFF;
			pb->palette[item->address * 2 + 1] = item->value >> 8;
		}
		return true;
	case DIRTY_OAM:
		if ((size_t) item->address * 2 + 1 < pb->oam_size) {
			pb->oam[item->address * 2] = item->value & 0xFF;
			pb->oam[item->address * 2 + 1] = item->value >> 8;
		}
		return true;
	case DIRTY_VRAM:
		if ((size_t) item->address + 0x1000 <= pb->vram_size) {
			logger->readData(logger, pb->vram + item->address, 0x1000, true);
			_trace(pb, _fnv1a(pb->vram + item->address, 0x1000));
		} else {
			logger->readData(logger, NULL, 0x1000, true);
			_trace(pb, 0xFFFFFFFFu);
		}
		return true;
	case DIRTY_RANGE:
	case DIRTY_SCANLINE:
	case DIRTY_FRAME:
		return true;
	case DIRTY_BUFFER: {
		uint32_t length = item->value2;
		uint8_t* scratch = malloc(length ? length : 1);
		if (length <= 0x1000) {
			logger->readData(logger, scratch, length, true);
			_trace(pb, _fnv1a(scratch, length));
		} else {
			logger->readData(logger, NULL, length, true);
			_trace(pb, 0xFFFFFFFFu);
		}
		free(scratch);
		return true;
	}
	case DIRTY_FLUSH:
		return false;
	default:
		return false;
	}
}

void* oracle_pb_new(const uint8_t* bytes, size_t length, uint32_t vram_size, uint32_t oam_size,
                    uint32_t palette_size) {
	struct OraclePb* pb = calloc(1, sizeof(*pb));
	pb->context = mVideoLogContextCreate(NULL);
	pb->input = VFileMemChunk(length ? bytes : NULL, length);
	if (!mVideoLogContextLoad(pb->context, pb->input)) {
		pb->failed = 2;
		return pb;
	}
	pb->vram_size = vram_size;
	pb->oam_size = oam_size;
	pb->palette_size = palette_size;
	pb->vram = calloc(1, vram_size ? vram_size : 1);
	pb->oam = calloc(1, oam_size ? oam_size : 1);
	pb->palette = calloc(1, palette_size ? palette_size : 1);

	pb->logger = malloc(sizeof(*pb->logger));
	mVideoLoggerRendererCreate(pb->logger, true);
	pb->logger->parsePacket = _parse_packet;
	pb->logger->context = pb;
	pb->logger->vramSize = vram_size;
	pb->logger->oamSize = oam_size;
	pb->logger->paletteSize = palette_size;
	mVideoLoggerRendererInit(pb->logger);
	if (!mVideoLoggerAttachChannel(pb->logger, pb->context, 0)) {
		pb->failed = 3;
	}
	return pb;
}

int oracle_pb_failed(void* p) {
	struct OraclePb* pb = p;
	return pb->failed;
}

int oracle_pb_run(void* p, int block) {
	struct OraclePb* pb = p;
	if (!pb || pb->failed) {
		return 0;
	}
	return mVideoLoggerRendererRun(pb->logger, block) ? 1 : 0;
}

size_t oracle_pb_trace_len(void* p) {
	struct OraclePb* pb = p;
	return pb->trace_len;
}

uint32_t oracle_pb_trace_at(void* p, size_t index) {
	struct OraclePb* pb = p;
	return index < pb->trace_len ? pb->trace[index] : 0;
}

uint32_t oracle_pb_state_hash(void* p) {
	struct OraclePb* pb = p;
	uint32_t hash = 2166136261u;
	uint32_t values[3];
	values[0] = _fnv1a(pb->vram, pb->vram_size);
	values[1] = _fnv1a(pb->oam, pb->oam_size);
	values[2] = _fnv1a(pb->palette, pb->palette_size);
	hash = _fnv1a((const uint8_t*) values, sizeof(values));
	return hash;
}

void oracle_pb_injection_point(void* p, int point) {
	struct OraclePb* pb = p;
	mVideoLoggerInjectionPoint(pb->logger, (enum mVideoLoggerInjectionPoint) point);
}

void oracle_pb_ignore(void* p, uint32_t mask) {
	struct OraclePb* pb = p;
	mVideoLoggerIgnoreAfterInjection(pb->logger, mask);
}

void oracle_pb_inject_register(void* p, uint32_t address, uint16_t value) {
	struct OraclePb* pb = p;
	mVideoLoggerInjectVideoRegister(pb->logger, address, value);
}

void oracle_pb_inject_palette(void* p, uint32_t address, uint16_t value) {
	struct OraclePb* pb = p;
	mVideoLoggerInjectPalette(pb->logger, address, value);
}

void oracle_pb_inject_oam(void* p, uint32_t address, uint16_t value) {
	struct OraclePb* pb = p;
	mVideoLoggerInjectOAM(pb->logger, address, value);
}

void oracle_pb_rewind(void* p) {
	struct OraclePb* pb = p;
	mVideoLogContextRewind(pb->context, NULL);
}

uint32_t oracle_pb_rewind_with_core(void* p, size_t state_size, uint32_t seed, size_t* out_len) {
	struct OraclePb* pb = p;
	struct OracleCore* core = _core_new(seed, state_size, mPLATFORM_GBA);
	mVideoLogContextRewind(pb->context, &core->d);
	uint32_t hash = _fnv1a(core->state, core->state_size);
	*out_len = core->state_size;
	free(core->state);
	free(core);
	return hash;
}

uint32_t oracle_pb_initial_hash(void* p, size_t* out_len) {
	struct OraclePb* pb = p;
	size_t length = 0;
	void* state = mVideoLogContextInitialState(pb->context, &length);
	*out_len = length;
	return _fnv1a(state, length);
}

int oracle_pb_attach(void* p, size_t channel_id) {
	struct OraclePb* pb = p;
	return mVideoLoggerAttachChannel(pb->logger, pb->context, channel_id);
}

void oracle_free(void* p) {
	free(p);
}

void oracle_pb_free(void* p) {
	struct OraclePb* pb = p;
	if (!pb) {
		return;
	}
	if (pb->logger) {
		mVideoLoggerRendererDeinit(pb->logger);
		free(pb->logger);
	}
	mVideoLogContextDestroy(NULL, pb->context, true);
	free(pb->vram);
	free(pb->oam);
	free(pb->palette);
	free(pb->trace);
	free(pb);
}

/* -- Malformed files and platform detection ------------------------------ */

int oracle_log_loaded(const uint8_t* bytes, size_t length) {
	struct mVideoLogContext* context = mVideoLogContextCreate(NULL);
	struct VFile* vf = VFileMemChunk(length ? bytes : NULL, length);
	int ok = mVideoLogContextLoad(context, vf) ? 1 : 0;
	mVideoLogContextDestroy(NULL, context, true);
	return ok;
}

int oracle_log_is_compatible(const uint8_t* bytes, size_t length) {
	struct VFile* vf = VFileMemChunk(length ? bytes : NULL, length);
	int platform = (int) mVideoLogIsCompatible(vf);
	vf->close(vf);
	return platform;
}

int oracle_log_core_find(const uint8_t* bytes, size_t length) {
	struct VFile* vf = VFileMemChunk(length ? bytes : NULL, length);
	struct mCore* core = mVideoLogCoreFind(vf);
	vf->close(vf);
	if (!core) {
		return -1;
	}
	int platform = (int) core->platform(core);
	struct OracleCore* oracle = (struct OracleCore*) core;
	free(oracle->state);
	free(oracle);
	return platform;
}

/* -- Video backend ------------------------------------------------------- */

struct OracleBackend {
	struct VideoBackend d;
	struct mRectangle layers[VIDEO_LAYER_MAX];
	int images[VIDEO_LAYER_MAX][2];
};

static void _backend_set_layer(struct VideoBackend* v, enum VideoLayer layer,
                               const struct mRectangle* dims) {
	struct OracleBackend* backend = (struct OracleBackend*) v;
	backend->layers[layer] = *dims;
}

static void _backend_layer_dimensions(const struct VideoBackend* v, enum VideoLayer layer,
                                      struct mRectangle* dims) {
	const struct OracleBackend* backend = (const struct OracleBackend*) v;
	*dims = backend->layers[layer];
}

static void _backend_set_image_size(struct VideoBackend* v, enum VideoLayer layer, int width,
                                    int height) {
	struct OracleBackend* backend = (struct OracleBackend*) v;
	backend->images[layer][0] = width;
	backend->images[layer][1] = height;
}

static void _backend_image_size(struct VideoBackend* v, enum VideoLayer layer, int* width,
                                int* height) {
	struct OracleBackend* backend = (struct OracleBackend*) v;
	*width = backend->images[layer][0];
	*height = backend->images[layer][1];
}

void* oracle_backend_new(void) {
	struct OracleBackend* backend = calloc(1, sizeof(*backend));
	backend->d.setLayerDimensions = _backend_set_layer;
	backend->d.layerDimensions = _backend_layer_dimensions;
	backend->d.setImageSize = _backend_set_image_size;
	backend->d.imageSize = _backend_image_size;
	return backend;
}

void oracle_backend_free(void* p) {
	free(p);
}

void oracle_backend_set_image(void* p, int layer, int width, int height) {
	struct OracleBackend* backend = p;
	backend->images[layer][0] = width;
	backend->images[layer][1] = height;
}

void oracle_backend_set_layer(void* p, int layer, int x, int y, int width, int height) {
	struct OracleBackend* backend = p;
	struct mRectangle dims = { x, y, width, height };
	backend->layers[layer] = dims;
}

void oracle_backend_get_layer(void* p, int layer, int* x, int* y, int* width, int* height) {
	struct OracleBackend* backend = p;
	*x = backend->layers[layer].x;
	*y = backend->layers[layer].y;
	*width = backend->layers[layer].width;
	*height = backend->layers[layer].height;
}

void oracle_backend_get_frame(void* p, int* x, int* y, int* width, int* height) {
	struct OracleBackend* backend = p;
	struct mRectangle frame;
	VideoBackendGetFrame(&backend->d, &frame);
	*x = frame.x;
	*y = frame.y;
	*width = frame.width;
	*height = frame.height;
}

void oracle_backend_get_frame_size(void* p, unsigned* width, unsigned* height) {
	struct OracleBackend* backend = p;
	VideoBackendGetFrameSize(&backend->d, width, height);
}

void oracle_backend_recenter(void* p, unsigned scale) {
	struct OracleBackend* backend = p;
	VideoBackendRecenter(&backend->d, scale);
}
