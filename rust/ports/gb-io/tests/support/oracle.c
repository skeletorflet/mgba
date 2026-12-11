/* Differential-test oracle for the GB I/O port.
 *
 * `src/gb/io.c` is compiled unmodified against the real mGBA headers together with the real
 * audio, timer and video units and the real `mTiming` scheduler. This file supplies the machine
 * around them:
 *
 *  - a `struct GB` and `SM83Core` with the I/O page, key source, model, double-speed latch and
 *    SGB controller registers;
 *  - a logging `GBVideoRenderer` with the same callbacks as the Rust test renderer;
 *  - the IRQ/frame/sync hooks, the cache-set seams and the allocator `video.c` uses;
 *  - recording stubs for the units outside this port: serial (`GBSIOWriteSB/SC`) and the four
 *    memory entry points `io.c` calls;
 *  - one registered `keysRead` core callback so the JOYP read path is observable.
 *
 * `struct Oracle` starts with `struct GB`, so hooks receiving a `GB*` recover the oracle with a
 * plain cast. Concurrent tests share no state.
 */

#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/sync.h>
#include <mgba/core/timing.h>
#include <mgba/gb/interface.h>
#include <mgba/internal/gb/audio.h>
#include <mgba/internal/gb/gb.h>
#include <mgba/internal/gb/io.h>
#include <mgba/internal/gb/serialize.h>
#include <mgba/internal/gb/sio.h>
#include <mgba/internal/gb/timer.h>
#include <mgba/internal/gb/video.h>
#include <mgba/internal/sm83/sm83.h>
#include <mgba-util/audio-buffer.h>

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_IO_SIZE 0x80
#define ORACLE_LOG_CAPACITY 1024

enum OracleRenderKind {
	ORACLE_R_INIT = 1,
	ORACLE_R_DEINIT = 2,
	ORACLE_R_WRITE_REGISTER = 3,
	ORACLE_R_WRITE_PALETTE = 4,
	ORACLE_R_WRITE_SGB_PACKET = 5,
	ORACLE_R_DRAW_RANGE = 6,
	ORACLE_R_FINISH_SCANLINE = 7,
	ORACLE_R_FINISH_FRAME = 8,
	ORACLE_R_ENABLE_SGB_BORDER = 9,
};

struct Oracle;

struct OracleRenderer {
	struct GBVideoRenderer d;
	struct Oracle* oracle;
};

struct OracleState {
	uint8_t io[ORACLE_IO_SIZE];
	uint8_t ie;
	uint32_t model;
	uint32_t double_speed;
	uint32_t master_cycles;
	int32_t relative_cycles;
	int32_t execution_state;
	uint8_t key_source;
	uint8_t allow_opposing;

	int32_t sgb_bit;
	uint8_t current_sgb_bits;
	uint8_t sgb_increment;
	uint8_t sgb_packet[16];
	uint8_t sgb_controllers;
	uint8_t sgb_current_controller;

	int32_t video_mode;
	int32_t video_ly;
	int32_t video_x;
	int32_t video_dot_clock;
	int32_t video_stat;
	int32_t video_bcp_index;
	int32_t video_ocp_index;
	uint8_t video_bcp_increment;
	uint8_t video_ocp_increment;
	int32_t video_vram_current_bank;
	uint16_t video_palette[64];
	uint16_t video_dmg_palette[12];
	uint8_t video_sgb_command_header;
	int32_t video_sgb_buffer_index;
	uint8_t video_sgb_packet_buffer[128];
	uint8_t video_mode_scheduled;
	uint8_t video_frame_scheduled;
	int32_t video_mode_in;
	int32_t video_frame_in;

	uint32_t timer_internal_div;
	int32_t timer_next_div;
	uint32_t timer_tima_period;
	int32_t timer_irq_in;
	int32_t timer_event_in;
	uint8_t timer_irq_scheduled;
	uint8_t timer_event_scheduled;

	uint8_t audio_enable;
	uint32_t audio_style;
	int32_t audio_frame;
	uint8_t audio_skip_frame;
	uint8_t audio_volume_right;
	uint8_t audio_volume_left;
	uint8_t audio_ch_right[4];
	uint8_t audio_ch_left[4];
	uint8_t audio_playing[4];

	int32_t audio_ch1_frequency;
	int32_t audio_ch1_length;
	uint8_t audio_ch1_stop;
	int32_t audio_ch1_last_update;
	uint8_t audio_ch1_index;
	int8_t audio_ch1_sample;
	int32_t audio_ch1_env_length;
	int32_t audio_ch1_env_duty;
	int32_t audio_ch1_env_step_time;
	int32_t audio_ch1_env_initial_volume;
	int32_t audio_ch1_env_current_volume;
	uint8_t audio_ch1_env_direction;
	int32_t audio_ch1_env_dead;
	int32_t audio_ch1_env_next_step;
	int32_t audio_ch1_sweep_shift;
	int32_t audio_ch1_sweep_time;
	int32_t audio_ch1_sweep_step;
	uint8_t audio_ch1_sweep_direction;
	uint8_t audio_ch1_sweep_enable;
	uint8_t audio_ch1_sweep_occurred;
	int32_t audio_ch1_sweep_real_frequency;

	int32_t audio_ch2_frequency;
	int32_t audio_ch2_length;
	uint8_t audio_ch2_stop;
	int32_t audio_ch2_last_update;
	uint8_t audio_ch2_index;
	int8_t audio_ch2_sample;
	int32_t audio_ch2_env_length;
	int32_t audio_ch2_env_duty;
	int32_t audio_ch2_env_step_time;
	int32_t audio_ch2_env_initial_volume;
	int32_t audio_ch2_env_current_volume;
	uint8_t audio_ch2_env_direction;
	int32_t audio_ch2_env_dead;
	int32_t audio_ch2_env_next_step;

	int32_t audio_ch3_length;
	int32_t audio_ch3_volume;
	int32_t audio_ch3_rate;
	uint8_t audio_ch3_size;
	uint8_t audio_ch3_bank;
	uint8_t audio_ch3_enable;
	int8_t audio_ch3_sample;
	uint8_t audio_ch3_stop;
	uint8_t audio_ch3_readable;
	int32_t audio_ch3_window;
	int32_t audio_ch3_next_update;
	uint8_t audio_ch3_wavedata[16];

	int32_t audio_ch4_ratio;
	int32_t audio_ch4_frequency;
	uint8_t audio_ch4_power;
	uint8_t audio_ch4_stop;
	int32_t audio_ch4_length;
	uint32_t audio_ch4_lfsr;
	int32_t audio_ch4_n_samples;
	int32_t audio_ch4_samples;
	uint32_t audio_ch4_last_event;
	int8_t audio_ch4_sample;
	int32_t audio_ch4_env_length;
	int32_t audio_ch4_env_duty;
	int32_t audio_ch4_env_step_time;
	int32_t audio_ch4_env_initial_volume;
	int32_t audio_ch4_env_current_volume;
	uint8_t audio_ch4_env_direction;
	int32_t audio_ch4_env_dead;
	int32_t audio_ch4_env_next_step;

	int32_t audio_last_sample;
	int32_t audio_sample_index;
	int32_t audio_cap_left;
	int32_t audio_cap_right;
	int16_t audio_current_samples[GB_MAX_SAMPLES * 2];
	int32_t audio_sample_in;
	uint8_t audio_sample_scheduled;
	int32_t audio_scheduling_factor;

	uint32_t irq_updates;
	uint32_t interrupts;
	uint32_t frame_started;
	uint32_t frame_ended;
	uint32_t post_frames;
	uint32_t keys_read;
	uint32_t sio_sb_writes;
	uint32_t sio_sc_writes;
	uint8_t sio_sb;
	uint8_t sio_sc;
	uint32_t dma_calls;
	uint32_t hdma5_calls;
	uint32_t wram_calls;
	uint32_t unmap_calls;
	uint16_t dma_base;
	uint8_t hdma5_value;
	uint8_t hdma5_return;
	int32_t wram_bank;

	uint32_t log_count;
	int32_t log_kind[ORACLE_LOG_CAPACITY];
	int32_t log_a[ORACLE_LOG_CAPACITY];
	int32_t log_b[ORACLE_LOG_CAPACITY];
	int32_t log_c[ORACLE_LOG_CAPACITY];
	uint8_t log_packet[ORACLE_LOG_CAPACITY * 16];
};

struct Oracle {
	struct GB gb;
	struct SM83Core cpu;
	int32_t relativeCycles;
	int32_t nextEvent;
	struct mCoreSync sync;
	uint8_t keySource;
	struct OracleRenderer renderer;
	struct mCoreCallbacks callbacks;

	uint32_t irqUpdates;
	uint32_t interrupts;
	uint32_t frameStarted;
	uint32_t frameEnded;
	uint32_t postFrames;
	uint32_t keysRead;
	uint32_t sioSbWrites;
	uint32_t sioScWrites;
	uint8_t sioSb;
	uint8_t sioSc;
	uint32_t dmaCalls;
	uint32_t hdma5Calls;
	uint32_t wramCalls;
	uint32_t unmapCalls;
	uint16_t dmaBase;
	uint8_t hdma5Value;
	uint8_t hdma5Return;
	int32_t wramBank;

	uint32_t logCount;
	int32_t logKind[ORACLE_LOG_CAPACITY];
	int32_t logA[ORACLE_LOG_CAPACITY];
	int32_t logB[ORACLE_LOG_CAPACITY];
	int32_t logC[ORACLE_LOG_CAPACITY];
	uint8_t logPacket[ORACLE_LOG_CAPACITY][16];
};

static struct Oracle* OracleOfGB(struct GB* gb) {
	return (struct Oracle*) gb;
}

static struct Oracle* OracleOfRenderer(struct GBVideoRenderer* renderer) {
	return ((struct OracleRenderer*) renderer)->oracle;
}

static void OracleLog(struct Oracle* oracle, int32_t kind, int32_t a, int32_t b, int32_t c) {
	if (oracle->logCount < ORACLE_LOG_CAPACITY) {
		uint32_t index = oracle->logCount;
		oracle->logKind[index] = kind;
		oracle->logA[index] = a;
		oracle->logB[index] = b;
		oracle->logC[index] = c;
		++oracle->logCount;
	}
}

/* ---- logging ---- */

int mLogGenerateCategory(const char* name, const char* id) {
	(void) name;
	(void) id;
	return 0;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

/* Declared by `mLOG_DECLARE_CATEGORY(GB)` in gb.h and defined by gb.c. */
int _mLOG_CAT_GB = 0;

/* ---- machine hooks ---- */

void GBUpdateIRQs(struct GB* gb) {
	++OracleOfGB(gb)->irqUpdates;
}

void GBInterrupt(struct GB* gb) {
	++OracleOfGB(gb)->interrupts;
}

void GBFrameStarted(struct GB* gb) {
	++OracleOfGB(gb)->frameStarted;
}

void GBFrameEnded(struct GB* gb) {
	++OracleOfGB(gb)->frameEnded;
}

void mCoreSyncPostFrame(struct mCoreSync* sync) {
	struct Oracle* oracle = (struct Oracle*) ((uintptr_t) sync - offsetof(struct Oracle, sync));
	++oracle->postFrames;
}

bool mCoreSyncProduceAudio(struct mCoreSync* sync, const struct mAudioBuffer* buffer) {
	(void) sync;
	(void) buffer;
	return true;
}

void mCoreSyncLockAudio(struct mCoreSync* sync) {
	(void) sync;
}

void mCoreSyncUnlockAudio(struct mCoreSync* sync) {
	(void) sync;
}

void mCoreSyncConsumeAudio(struct mCoreSync* sync) {
	(void) sync;
}

static void OracleKeysRead(void* context) {
	++((struct Oracle*) context)->keysRead;
}

size_t mCoreCallbacksListSize(const struct mCoreCallbacksList* vector) {
	return vector->size;
}

const struct mCoreCallbacks* mCoreCallbacksListGetConstPointer(
    const struct mCoreCallbacksList* vector, size_t location) {
	return &vector->vector[location];
}

/* ---- allocator, cache seams ---- */

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size ? size : 1);
}

void mappedMemoryFree(void* memory, size_t size) {
	(void) size;
	free(memory);
}

void GBVideoCacheWriteVideoRegister(struct mCacheSet* cache, uint16_t address, uint8_t value) {
	(void) cache;
	(void) address;
	(void) value;
}

void mCacheSetWriteVRAM(struct mCacheSet* cache, uint32_t address) {
	(void) cache;
	(void) address;
}

void mCacheSetWritePalette(struct mCacheSet* cache, uint32_t entry, mColor color) {
	(void) cache;
	(void) entry;
	(void) color;
}

/* ---- logging renderer ---- */

static void OracleRendererInit(struct GBVideoRenderer* renderer, enum GBModel model, bool borders) {
	(void) model;
	(void) borders;
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_INIT, 0, 0, 0);
}

static void OracleRendererDeinit(struct GBVideoRenderer* renderer) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_DEINIT, 0, 0, 0);
}

static uint8_t OracleRendererWriteVideoRegister(
    struct GBVideoRenderer* renderer, uint16_t address, uint8_t value) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_WRITE_REGISTER, address, value, value);
	return value;
}

static void OracleRendererWriteSGBPacket(struct GBVideoRenderer* renderer, uint8_t* data) {
	struct Oracle* oracle = OracleOfRenderer(renderer);
	if (oracle->logCount < ORACLE_LOG_CAPACITY) {
		memcpy(oracle->logPacket[oracle->logCount], data, 16);
	}
	OracleLog(oracle, ORACLE_R_WRITE_SGB_PACKET, data[0], data[1], 0);
}

static void OracleRendererWriteVRAM(struct GBVideoRenderer* renderer, uint16_t address) {
	(void) renderer;
	(void) address;
}

static void OracleRendererWriteOAM(struct GBVideoRenderer* renderer, uint16_t oam) {
	(void) renderer;
	(void) oam;
}

static void OracleRendererWritePalette(
    struct GBVideoRenderer* renderer, int index, uint16_t value) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_WRITE_PALETTE, index, value, 0);
}

static void OracleRendererDrawRange(
    struct GBVideoRenderer* renderer, int startX, int endX, int y) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_DRAW_RANGE, startX, endX, y);
}

static void OracleRendererFinishScanline(struct GBVideoRenderer* renderer, int y) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_FINISH_SCANLINE, y, 0, 0);
}

static void OracleRendererFinishFrame(struct GBVideoRenderer* renderer) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_FINISH_FRAME, 0, 0, 0);
}

static void OracleRendererEnableSGBBorder(struct GBVideoRenderer* renderer, bool enable) {
	OracleLog(OracleOfRenderer(renderer), ORACLE_R_ENABLE_SGB_BORDER, enable, 0, 0);
}

static void OracleRendererGetPixels(
    struct GBVideoRenderer* renderer, size_t* stride, const void** pixels) {
	(void) renderer;
	(void) stride;
	*pixels = NULL;
}

static void OracleRendererPutPixels(
    struct GBVideoRenderer* renderer, size_t stride, const void* pixels) {
	(void) renderer;
	(void) stride;
	(void) pixels;
}

static void OracleInitRenderer(struct Oracle* oracle) {
	struct GBVideoRenderer* renderer = &oracle->renderer.d;
	memset(&oracle->renderer, 0, sizeof(oracle->renderer));
	oracle->renderer.oracle = oracle;
	renderer->init = OracleRendererInit;
	renderer->deinit = OracleRendererDeinit;
	renderer->writeVideoRegister = OracleRendererWriteVideoRegister;
	renderer->writeSGBPacket = OracleRendererWriteSGBPacket;
	renderer->writeVRAM = OracleRendererWriteVRAM;
	renderer->writeOAM = OracleRendererWriteOAM;
	renderer->writePalette = OracleRendererWritePalette;
	renderer->drawRange = OracleRendererDrawRange;
	renderer->finishScanline = OracleRendererFinishScanline;
	renderer->finishFrame = OracleRendererFinishFrame;
	renderer->enableSGBBorder = OracleRendererEnableSGBBorder;
	renderer->getPixels = OracleRendererGetPixels;
	renderer->putPixels = OracleRendererPutPixels;
}

/* ---- units outside this port ---- */

void GBSIOWriteSB(struct GBSIO* sio, uint8_t value) {
	struct Oracle* oracle = (struct Oracle*) ((char*) sio - (offsetof(struct Oracle, gb) + offsetof(struct GB, sio)));
	oracle->sioSb = value;
	++oracle->sioSbWrites;
}

void GBSIOWriteSC(struct GBSIO* sio, uint8_t value) {
	struct Oracle* oracle = (struct Oracle*) ((char*) sio - (offsetof(struct Oracle, gb) + offsetof(struct GB, sio)));
	oracle->sioSc = value;
	++oracle->sioScWrites;
}

void GBMemoryDMA(struct GB* gb, uint16_t base) {
	struct Oracle* oracle = OracleOfGB(gb);
	oracle->dmaBase = base;
	++oracle->dmaCalls;
}

uint8_t GBMemoryWriteHDMA5(struct GB* gb, uint8_t value) {
	struct Oracle* oracle = OracleOfGB(gb);
	oracle->hdma5Value = value;
	++oracle->hdma5Calls;
	return oracle->hdma5Return;
}

void GBMemorySwitchWramBank(struct GBMemory* memory, int bank) {
	struct Oracle* oracle = (struct Oracle*) ((char*) memory - (offsetof(struct Oracle, gb) + offsetof(struct GB, memory)));
	oracle->wramBank = bank;
	++oracle->wramCalls;
}

void GBUnmapBIOS(struct GB* gb) {
	++OracleOfGB(gb)->unmapCalls;
}

/* ---- lifecycle ---- */

void* oracle_new(int model, int style) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	struct GB* gb = &oracle->gb;
	gb->cpu = &oracle->cpu;
	oracle->cpu.executionState = SM83_CORE_FETCH;
	gb->model = (enum GBModel) model;
	gb->sync = &oracle->sync;
	gb->keySource = &oracle->keySource;
	oracle->keySource = 0xFF;
	gb->allowOpposingDirections = true;

	gb->video.p = gb;
	gb->timer.p = gb;
	gb->sio.p = gb;
	gb->audio.p = gb;
	gb->audio.timing = &gb->timing;

	oracle->callbacks.context = oracle;
	oracle->callbacks.keysRead = OracleKeysRead;
	gb->coreCallbacks.vector = &oracle->callbacks;
	gb->coreCallbacks.size = 1;
	gb->coreCallbacks.capacity = 1;

	OracleInitRenderer(oracle);
	gb->audio.nr52 = &gb->memory.io[GB_REG_NR52];

	mTimingInit(&gb->timing, &oracle->relativeCycles, &oracle->nextEvent);
	GBAudioInit(&gb->audio, 0x400, gb->audio.nr52, (enum GBAudioStyle) style);
	GBVideoInit(&gb->video);
	gb->video.renderer = &oracle->renderer.d;
	GBTimerReset(&gb->timer);
	GBAudioReset(&gb->audio);
	GBVideoReset(&gb->video);
	oracle->hdma5Return = 0xFF;
	return oracle;
}

void oracle_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	GBVideoDeinit(&oracle->gb.video);
	GBAudioDeinit(&oracle->gb.audio);
	if (oracle->gb.coreCallbacks.vector == &oracle->callbacks) {
		oracle->gb.coreCallbacks.vector = NULL;
	}
	free(oracle);
}

void oracle_init(void* handle) {
	GBIOInit(&((struct Oracle*) handle)->gb);
}

void oracle_reset(void* handle) {
	GBIOReset(&((struct Oracle*) handle)->gb);
}

void oracle_write(void* handle, uint32_t address, uint8_t value) {
	GBIOWrite(&((struct Oracle*) handle)->gb, address, value);
}

uint8_t oracle_read(void* handle, uint32_t address) {
	return GBIORead(&((struct Oracle*) handle)->gb, address);
}

void oracle_test_keypad_irq(void* handle) {
	GBTestKeypadIRQ(&((struct Oracle*) handle)->gb);
}

void oracle_clear_log(void* handle) {
	struct Oracle* oracle = handle;
	oracle->logCount = 0;
	memset(oracle->logKind, 0, sizeof(oracle->logKind));
	memset(oracle->logA, 0, sizeof(oracle->logA));
	memset(oracle->logB, 0, sizeof(oracle->logB));
	memset(oracle->logC, 0, sizeof(oracle->logC));
	memset(oracle->logPacket, 0, sizeof(oracle->logPacket));
}

/* ---- state seed ---- */

void oracle_set_machine(
    void* handle, uint32_t model, uint32_t doubleSpeed, uint32_t masterCycles,
    int32_t relativeCycles, int32_t executionState, uint8_t keySource, uint8_t allowOpposing) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	gb->model = (enum GBModel) model;
	gb->doubleSpeed = doubleSpeed;
	gb->timing.masterCycles = masterCycles;
	oracle->relativeCycles = relativeCycles;
	oracle->cpu.executionState = (enum SM83ExecutionState) executionState;
	oracle->keySource = keySource;
	gb->allowOpposingDirections = allowOpposing != 0;
}

void oracle_set_sgb(
    void* handle, uint8_t controller, uint8_t controllers, int32_t bit, uint8_t currentBits,
    uint8_t increment, const uint8_t* packet) {
	struct Oracle* oracle = handle;
	oracle->gb.sgbCurrentController = controller;
	oracle->gb.sgbControllers = controllers;
	oracle->gb.sgbBit = bit;
	oracle->gb.currentSgbBits = currentBits;
	oracle->gb.sgbIncrement = increment != 0;
	if (packet) {
		memcpy(oracle->gb.sgbPacket, packet, 16);
	}
}

void oracle_set_timer(
    void* handle, uint32_t internalDiv, int32_t nextDiv, uint32_t timaPeriod, int32_t irqIn,
    int32_t eventIn, uint8_t irqScheduled, uint8_t eventScheduled) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	gb->timer.internalDiv = internalDiv;
	gb->timer.nextDiv = nextDiv;
	gb->timer.timaPeriod = timaPeriod;
	mTimingDeschedule(&gb->timing, &gb->timer.irq);
	mTimingDeschedule(&gb->timing, &gb->timer.event);
	int32_t now = (int32_t) gb->timing.masterCycles + oracle->relativeCycles;
	gb->timer.irq.when = (uint32_t) (now + irqIn);
	gb->timer.event.when = (uint32_t) (now + eventIn);
	if (irqScheduled) {
		mTimingSchedule(&gb->timing, &gb->timer.irq, irqIn);
	}
	if (eventScheduled) {
		mTimingSchedule(&gb->timing, &gb->timer.event, eventIn);
	}
}

void oracle_set_video(
    void* handle, int32_t mode, int32_t ly, int32_t x, int32_t dotClock, int32_t stat,
    int32_t bcpIndex, int32_t ocpIndex, uint8_t bcpIncrement, uint8_t ocpIncrement) {
	struct Oracle* oracle = handle;
	struct GBVideo* video = &oracle->gb.video;
	video->mode = mode;
	video->ly = ly;
	video->x = x;
	video->dotClock = dotClock;
	video->stat = stat;
	video->bcpIndex = bcpIndex;
	video->ocpIndex = ocpIndex;
	video->bcpIncrement = bcpIncrement != 0;
	video->ocpIncrement = ocpIncrement != 0;
}

void oracle_set_video_palette(void* handle, uint32_t index, uint32_t value) {
	struct Oracle* oracle = handle;
	if (index < 64) {
		oracle->gb.video.palette[index] = (uint16_t) value;
	}
}

void oracle_set_audio(
    void* handle, uint8_t enable, uint8_t playing0, uint8_t playing1, uint8_t playing2,
    uint8_t playing3, int8_t sample1, int8_t sample2, int8_t sample3, int8_t sample4,
    uint8_t ch3Readable, int32_t ch3Window, int32_t ch3Rate, uint8_t ch3Enable, int32_t frame,
    const uint8_t* wavedata) {
	struct Oracle* oracle = handle;
	struct GBAudio* audio = &oracle->gb.audio;
	audio->enable = enable != 0;
	audio->playingCh1 = playing0 != 0;
	audio->playingCh2 = playing1 != 0;
	audio->playingCh3 = playing2 != 0;
	audio->playingCh4 = playing3 != 0;
	audio->ch1.sample = sample1;
	audio->ch2.sample = sample2;
	audio->ch3.sample = sample3;
	audio->ch4.sample = sample4;
	audio->ch3.readable = ch3Readable != 0;
	audio->ch3.window = ch3Window;
	audio->ch3.rate = ch3Rate;
	audio->ch3.enable = ch3Enable != 0;
	audio->frame = frame;
	if (wavedata) {
		memcpy(audio->ch3.wavedata8, wavedata, 16);
	}
}

void oracle_set_hdma5_return(void* handle, uint8_t value) {
	((struct Oracle*) handle)->hdma5Return = value;
}

/* ---- state ---- */

void oracle_serialize(void* handle, uint8_t* io, uint8_t* ie) {
	struct GBSerializedState state;
	memset(&state, 0, sizeof(state));
	GBIOSerialize(&((struct Oracle*) handle)->gb, &state);
	memcpy(io, state.io, ORACLE_IO_SIZE);
	*ie = state.ie;
}

void oracle_deserialize(void* handle, const uint8_t* io, uint8_t ie) {
	struct GBSerializedState state;
	memset(&state, 0, sizeof(state));
	memcpy(state.io, io, ORACLE_IO_SIZE);
	state.ie = ie;
	GBIODeserialize(&((struct Oracle*) handle)->gb, &state);
}

void oracle_get_state(void* handle, struct OracleState* out) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBVideo* video = &gb->video;
	struct GBAudio* audio = &gb->audio;
	int32_t now = (int32_t) gb->timing.masterCycles + oracle->relativeCycles;
	memset(out, 0, sizeof(*out));

	memcpy(out->io, gb->memory.io, ORACLE_IO_SIZE);
	out->ie = gb->memory.ie;
	out->model = (uint32_t) gb->model;
	out->double_speed = gb->doubleSpeed;
	out->master_cycles = gb->timing.masterCycles;
	out->relative_cycles = oracle->relativeCycles;
	out->execution_state = oracle->cpu.executionState;
	out->key_source = oracle->keySource;
	out->allow_opposing = gb->allowOpposingDirections;

	out->sgb_bit = gb->sgbBit;
	out->current_sgb_bits = gb->currentSgbBits;
	out->sgb_increment = gb->sgbIncrement;
	memcpy(out->sgb_packet, gb->sgbPacket, 16);
	out->sgb_controllers = gb->sgbControllers;
	out->sgb_current_controller = gb->sgbCurrentController;

	out->video_mode = video->mode;
	out->video_ly = video->ly;
	out->video_x = video->x;
	out->video_dot_clock = video->dotClock;
	out->video_stat = video->stat;
	out->video_bcp_index = video->bcpIndex;
	out->video_ocp_index = video->ocpIndex;
	out->video_bcp_increment = video->bcpIncrement;
	out->video_ocp_increment = video->ocpIncrement;
	out->video_vram_current_bank = video->vramCurrentBank;
	memcpy(out->video_palette, video->palette, sizeof(out->video_palette));
	memcpy(out->video_dmg_palette, video->dmgPalette, sizeof(out->video_dmg_palette));
	out->video_sgb_command_header = video->sgbCommandHeader;
	out->video_sgb_buffer_index = video->sgbBufferIndex;
	memcpy(out->video_sgb_packet_buffer, video->sgbPacketBuffer, 128);
	out->video_mode_scheduled = mTimingIsScheduled(&gb->timing, &video->modeEvent);
	out->video_frame_scheduled = mTimingIsScheduled(&gb->timing, &video->frameEvent);
	out->video_mode_in = mTimingUntil(&gb->timing, &video->modeEvent);
	out->video_frame_in = mTimingUntil(&gb->timing, &video->frameEvent);

	out->timer_internal_div = gb->timer.internalDiv;
	out->timer_next_div = gb->timer.nextDiv;
	out->timer_tima_period = gb->timer.timaPeriod;
	out->timer_irq_in = mTimingUntil(&gb->timing, &gb->timer.irq);
	out->timer_event_in = mTimingUntil(&gb->timing, &gb->timer.event);
	out->timer_irq_scheduled = mTimingIsScheduled(&gb->timing, &gb->timer.irq);
	out->timer_event_scheduled = mTimingIsScheduled(&gb->timing, &gb->timer.event);

	out->audio_enable = audio->enable;
	out->audio_style = (uint32_t) audio->style;
	out->audio_frame = audio->frame;
	out->audio_skip_frame = audio->skipFrame;
	out->audio_volume_right = audio->volumeRight;
	out->audio_volume_left = audio->volumeLeft;
	out->audio_ch_right[0] = audio->ch1Right;
	out->audio_ch_right[1] = audio->ch2Right;
	out->audio_ch_right[2] = audio->ch3Right;
	out->audio_ch_right[3] = audio->ch4Right;
	out->audio_ch_left[0] = audio->ch1Left;
	out->audio_ch_left[1] = audio->ch2Left;
	out->audio_ch_left[2] = audio->ch3Left;
	out->audio_ch_left[3] = audio->ch4Left;
	out->audio_playing[0] = audio->playingCh1;
	out->audio_playing[1] = audio->playingCh2;
	out->audio_playing[2] = audio->playingCh3;
	out->audio_playing[3] = audio->playingCh4;

	out->audio_ch1_frequency = audio->ch1.control.frequency;
	out->audio_ch1_length = audio->ch1.control.length;
	out->audio_ch1_stop = audio->ch1.control.stop;
	out->audio_ch1_last_update = audio->ch1.lastUpdate;
	out->audio_ch1_index = audio->ch1.index;
	out->audio_ch1_sample = audio->ch1.sample;
	out->audio_ch1_env_length = audio->ch1.envelope.length;
	out->audio_ch1_env_duty = audio->ch1.envelope.duty;
	out->audio_ch1_env_step_time = audio->ch1.envelope.stepTime;
	out->audio_ch1_env_initial_volume = audio->ch1.envelope.initialVolume;
	out->audio_ch1_env_current_volume = audio->ch1.envelope.currentVolume;
	out->audio_ch1_env_direction = audio->ch1.envelope.direction;
	out->audio_ch1_env_dead = audio->ch1.envelope.dead;
	out->audio_ch1_env_next_step = audio->ch1.envelope.nextStep;
	out->audio_ch1_sweep_shift = audio->ch1.sweep.shift;
	out->audio_ch1_sweep_time = audio->ch1.sweep.time;
	out->audio_ch1_sweep_step = audio->ch1.sweep.step;
	out->audio_ch1_sweep_direction = audio->ch1.sweep.direction;
	out->audio_ch1_sweep_enable = audio->ch1.sweep.enable;
	out->audio_ch1_sweep_occurred = audio->ch1.sweep.occurred;
	out->audio_ch1_sweep_real_frequency = audio->ch1.sweep.realFrequency;

	out->audio_ch2_frequency = audio->ch2.control.frequency;
	out->audio_ch2_length = audio->ch2.control.length;
	out->audio_ch2_stop = audio->ch2.control.stop;
	out->audio_ch2_last_update = audio->ch2.lastUpdate;
	out->audio_ch2_index = audio->ch2.index;
	out->audio_ch2_sample = audio->ch2.sample;
	out->audio_ch2_env_length = audio->ch2.envelope.length;
	out->audio_ch2_env_duty = audio->ch2.envelope.duty;
	out->audio_ch2_env_step_time = audio->ch2.envelope.stepTime;
	out->audio_ch2_env_initial_volume = audio->ch2.envelope.initialVolume;
	out->audio_ch2_env_current_volume = audio->ch2.envelope.currentVolume;
	out->audio_ch2_env_direction = audio->ch2.envelope.direction;
	out->audio_ch2_env_dead = audio->ch2.envelope.dead;
	out->audio_ch2_env_next_step = audio->ch2.envelope.nextStep;

	out->audio_ch3_length = audio->ch3.length;
	out->audio_ch3_volume = audio->ch3.volume;
	out->audio_ch3_rate = audio->ch3.rate;
	out->audio_ch3_size = audio->ch3.size;
	out->audio_ch3_bank = audio->ch3.bank;
	out->audio_ch3_enable = audio->ch3.enable;
	out->audio_ch3_sample = audio->ch3.sample;
	out->audio_ch3_stop = audio->ch3.stop;
	out->audio_ch3_readable = audio->ch3.readable;
	out->audio_ch3_window = audio->ch3.window;
	out->audio_ch3_next_update = audio->ch3.nextUpdate;
	memcpy(out->audio_ch3_wavedata, audio->ch3.wavedata8, 16);

	out->audio_ch4_ratio = audio->ch4.ratio;
	out->audio_ch4_frequency = audio->ch4.frequency;
	out->audio_ch4_power = audio->ch4.power;
	out->audio_ch4_stop = audio->ch4.stop;
	out->audio_ch4_length = audio->ch4.length;
	out->audio_ch4_lfsr = audio->ch4.lfsr;
	out->audio_ch4_n_samples = audio->ch4.nSamples;
	out->audio_ch4_samples = audio->ch4.samples;
	out->audio_ch4_last_event = audio->ch4.lastEvent;
	out->audio_ch4_sample = audio->ch4.sample;
	out->audio_ch4_env_length = audio->ch4.envelope.length;
	out->audio_ch4_env_duty = audio->ch4.envelope.duty;
	out->audio_ch4_env_step_time = audio->ch4.envelope.stepTime;
	out->audio_ch4_env_initial_volume = audio->ch4.envelope.initialVolume;
	out->audio_ch4_env_current_volume = audio->ch4.envelope.currentVolume;
	out->audio_ch4_env_direction = audio->ch4.envelope.direction;
	out->audio_ch4_env_dead = audio->ch4.envelope.dead;
	out->audio_ch4_env_next_step = audio->ch4.envelope.nextStep;

	out->audio_last_sample = audio->lastSample;
	out->audio_sample_index = audio->sampleIndex;
	out->audio_cap_left = audio->capLeft;
	out->audio_cap_right = audio->capRight;
	for (size_t i = 0; i < GB_MAX_SAMPLES; ++i) {
		out->audio_current_samples[i * 2] = audio->currentSamples[i].left;
		out->audio_current_samples[i * 2 + 1] = audio->currentSamples[i].right;
	}
	out->audio_sample_in = mTimingUntil(&gb->timing, &audio->sampleEvent);
	out->audio_sample_scheduled = mTimingIsScheduled(&gb->timing, &audio->sampleEvent);
	out->audio_scheduling_factor = audio->timingFactor;
	(void) now;

	out->irq_updates = oracle->irqUpdates;
	out->interrupts = oracle->interrupts;
	out->frame_started = oracle->frameStarted;
	out->frame_ended = oracle->frameEnded;
	out->post_frames = oracle->postFrames;
	out->keys_read = oracle->keysRead;
	out->sio_sb_writes = oracle->sioSbWrites;
	out->sio_sc_writes = oracle->sioScWrites;
	out->sio_sb = oracle->sioSb;
	out->sio_sc = oracle->sioSc;
	out->dma_calls = oracle->dmaCalls;
	out->hdma5_calls = oracle->hdma5Calls;
	out->wram_calls = oracle->wramCalls;
	out->unmap_calls = oracle->unmapCalls;
	out->dma_base = oracle->dmaBase;
	out->hdma5_value = oracle->hdma5Value;
	out->hdma5_return = oracle->hdma5Return;
	out->wram_bank = oracle->wramBank;

	out->log_count = oracle->logCount;
	memcpy(out->log_kind, oracle->logKind, oracle->logCount * sizeof(int32_t));
	memcpy(out->log_a, oracle->logA, oracle->logCount * sizeof(int32_t));
	memcpy(out->log_b, oracle->logB, oracle->logCount * sizeof(int32_t));
	memcpy(out->log_c, oracle->logC, oracle->logCount * sizeof(int32_t));
	memcpy(out->log_packet, oracle->logPacket, oracle->logCount * 16);
}
