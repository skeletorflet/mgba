/* Differential-test oracle for the GB audio port.
 *
 * `src/gb/audio.c` and `src/gb/io.c` are compiled unmodified. This file supplies the machine
 * they run against:
 *
 *  - a real `struct GB` with its real IO page, timer divider, model and speed;
 *  - the real mTiming scheduler, audio ring buffer and circle buffer;
 *  - a recording mAVStream so postAudioFrame/postAudioBuffer calls can be compared;
 *  - no-op video/serial/timer/HDMA entry points, which the IO switch references but the audio
 *    tests never call through (only the audio and wave registers are exercised);
 *  - GBInterrupt and the mCoreSync hooks, counted instead of touching platform state.
 *
 * Only the emulator-core seam is faked. Register masks, enable gating, wave-window semantics,
 * frame sequencing and every sample are produced by the unmodified C.
 */

#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/sync.h>
#include <mgba/core/timing.h>
#include <mgba/gb/interface.h>
#include <mgba/internal/gb/audio.h>
#include <mgba/internal/gb/gb.h>
#include <mgba/internal/gb/io.h>
#include <mgba/internal/gb/memory.h>
#include <mgba/internal/gb/serialize.h>
#include <mgba/internal/gb/sio.h>
#include <mgba/internal/gb/timer.h>
#include <mgba/internal/gb/video.h>
#include <mgba-util/audio-buffer.h>

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_MAX_FRAME_CALLS 131072
#define ORACLE_MAX_BUFFER_CALLS 4096

struct OracleAudioState {
	int32_t ch1_sweep_shift, ch1_sweep_time, ch1_sweep_step, ch1_sweep_direction,
	    ch1_sweep_enable, ch1_sweep_occurred, ch1_sweep_real_frequency;
	int32_t ch1_env_length, ch1_env_duty, ch1_env_step_time, ch1_env_initial_volume,
	    ch1_env_current_volume, ch1_env_direction, ch1_env_dead, ch1_env_next_step;
	int32_t ch1_frequency, ch1_length, ch1_stop, ch1_last_update, ch1_index, ch1_sample;
	int32_t ch2_sweep_shift, ch2_sweep_time, ch2_sweep_step, ch2_sweep_direction,
	    ch2_sweep_enable, ch2_sweep_occurred, ch2_sweep_real_frequency;
	int32_t ch2_env_length, ch2_env_duty, ch2_env_step_time, ch2_env_initial_volume,
	    ch2_env_current_volume, ch2_env_direction, ch2_env_dead, ch2_env_next_step;
	int32_t ch2_frequency, ch2_length, ch2_stop, ch2_last_update, ch2_index, ch2_sample;
	int32_t ch3_size, ch3_bank, ch3_enable, ch3_sample, ch3_volume, ch3_rate, ch3_stop,
	    ch3_window, ch3_readable, ch3_next_update;
	uint32_t ch3_length;
	uint8_t ch3_wavedata[16];
	int32_t ch4_env_length, ch4_env_duty, ch4_env_step_time, ch4_env_initial_volume,
	    ch4_env_current_volume, ch4_env_direction, ch4_env_dead, ch4_env_next_step;
	int32_t ch4_ratio, ch4_frequency, ch4_power, ch4_stop, ch4_length, ch4_n_samples,
	    ch4_samples, ch4_sample;
	uint32_t ch4_lfsr, ch4_last_event;

	int32_t volume_right, volume_left;
	int32_t ch_right[4], ch_left[4];
	int32_t playing[4];
	int32_t frame, skip_frame;
	int32_t sample_interval, style, timing_factor;
	int32_t last_sample, sample_index, cap_left, cap_right;
	int16_t current_samples[GB_MAX_SAMPLES * 2];
	int32_t enable;
	uint32_t samples;
	int32_t force_disable_ch[4];
	int32_t master_volume;

	uint8_t io[GB_SIZE_IO];
	uint32_t timer_internal_div, double_speed, model;

	int32_t current_time, next_event;
	int32_t sample_when, sample_scheduled;
	uint32_t buffer_available;

	uint32_t frame_call_count;
	uint32_t buffer_call_count;
	uint32_t produce_count, consume_count, lock_count;
	uint32_t interrupt_count;
	int32_t produce_result;
	int32_t stream_present, stream_frame, stream_buffer;
};

struct Oracle {
	struct GB gb;
	struct mCoreSync sync;
	struct mAVStream stream;
	int32_t relativeCycles;
	int32_t nextEvent;

	uint32_t frameCallCount;
	int16_t frameCalls[ORACLE_MAX_FRAME_CALLS * 2];
	uint32_t bufferCallCount;
	uint32_t bufferAvailableCalls[ORACLE_MAX_BUFFER_CALLS];
	uint32_t produceCount;
	uint32_t consumeCount;
	uint32_t lockCount;
	uint32_t interruptCount;
	int32_t produceResult;
	int32_t streamPresent;
	int32_t streamFrame;
	int32_t streamBuffer;
};

#define ORACLE_OF_GB(gb) ((struct Oracle*) (gb))
#define ORACLE_OF_AUDIO(audio) ((struct Oracle*) ((char*) (audio) - offsetof(struct Oracle, gb.audio)))
#define ORACLE_OF_SYNC(sync) ((struct Oracle*) ((char*) (sync) - offsetof(struct Oracle, sync)))
#define ORACLE_OF_STREAM(stream) ((struct Oracle*) ((char*) (stream) - offsetof(struct Oracle, stream)))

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

/* ---- machine hooks ---- */

void GBInterrupt(struct GB* gb) {
	++ORACLE_OF_GB(gb)->interruptCount;
}

void GBUpdateIRQs(struct GB* gb) {
	(void) gb;
}

/* The JOYP read path invokes the core-callback list; the audio tests never read JOYP. */
size_t mCoreCallbacksListSize(const struct mCoreCallbacksList* vector) {
	(void) vector;
	return 0;
}

const struct mCoreCallbacks* mCoreCallbacksListGetConstPointer(
    const struct mCoreCallbacksList* vector, size_t location) {
	(void) vector;
	(void) location;
	return NULL;
}

/* ---- sync hooks ---- */

bool mCoreSyncProduceAudio(struct mCoreSync* sync, const struct mAudioBuffer* buffer) {
	(void) buffer;
	struct Oracle* oracle = ORACLE_OF_SYNC(sync);
	++oracle->produceCount;
	return oracle->produceResult != 0;
}

void mCoreSyncLockAudio(struct mCoreSync* sync) {
	++ORACLE_OF_SYNC(sync)->lockCount;
}

void mCoreSyncUnlockAudio(struct mCoreSync* sync) {
	(void) sync;
}

void mCoreSyncConsumeAudio(struct mCoreSync* sync) {
	++ORACLE_OF_SYNC(sync)->consumeCount;
}

/* ---- stream hooks ---- */

static void OraclePostAudioFrame(struct mAVStream* stream, int16_t left, int16_t right) {
	struct Oracle* oracle = ORACLE_OF_STREAM(stream);
	if (!oracle->streamFrame) {
		return;
	}
	if (oracle->frameCallCount < ORACLE_MAX_FRAME_CALLS) {
		oracle->frameCalls[oracle->frameCallCount * 2] = left;
		oracle->frameCalls[oracle->frameCallCount * 2 + 1] = right;
		++oracle->frameCallCount;
	}
}

static void OraclePostAudioBuffer(struct mAVStream* stream, struct mAudioBuffer* buffer) {
	struct Oracle* oracle = ORACLE_OF_STREAM(stream);
	if (!oracle->streamBuffer) {
		return;
	}
	if (oracle->bufferCallCount < ORACLE_MAX_BUFFER_CALLS) {
		oracle->bufferAvailableCalls[oracle->bufferCallCount] =
		    (uint32_t) mAudioBufferAvailable(buffer);
		++oracle->bufferCallCount;
	}
}

static void OracleAudioRateChanged(struct mAVStream* stream, unsigned rate) {
	(void) stream;
	(void) rate;
}

/* ---- unreachable IO switch stubs ---- */

void GBSIOWriteSB(struct GBSIO* sio, uint8_t value) {
	(void) sio;
	(void) value;
}

void GBSIOWriteSC(struct GBSIO* sio, uint8_t value) {
	(void) sio;
	(void) value;
}

void GBTimerDivReset(struct GBTimer* timer) {
	(void) timer;
}

uint8_t GBTimerUpdateTAC(struct GBTimer* timer, GBRegisterTAC tac) {
	(void) timer;
	return tac;
}

void GBVideoProcessDots(struct GBVideo* video, uint32_t cyclesLate) {
	(void) video;
	(void) cyclesLate;
}

void GBVideoWriteLCDC(struct GBVideo* video, GBRegisterLCDC value) {
	(void) video;
	(void) value;
}

void GBVideoWriteSTAT(struct GBVideo* video, GBRegisterSTAT value) {
	(void) video;
	(void) value;
}

void GBVideoWriteLYC(struct GBVideo* video, uint8_t value) {
	(void) video;
	(void) value;
}

void GBVideoWritePalette(struct GBVideo* video, uint16_t address, uint8_t value) {
	(void) video;
	(void) address;
	(void) value;
}

void GBVideoWriteSGBPacket(struct GBVideo* video, uint8_t* data) {
	(void) video;
	(void) data;
}

void GBVideoDisableCGB(struct GBVideo* video) {
	(void) video;
}

void GBVideoSwitchBank(struct GBVideo* video, uint8_t value) {
	(void) video;
	(void) value;
}

void GBMemoryDMA(struct GB* gb, uint16_t base) {
	(void) gb;
	(void) base;
}

uint8_t GBMemoryWriteHDMA5(struct GB* gb, uint8_t value) {
	(void) gb;
	return value;
}

void GBMemorySwitchWramBank(struct GBMemory* memory, int bank) {
	(void) memory;
	(void) bank;
}

void GBUnmapBIOS(struct GB* gb) {
	(void) gb;
}

/* ---- fixture ---- */

void* oracle_audio_new(int style, int model, uint32_t samples) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	struct GB* gb = &oracle->gb;
	gb->model = model;
	gb->sync = &oracle->sync;
	gb->stream = &oracle->stream;
	oracle->stream.postAudioFrame = OraclePostAudioFrame;
	oracle->stream.postAudioBuffer = OraclePostAudioBuffer;
	oracle->stream.audioRateChanged = OracleAudioRateChanged;
	oracle->produceResult = 1;
	oracle->streamPresent = 1;
	oracle->streamFrame = 1;
	oracle->streamBuffer = 1;
	gb->audio.p = gb;
	gb->audio.timing = &gb->timing;
	mTimingInit(&gb->timing, &oracle->relativeCycles, &oracle->nextEvent);
	GBAudioInit(&gb->audio, samples, &gb->memory.io[GB_REG_NR52], (enum GBAudioStyle) style);
	GBAudioReset(&gb->audio);
	return oracle;
}

void oracle_audio_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	GBAudioDeinit(&oracle->gb.audio);
	free(oracle);
}

void oracle_audio_reset(void* handle) {
	struct Oracle* oracle = handle;
	GBAudioReset(&oracle->gb.audio);
}

void oracle_audio_resize_buffer(void* handle, uint32_t samples) {
	struct Oracle* oracle = handle;
	GBAudioResizeBuffer(&oracle->gb.audio, samples);
}

void oracle_audio_set_machine(void* handle, uint32_t internal_div, uint32_t double_speed, int model) {
	struct Oracle* oracle = handle;
	oracle->gb.timer.internalDiv = internal_div;
	oracle->gb.doubleSpeed = double_speed;
	oracle->gb.model = model;
}

void oracle_audio_set_stream(void* handle, int present, int frame, int buffer) {
	struct Oracle* oracle = handle;
	oracle->streamPresent = present;
	oracle->streamFrame = frame;
	oracle->streamBuffer = buffer;
	oracle->gb.stream = present ? &oracle->stream : NULL;
}

void oracle_audio_set_produce(void* handle, int result) {
	struct Oracle* oracle = handle;
	oracle->produceResult = result;
}

void oracle_audio_write(void* handle, uint32_t address, uint8_t value) {
	struct Oracle* oracle = handle;
	GBIOWrite(&oracle->gb, address, value);
}

uint8_t oracle_audio_read(void* handle, uint32_t address) {
	struct Oracle* oracle = handle;
	return GBIORead(&oracle->gb, address);
}

void oracle_audio_update_frame(void* handle) {
	struct Oracle* oracle = handle;
	GBAudioUpdateFrame(&oracle->gb.audio);
}

int32_t oracle_audio_tick(void* handle, int32_t cycles) {
	struct Oracle* oracle = handle;
	return mTimingTick(&oracle->gb.timing, cycles);
}

int32_t oracle_audio_current_time(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingCurrentTime(&oracle->gb.timing);
}

int32_t oracle_audio_next_event(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingNextEvent(&oracle->gb.timing);
}

int32_t oracle_audio_until_sample(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingUntil(&oracle->gb.timing, &oracle->gb.audio.sampleEvent);
}

int oracle_audio_sample_scheduled(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingIsScheduled(&oracle->gb.timing, &oracle->gb.audio.sampleEvent) ? 1 : 0;
}

size_t oracle_audio_buffer_dump(void* handle, int16_t* out, size_t max_frames) {
	struct Oracle* oracle = handle;
	return mAudioBufferDump(&oracle->gb.audio.buffer, out, max_frames, 0);
}

size_t oracle_audio_buffer_available(void* handle) {
	struct Oracle* oracle = handle;
	return mAudioBufferAvailable(&oracle->gb.audio.buffer);
}

size_t oracle_audio_frame_calls(void* handle, int16_t* out, size_t max_calls) {
	struct Oracle* oracle = handle;
	size_t count = oracle->frameCallCount < max_calls ? oracle->frameCallCount : max_calls;
	memcpy(out, oracle->frameCalls, count * 2 * sizeof(int16_t));
	return count;
}

size_t oracle_audio_buffer_calls(void* handle, uint32_t* out, size_t max_calls) {
	struct Oracle* oracle = handle;
	size_t count = oracle->bufferCallCount < max_calls ? oracle->bufferCallCount : max_calls;
	memcpy(out, oracle->bufferAvailableCalls, count * sizeof(uint32_t));
	return count;
}

void oracle_audio_get_state(void* handle, struct OracleAudioState* out) {
	struct Oracle* oracle = handle;
	struct GB* gb = &oracle->gb;
	struct GBAudio* audio = &gb->audio;
	memset(out, 0, sizeof(*out));

	out->ch1_sweep_shift = audio->ch1.sweep.shift;
	out->ch1_sweep_time = audio->ch1.sweep.time;
	out->ch1_sweep_step = audio->ch1.sweep.step;
	out->ch1_sweep_direction = audio->ch1.sweep.direction;
	out->ch1_sweep_enable = audio->ch1.sweep.enable;
	out->ch1_sweep_occurred = audio->ch1.sweep.occurred;
	out->ch1_sweep_real_frequency = audio->ch1.sweep.realFrequency;
	out->ch1_env_length = audio->ch1.envelope.length;
	out->ch1_env_duty = audio->ch1.envelope.duty;
	out->ch1_env_step_time = audio->ch1.envelope.stepTime;
	out->ch1_env_initial_volume = audio->ch1.envelope.initialVolume;
	out->ch1_env_current_volume = audio->ch1.envelope.currentVolume;
	out->ch1_env_direction = audio->ch1.envelope.direction;
	out->ch1_env_dead = audio->ch1.envelope.dead;
	out->ch1_env_next_step = audio->ch1.envelope.nextStep;
	out->ch1_frequency = audio->ch1.control.frequency;
	out->ch1_length = audio->ch1.control.length;
	out->ch1_stop = audio->ch1.control.stop;
	out->ch1_last_update = audio->ch1.lastUpdate;
	out->ch1_index = audio->ch1.index;
	out->ch1_sample = audio->ch1.sample;

	out->ch2_sweep_shift = audio->ch2.sweep.shift;
	out->ch2_sweep_time = audio->ch2.sweep.time;
	out->ch2_sweep_step = audio->ch2.sweep.step;
	out->ch2_sweep_direction = audio->ch2.sweep.direction;
	out->ch2_sweep_enable = audio->ch2.sweep.enable;
	out->ch2_sweep_occurred = audio->ch2.sweep.occurred;
	out->ch2_sweep_real_frequency = audio->ch2.sweep.realFrequency;
	out->ch2_env_length = audio->ch2.envelope.length;
	out->ch2_env_duty = audio->ch2.envelope.duty;
	out->ch2_env_step_time = audio->ch2.envelope.stepTime;
	out->ch2_env_initial_volume = audio->ch2.envelope.initialVolume;
	out->ch2_env_current_volume = audio->ch2.envelope.currentVolume;
	out->ch2_env_direction = audio->ch2.envelope.direction;
	out->ch2_env_dead = audio->ch2.envelope.dead;
	out->ch2_env_next_step = audio->ch2.envelope.nextStep;
	out->ch2_frequency = audio->ch2.control.frequency;
	out->ch2_length = audio->ch2.control.length;
	out->ch2_stop = audio->ch2.control.stop;
	out->ch2_last_update = audio->ch2.lastUpdate;
	out->ch2_index = audio->ch2.index;
	out->ch2_sample = audio->ch2.sample;

	out->ch3_size = audio->ch3.size;
	out->ch3_bank = audio->ch3.bank;
	out->ch3_enable = audio->ch3.enable;
	out->ch3_sample = audio->ch3.sample;
	out->ch3_length = audio->ch3.length;
	out->ch3_volume = audio->ch3.volume;
	out->ch3_rate = audio->ch3.rate;
	out->ch3_stop = audio->ch3.stop;
	out->ch3_window = audio->ch3.window;
	out->ch3_readable = audio->ch3.readable;
	out->ch3_next_update = audio->ch3.nextUpdate;
	memcpy(out->ch3_wavedata, audio->ch3.wavedata8, sizeof(out->ch3_wavedata));

	out->ch4_env_length = audio->ch4.envelope.length;
	out->ch4_env_duty = audio->ch4.envelope.duty;
	out->ch4_env_step_time = audio->ch4.envelope.stepTime;
	out->ch4_env_initial_volume = audio->ch4.envelope.initialVolume;
	out->ch4_env_current_volume = audio->ch4.envelope.currentVolume;
	out->ch4_env_direction = audio->ch4.envelope.direction;
	out->ch4_env_dead = audio->ch4.envelope.dead;
	out->ch4_env_next_step = audio->ch4.envelope.nextStep;
	out->ch4_ratio = audio->ch4.ratio;
	out->ch4_frequency = audio->ch4.frequency;
	out->ch4_power = audio->ch4.power;
	out->ch4_stop = audio->ch4.stop;
	out->ch4_length = audio->ch4.length;
	out->ch4_lfsr = audio->ch4.lfsr;
	out->ch4_n_samples = audio->ch4.nSamples;
	out->ch4_samples = audio->ch4.samples;
	out->ch4_last_event = audio->ch4.lastEvent;
	out->ch4_sample = audio->ch4.sample;

	out->volume_right = audio->volumeRight;
	out->volume_left = audio->volumeLeft;
	out->ch_right[0] = audio->ch1Right;
	out->ch_right[1] = audio->ch2Right;
	out->ch_right[2] = audio->ch3Right;
	out->ch_right[3] = audio->ch4Right;
	out->ch_left[0] = audio->ch1Left;
	out->ch_left[1] = audio->ch2Left;
	out->ch_left[2] = audio->ch3Left;
	out->ch_left[3] = audio->ch4Left;
	out->playing[0] = audio->playingCh1;
	out->playing[1] = audio->playingCh2;
	out->playing[2] = audio->playingCh3;
	out->playing[3] = audio->playingCh4;
	out->frame = audio->frame;
	out->skip_frame = audio->skipFrame;
	out->sample_interval = audio->sampleInterval;
	out->style = audio->style;
	out->timing_factor = audio->timingFactor;
	out->last_sample = audio->lastSample;
	out->sample_index = audio->sampleIndex;
	out->cap_left = audio->capLeft;
	out->cap_right = audio->capRight;
	for (size_t i = 0; i < GB_MAX_SAMPLES; ++i) {
		out->current_samples[i * 2] = audio->currentSamples[i].left;
		out->current_samples[i * 2 + 1] = audio->currentSamples[i].right;
	}
	out->enable = audio->enable;
	out->samples = audio->samples;
	for (size_t i = 0; i < 4; ++i) {
		out->force_disable_ch[i] = audio->forceDisableCh[i];
	}
	out->master_volume = audio->masterVolume;

	memcpy(out->io, gb->memory.io, sizeof(out->io));
	out->timer_internal_div = gb->timer.internalDiv;
	out->double_speed = gb->doubleSpeed;
	out->model = (uint32_t) gb->model;

	out->current_time = mTimingCurrentTime(&gb->timing);
	out->next_event = mTimingNextEvent(&gb->timing);
	out->sample_when = audio->sampleEvent.when;
	out->sample_scheduled = mTimingIsScheduled(&gb->timing, &audio->sampleEvent) ? 1 : 0;
	out->buffer_available = (uint32_t) mAudioBufferAvailable(&audio->buffer);

	out->frame_call_count = oracle->frameCallCount;
	out->buffer_call_count = oracle->bufferCallCount;
	out->produce_count = oracle->produceCount;
	out->consume_count = oracle->consumeCount;
	out->lock_count = oracle->lockCount;
	out->interrupt_count = oracle->interruptCount;
	out->produce_result = oracle->produceResult;
	out->stream_present = oracle->streamPresent;
	out->stream_frame = oracle->streamFrame;
	out->stream_buffer = oracle->streamBuffer;
}
