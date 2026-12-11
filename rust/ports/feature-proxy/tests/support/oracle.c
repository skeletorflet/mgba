/* Test oracle for src/feature/proxy-backend.c and src/feature/thread-proxy.c.
 *
 * Both C units are compiled in and driven through the same scripts as the Rust port. The
 * command proxy runs against a recording `struct VideoBackend` on a real runner thread; the
 * thread proxy runs against a recording logger sink. The traces are compared by the Rust
 * tests.
 *
 * `thread-proxy.c` calls `mVideoLoggerRendererCreate`/`mVideoLoggerRendererRun` from
 * video-logger.c, which is a separate unit (and port). The stubs below implement the same
 * dispatch for a logger with no attached log channel, which is how the threaded proxy is used;
 * `readData`/`parsePacket` are the proxy's real callbacks.
 */

#include <mgba/feature/proxy-backend.h>
#include <mgba/feature/thread-proxy.h>
#include <mgba/feature/video-logger.h>

#include <mgba-util/geometry.h>
#include <mgba-util/ring-fifo.h>
#include <mgba-util/threading.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* -- Stubs for the surrounding build ------------------------------------- */

int _mLOG_CAT_VIDEO = -1;
int _mLOG_CAT_GBA_VIDEO = -1;

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

void mVideoLoggerRendererCreate(struct mVideoLogger* logger, bool readonly) {
	memset(logger, 0, sizeof(*logger));
	logger->block = readonly;
}

/* `mVideoLoggerRendererRun` with `dataContext == NULL`: no injection, and DIRTY_DUMMY or an
 * unknown type is a corrupted queue. */
bool mVideoLoggerRendererRun(struct mVideoLogger* logger, bool block) {
	struct mVideoLoggerDirtyInfo buffer;
	while (logger->readData(logger, &buffer, sizeof(buffer), block)) {
		switch (buffer.type) {
		case DIRTY_SCANLINE:
		case DIRTY_REGISTER:
		case DIRTY_PALETTE:
		case DIRTY_OAM:
		case DIRTY_VRAM:
		case DIRTY_FLUSH:
		case DIRTY_FRAME:
		case DIRTY_RANGE:
		case DIRTY_BUFFER:
			if (!logger->parsePacket(logger, &buffer)) {
				return true;
			}
			break;
		default:
			return false;
		}
	}
	return !block;
}

/* -- Growable byte buffers ----------------------------------------------- */

struct Buffer {
	uint8_t* data;
	size_t length;
	size_t capacity;
};

static void _bufferAppend(struct Buffer* buffer, const void* data, size_t length) {
	if (buffer->length + length + 1 > buffer->capacity) {
		size_t capacity = buffer->capacity ? buffer->capacity : 1024;
		while (capacity < buffer->length + length + 1) {
			capacity *= 2;
		}
		buffer->data = realloc(buffer->data, capacity);
		buffer->capacity = capacity;
	}
	memcpy(buffer->data + buffer->length, data, length);
	buffer->length += length;
	buffer->data[buffer->length] = '\0';
}

/* -- Recording video backend --------------------------------------------- */

struct OraclePB {
	struct mVideoProxyBackend proxy;
	struct VideoBackend backend;
	struct Buffer trace;
	volatile LONG wakeups;
	volatile LONG done;
	Thread thread;
	int started;
};

static void _pbPush(struct OraclePB* oracle, const char* format, ...) {
	char line[256];
	va_list args;
	va_start(args, format);
	int length = vsnprintf(line, sizeof(line), format, args);
	va_end(args);
	if (length < 0) {
		return;
	}
	if ((size_t) length >= sizeof(line)) {
		length = (int) sizeof(line) - 1;
	}
	_bufferAppend(&oracle->trace, line, (size_t) length);
}

static struct OraclePB* _pbFromBackend(struct VideoBackend* backend) {
	return containerof(backend, struct OraclePB, backend);
}

static void _pbInit(struct VideoBackend* backend, WHandle handle) {
	_pbPush(_pbFromBackend(backend), "init %llu\n", (unsigned long long) (uintptr_t) handle);
}

static void _pbDeinit(struct VideoBackend* backend) {
	struct OraclePB* oracle = _pbFromBackend(backend);
	_pbPush(oracle, "deinit\n");
	InterlockedExchange(&oracle->done, 1);
}

static void _pbSetLayerDimensions(struct VideoBackend* backend, enum VideoLayer layer, const struct mRectangle* dims) {
	_pbPush(_pbFromBackend(backend), "set_layer_dimensions %u %d %d %d %d\n", (unsigned) layer,
	        dims->x, dims->y, dims->width, dims->height);
}

static void _pbLayerDimensions(const struct VideoBackend* backend, enum VideoLayer layer, struct mRectangle* dims) {
	dims->x = (int) layer * 7;
	dims->y = (int) layer * 11;
	dims->width = 320 + (int) layer;
	dims->height = 240 + (int) layer;
	_pbPush(_pbFromBackend((struct VideoBackend*) backend), "layer_dimensions %u %d %d %d %d\n",
	        (unsigned) layer, dims->x, dims->y, dims->width, dims->height);
}

static void _pbSwap(struct VideoBackend* backend) {
	_pbPush(_pbFromBackend(backend), "swap\n");
}

static void _pbClear(struct VideoBackend* backend) {
	_pbPush(_pbFromBackend(backend), "clear\n");
}

static void _pbContextResized(struct VideoBackend* backend, unsigned w, unsigned h, unsigned maxW, unsigned maxH) {
	_pbPush(_pbFromBackend(backend), "context_resized %u %u %u %u\n", w, h, maxW, maxH);
}

static void _pbSetImageSize(struct VideoBackend* backend, enum VideoLayer layer, int w, int h) {
	_pbPush(_pbFromBackend(backend), "set_image_size %u %d %d\n", (unsigned) layer, w, h);
}

static void _pbImageSize(const struct VideoBackend* backend, enum VideoLayer layer, int* w, int* h) {
	*w = 100 + (int) layer;
	*h = 200 + (int) layer;
	_pbPush(_pbFromBackend((struct VideoBackend*) backend), "image_size %u %d %d\n", (unsigned) layer, *w, *h);
}

static void _pbSetImage(struct VideoBackend* backend, enum VideoLayer layer, const void* frame) {
	_pbPush(_pbFromBackend(backend), "set_image %u %llu\n", (unsigned) layer,
	        (unsigned long long) (uintptr_t) frame);
}

static void _pbDrawFrame(struct VideoBackend* backend) {
	_pbPush(_pbFromBackend(backend), "draw_frame\n");
}

static void _pbWakeup(struct mVideoProxyBackend* proxy, void* context) {
	(void) proxy;
	InterlockedIncrement(&((struct OraclePB*) context)->wakeups);
}

static DWORD WINAPI _pbRunner(void* context) {
	struct OraclePB* oracle = context;
	while (!oracle->done) {
		if (!mVideoProxyBackendRun(&oracle->proxy, false)) {
			SwitchToThread();
		}
	}
	return 0;
}

void* oracle_pb_new(void) {
	struct OraclePB* oracle = calloc(1, sizeof(*oracle));
	oracle->backend.init = _pbInit;
	oracle->backend.deinit = _pbDeinit;
	oracle->backend.setLayerDimensions = _pbSetLayerDimensions;
	oracle->backend.layerDimensions = _pbLayerDimensions;
	oracle->backend.swap = _pbSwap;
	oracle->backend.clear = _pbClear;
	oracle->backend.contextResized = _pbContextResized;
	oracle->backend.setImageSize = _pbSetImageSize;
	oracle->backend.imageSize = _pbImageSize;
	oracle->backend.setImage = _pbSetImage;
	oracle->backend.drawFrame = _pbDrawFrame;
	mVideoProxyBackendInit(&oracle->proxy, &oracle->backend);
	oracle->proxy.wakeupCb = _pbWakeup;
	oracle->proxy.context = oracle;
	return oracle;
}

void oracle_pb_start(void* handle) {
	struct OraclePB* oracle = handle;
	oracle->thread = CreateThread(NULL, 0, _pbRunner, oracle, 0, NULL);
	oracle->started = 1;
}

void oracle_pb_free(void* handle) {
	struct OraclePB* oracle = handle;
	if (oracle->started) {
		WaitForSingleObject(oracle->thread, INFINITE);
		CloseHandle(oracle->thread);
	}
	mVideoProxyBackendDeinit(&oracle->proxy);
	free(oracle->trace.data);
	free(oracle);
}

void oracle_pb_submit(void* handle, int32_t type, int32_t layer, int32_t a, int32_t b, int32_t c,
                      int32_t d, uint64_t pointer, int32_t* out) {
	struct OraclePB* oracle = handle;
	struct mVideoBackendCommand cmd;
	union mVideoBackendCommandData reply;
	memset(&cmd, 0, sizeof(cmd));
	memset(&reply, 0, sizeof(reply));
	cmd.cmd = (enum mVideoBackendCommandType) type;
	if (type == mVB_CMD_INIT) {
		cmd.handle = (WHandle) (uintptr_t) pointer;
	} else {
		cmd.layer = (enum VideoLayer) layer;
	}
	switch (type) {
	case mVB_CMD_SET_LAYER_DIMENSIONS:
		cmd.data.dims.x = a;
		cmd.data.dims.y = b;
		cmd.data.dims.width = c;
		cmd.data.dims.height = d;
		break;
	case mVB_CMD_CONTEXT_RESIZED:
		cmd.data.u.width = (unsigned) a;
		cmd.data.u.height = (unsigned) b;
		cmd.data.u.maxW = (unsigned) c;
		cmd.data.u.maxH = (unsigned) d;
		break;
	case mVB_CMD_SET_IMAGE_SIZE:
		cmd.data.s.width = a;
		cmd.data.s.height = b;
		break;
	case mVB_CMD_SET_IMAGE:
		cmd.data.image = (const void*) (uintptr_t) pointer;
		break;
	default:
		break;
	}
	mVideoProxyBackendSubmit(&oracle->proxy, &cmd, &reply);
	if (out) {
		out[0] = out[1] = out[2] = out[3] = 0;
		switch (type) {
		case mVB_CMD_LAYER_DIMENSIONS:
			out[0] = reply.dims.x;
			out[1] = reply.dims.y;
			out[2] = reply.dims.width;
			out[3] = reply.dims.height;
			break;
		case mVB_CMD_IMAGE_SIZE:
			out[0] = reply.s.width;
			out[1] = reply.s.height;
			break;
		default:
			break;
		}
	}
}

int32_t oracle_pb_wakeups(void* handle) {
	return (int32_t) ((struct OraclePB*) handle)->wakeups;
}

int32_t oracle_pb_command_is_blocking(int32_t command) {
	return mVideoProxyBackendCommandIsBlocking((enum mVideoBackendCommandType) command) ? 1 : 0;
}

void oracle_pb_sizes(size_t* out) {
	out[0] = sizeof(struct mVideoBackendCommand);
	out[1] = sizeof(union mVideoBackendCommandData);
}

void oracle_pb_trace(void* handle, char* out, size_t size) {
	struct OraclePB* oracle = handle;
	size_t length = oracle->trace.length;
	if (length >= size) {
		length = size ? size - 1 : 0;
	}
	if (size) {
		memcpy(out, oracle->trace.data ? (const char*) oracle->trace.data : "", length);
		out[length] = '\0';
	}
}

/* -- Recording thread proxy sink ----------------------------------------- */

struct OracleTP {
	struct mVideoThreadProxy proxy;
	struct Buffer packets;
	struct Buffer payload;
	struct Buffer events;
	int stopped;
};

static struct OracleTP* _tpFromLogger(struct mVideoLogger* logger) {
	return logger->context;
}

static void _tpPacket(struct OracleTP* oracle, const void* data, size_t length) {
	_bufferAppend(&oracle->packets, data, length);
}

static void _tpPayload(struct OracleTP* oracle, const void* data, size_t length) {
	_bufferAppend(&oracle->payload, data, length);
}

static bool _tpParse(struct mVideoLogger* logger, const struct mVideoLoggerDirtyInfo* item) {
	struct OracleTP* oracle = _tpFromLogger(logger);
	_tpPacket(oracle, item, sizeof(*item));
	switch (item->type) {
	case DIRTY_VRAM: {
		uint8_t buffer[0x1000];
		logger->readData(logger, buffer, sizeof(buffer), true);
		_tpPayload(oracle, buffer, sizeof(buffer));
		break;
	}
	case DIRTY_BUFFER: {
		size_t length = item->value2;
		uint8_t* buffer = malloc(length ? length : 1);
		logger->readData(logger, buffer, length, true);
		_tpPayload(oracle, buffer, length);
		free(buffer);
		break;
	}
	case DIRTY_FLUSH:
		/* The GBA proxy renderer returns false for a flush, ending the current run. */
		return false;
	default:
		break;
	}
	return true;
}

static void _tpEvent(struct mVideoLogger* logger, enum mVideoLoggerEvent event) {
	struct OracleTP* oracle = _tpFromLogger(logger);
	uint32_t value = (uint32_t) event;
	_bufferAppend(&oracle->events, &value, sizeof(value));
}

void* oracle_tp_new(void) {
	struct OracleTP* oracle = calloc(1, sizeof(*oracle));
	mVideoThreadProxyCreate(&oracle->proxy);
	oracle->proxy.d.parsePacket = _tpParse;
	oracle->proxy.d.handleEvent = _tpEvent;
	oracle->proxy.d.context = oracle;
	oracle->proxy.d.init(&oracle->proxy.d);
	return oracle;
}

void oracle_tp_free(void* handle) {
	struct OracleTP* oracle = handle;
	if (!oracle->stopped) {
		oracle->proxy.d.deinit(&oracle->proxy.d);
		oracle->stopped = 1;
	}
	free(oracle->packets.data);
	free(oracle->payload.data);
	free(oracle->events.data);
	free(oracle);
}

void oracle_tp_stop(void* handle) {
	struct OracleTP* oracle = handle;
	if (!oracle->stopped) {
		oracle->proxy.d.deinit(&oracle->proxy.d);
		oracle->stopped = 1;
	}
}

int32_t oracle_tp_write(void* handle, const void* data, size_t length) {
	struct OracleTP* oracle = handle;
	return oracle->proxy.d.writeData(&oracle->proxy.d, data, length) ? 1 : 0;
}

int32_t oracle_tp_read(void* handle, void* out, size_t length, int32_t block) {
	struct OracleTP* oracle = handle;
	return oracle->proxy.d.readData(&oracle->proxy.d, out, length, block != 0) ? 1 : 0;
}

void oracle_tp_wait(void* handle) {
	struct OracleTP* oracle = handle;
	oracle->proxy.d.wait(&oracle->proxy.d);
}

void oracle_tp_wake(void* handle, int32_t y) {
	struct OracleTP* oracle = handle;
	oracle->proxy.d.wake(&oracle->proxy.d, y);
}

void oracle_tp_event(void* handle, int32_t event) {
	struct OracleTP* oracle = handle;
	oracle->proxy.d.postEvent(&oracle->proxy.d, (enum mVideoLoggerEvent) event);
}

void oracle_tp_reset(void* handle) {
	struct OracleTP* oracle = handle;
	oracle->proxy.d.reset(&oracle->proxy.d);
}

int32_t oracle_tp_state(void* handle) {
	struct OracleTP* oracle = handle;
	if (oracle->stopped) {
		return 0;
	}
	MutexLock(&oracle->proxy.mutex);
	int32_t state = (int32_t) oracle->proxy.threadState;
	MutexUnlock(&oracle->proxy.mutex);
	return state;
}

size_t oracle_tp_packet_count(void* handle) {
	return ((struct OracleTP*) handle)->packets.length / sizeof(struct mVideoLoggerDirtyInfo);
}

void oracle_tp_packet_at(void* handle, size_t index, uint8_t* out) {
	struct OracleTP* oracle = handle;
	memcpy(out, oracle->packets.data + index * sizeof(struct mVideoLoggerDirtyInfo),
	       sizeof(struct mVideoLoggerDirtyInfo));
}

size_t oracle_tp_event_count(void* handle) {
	return ((struct OracleTP*) handle)->events.length / sizeof(uint32_t);
}

int32_t oracle_tp_event_at(void* handle, size_t index) {
	struct OracleTP* oracle = handle;
	uint32_t event;
	memcpy(&event, oracle->events.data + index * sizeof(uint32_t), sizeof(event));
	return (int32_t) event;
}

size_t oracle_tp_payload_size(void* handle) {
	return ((struct OracleTP*) handle)->payload.length;
}

void oracle_tp_payload(void* handle, uint8_t* out, size_t size) {
	struct OracleTP* oracle = handle;
	size_t length = oracle->payload.length < size ? oracle->payload.length : size;
	memcpy(out, oracle->payload.data, length);
}
