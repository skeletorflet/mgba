/* Test oracle for the GBA audio port.
 *
 * Compiles the unmodified src/gba/audio.c and src/gb/audio.c (the PSG core), with the real
 * mGBA timing scheduler, audio buffer and circle buffer. The remaining emulator-core pieces
 * are supplied here deterministically:
 *
 *   - memory.io is the real 512-halfword array from struct GBA;
 *   - the two FIFO DMA descriptors live in the real struct GBADMA array; their update function
 *     is a no-op that only counts calls (the DMA controller itself is out of scope);
 *   - sync/stream/logging/interrupt calls are recorded instead of touching platform state.
 *
 * These are the documented seams: they decide *when* the audio unit is driven, never what
 * sample it produces or what its registers contain. */

#include <mgba/core/cpu.h>
#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/sync.h>
#include <mgba/core/timing.h>
#include <mgba/internal/gba/audio.h>
#include <mgba/internal/gba/dma.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/serialize.h>
#include <mgba/internal/gb/audio.h>
#include <mgba/internal/gb/gb.h>
#include <mgba-util/audio-buffer.h>

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_MAX_FRAME_CALLS 65536
#define ORACLE_MAX_BUFFER_CALLS 16384
#define ORACLE_MAX_RATES 64

struct OracleAudioState {
	/* Channel 1 */
	int32_t ch1_sweep_shift, ch1_sweep_time, ch1_sweep_step, ch1_sweep_direction,
	    ch1_sweep_enable, ch1_sweep_occurred, ch1_sweep_real_frequency;
	int32_t ch1_env_length, ch1_env_duty, ch1_env_step_time, ch1_env_initial_volume,
	    ch1_env_current_volume, ch1_env_direction, ch1_env_dead, ch1_env_next_step;
	int32_t ch1_frequency, ch1_length, ch1_stop, ch1_last_update, ch1_index, ch1_sample;
	/* Channel 2 */
	int32_t ch2_sweep_shift, ch2_sweep_time, ch2_sweep_step, ch2_sweep_direction,
	    ch2_sweep_enable, ch2_sweep_occurred, ch2_sweep_real_frequency;
	int32_t ch2_env_length, ch2_env_duty, ch2_env_step_time, ch2_env_initial_volume,
	    ch2_env_current_volume, ch2_env_direction, ch2_env_dead, ch2_env_next_step;
	int32_t ch2_frequency, ch2_length, ch2_stop, ch2_last_update, ch2_index, ch2_sample;
	/* Channel 3 */
	int32_t ch3_size, ch3_bank, ch3_enable, ch3_sample, ch3_volume, ch3_rate, ch3_stop,
	    ch3_window, ch3_readable, ch3_next_update;
	uint32_t ch3_length;
	uint32_t ch3_wavedata[8];
	/* Channel 4 */
	int32_t ch4_env_length, ch4_env_duty, ch4_env_step_time, ch4_env_initial_volume,
	    ch4_env_current_volume, ch4_env_direction, ch4_env_dead, ch4_env_next_step;
	int32_t ch4_ratio, ch4_frequency, ch4_power, ch4_stop, ch4_length, ch4_n_samples,
	    ch4_samples, ch4_sample;
	uint32_t ch4_lfsr, ch4_last_event;
	/* PSG */
	int32_t frame, skip_frame, psg_sample_interval, psg_enable;
	int32_t playing[4], volume_right, volume_left, ch_right[4], ch_left[4];
	int32_t psg_last_sample, psg_sample_index, psg_cap_left, psg_cap_right;
	int16_t psg_current_samples[64];
	/* GBA wrapper */
	int32_t volume, volume_ch_a, volume_ch_b, ch_a_right, ch_a_left, ch_a_timer,
	    ch_b_right, ch_b_left, ch_b_timer, enable;
	int32_t samples, soundbias, sample_interval, last_sample;
	uint32_t sample_index;
	int16_t current_samples[32];
	int32_t force_disable_ch_a, force_disable_ch_b, master_volume;
	/* FIFOs */
	uint32_t fifo[2][8];
	int32_t fifo_write[2], fifo_read[2];
	uint32_t internal_sample[2];
	int32_t internal_remaining[2], dma_source[2];
	int8_t fifo_samples[2][16];
	/* Timing */
	uint32_t frame_when, sample_when;
	int32_t frame_priority, sample_priority;
	int32_t frame_scheduled, sample_scheduled;
	int32_t time;
	/* IO */
	uint16_t io[512];
	/* DMA descriptors (channels 1 and 2 are the FIFO sources) */
	uint16_t dma_reg[4];
	uint32_t dma_dest[4], dma_when[4];
	int32_t dma_next_count[4], dma_source_offset[4], dma_dest_offset[4];
	uint32_t dma_recalc_count, dma_update_count;
	/* Stream / sync side effects */
	uint32_t rate_count;
	uint32_t rates[ORACLE_MAX_RATES];
	uint32_t frame_call_count;
	int16_t frame_calls[ORACLE_MAX_FRAME_CALLS * 2];
	uint32_t buffer_call_count;
	uint32_t buffer_available[ORACLE_MAX_BUFFER_CALLS];
	uint32_t produce_count;
	uint32_t interrupt_count;
	uint32_t buffer_available_now;
	uint32_t stream_flags;
	uint32_t stream_present;
};

struct Oracle {
	struct mAVStream stream;
	struct GBA gba;
	struct mCoreSync sync;

	int32_t relativeCycles;
	int32_t nextEvent;

	uint32_t rateCount;
	uint32_t rates[ORACLE_MAX_RATES];
	uint32_t frameCount;
	int16_t frameCalls[ORACLE_MAX_FRAME_CALLS * 2];
	uint32_t bufferCount;
	uint32_t bufferAvailable[ORACLE_MAX_BUFFER_CALLS];
	uint32_t produceCount;
	uint32_t interruptCount;
	uint32_t dmaRecalcCount;
	uint32_t dmaUpdateCount;
	uint32_t streamFlags;
};

#define ORACLE_FROM(member, ptr) ((struct Oracle*) ((char*) (ptr) - offsetof(struct Oracle, member)))

/* ------------------------------------------------------------------------- */
/* Logging stubs. Keep exactly one category symbol for audio.c.              */

int mLogGenerateCategory(const char* name, const char* id) {
	UNUSED(name);
	UNUSED(id);
	return 0;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	UNUSED(category);
	UNUSED(level);
	UNUSED(format);
}

/* ------------------------------------------------------------------------- */
/* Sync stubs. The audio thread never actually blocks here.                  */

bool mCoreSyncProduceAudio(struct mCoreSync* sync, const struct mAudioBuffer* buffer) {
	UNUSED(buffer);
	struct Oracle* oracle = ORACLE_FROM(sync, sync);
	++oracle->produceCount;
	return true;
}

void mCoreSyncLockAudio(struct mCoreSync* sync) {
	UNUSED(sync);
}

void mCoreSyncUnlockAudio(struct mCoreSync* sync) {
	UNUSED(sync);
}

void mCoreSyncConsumeAudio(struct mCoreSync* sync) {
	UNUSED(sync);
}

/* ------------------------------------------------------------------------- */
/* Interrupt and IO write seams.                                             */

void GBAInterrupt(struct GBA* gba) {
	struct Oracle* oracle = ORACLE_FROM(gba, gba);
	++oracle->interruptCount;
}

void GBAIOWrite(struct GBA* gba, uint32_t address, uint16_t value) {
	gba->memory.io[address >> 1] = value;
}

void GBADMARecalculateCycles(struct GBA* gba) {
	++ORACLE_FROM(gba, gba)->dmaRecalcCount;
}

void GBADMAUpdate(struct GBA* gba) {
	++ORACLE_FROM(gba, gba)->dmaUpdateCount;
}

/* ------------------------------------------------------------------------- */
/* Stream callbacks.                                                         */

static void oracleRateChanged(struct mAVStream* stream, unsigned rate) {
	struct Oracle* oracle = (struct Oracle*) stream;
	if (!(oracle->streamFlags & 0x2)) {
		return;
	}
	if (oracle->rateCount < ORACLE_MAX_RATES) {
		oracle->rates[oracle->rateCount] = rate;
	}
	++oracle->rateCount;
}

static void oraclePostAudioFrame(struct mAVStream* stream, int16_t left, int16_t right) {
	struct Oracle* oracle = (struct Oracle*) stream;
	if (!(oracle->streamFlags & 0x4)) {
		return;
	}
	if (oracle->frameCount < ORACLE_MAX_FRAME_CALLS) {
		oracle->frameCalls[oracle->frameCount * 2] = left;
		oracle->frameCalls[oracle->frameCount * 2 + 1] = right;
	}
	++oracle->frameCount;
}

static void oraclePostAudioBuffer(struct mAVStream* stream, struct mAudioBuffer* buffer) {
	struct Oracle* oracle = (struct Oracle*) stream;
	if (!(oracle->streamFlags & 0x8)) {
		return;
	}
	if (oracle->bufferCount < ORACLE_MAX_BUFFER_CALLS) {
		oracle->bufferAvailable[oracle->bufferCount] = (uint32_t) mAudioBufferAvailable(buffer);
	}
	++oracle->bufferCount;
}

/* ------------------------------------------------------------------------- */
/* Lifecycle.                                                                */

void* oracle_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		abort();
	}
	oracle->streamFlags = 0xE;
	oracle->stream.audioRateChanged = oracleRateChanged;
	oracle->stream.postAudioFrame = oraclePostAudioFrame;
	oracle->stream.postAudioBuffer = oraclePostAudioBuffer;

	oracle->gba.audio.p = &oracle->gba;
	oracle->gba.sync = &oracle->sync;
	oracle->gba.stream = &oracle->stream;
	oracle->gba.timing.relativeCycles = &oracle->relativeCycles;
	oracle->gba.timing.nextEvent = &oracle->nextEvent;
	mTimingInit(&oracle->gba.timing, &oracle->relativeCycles, &oracle->nextEvent);

	GBAAudioInit(&oracle->gba.audio, GBA_AUDIO_SAMPLES);
	GBAAudioReset(&oracle->gba.audio);
	return oracle;
}

void oracle_free(void* handle) {
	struct Oracle* oracle = handle;
	if (!oracle) {
		return;
	}
	GBAAudioDeinit(&oracle->gba.audio);
	free(oracle);
}

void oracle_reset(void* handle) {
	struct Oracle* oracle = handle;
	GBAAudioReset(&oracle->gba.audio);
}

void oracle_timing_clear(void* handle) {
	struct Oracle* oracle = handle;
	mTimingClear(&oracle->gba.timing);
	oracle->relativeCycles = 0;
}

void oracle_clear_records(void* handle) {
	struct Oracle* oracle = handle;
	oracle->rateCount = 0;
	oracle->frameCount = 0;
	oracle->bufferCount = 0;
	oracle->produceCount = 0;
	oracle->interruptCount = 0;
	oracle->dmaRecalcCount = 0;
	oracle->dmaUpdateCount = 0;
}

void oracle_set_force_disable(void* handle, int a, int b) {
	struct Oracle* oracle = handle;
	oracle->gba.audio.forceDisableChA = a;
	oracle->gba.audio.forceDisableChB = b;
}

void oracle_set_stream(void* handle, int present, int rate, int frame, int buffer) {
	struct Oracle* oracle = handle;
	oracle->streamFlags = (rate ? 0x2 : 0) | (frame ? 0x4 : 0) | (buffer ? 0x8 : 0);
	oracle->gba.stream = present ? &oracle->stream : NULL;
}

/* ------------------------------------------------------------------------- */
/* Driving the audio unit.                                                   */

void oracle_advance(void* handle, int32_t cycles) {
	struct Oracle* oracle = handle;
	struct mTiming* timing = &oracle->gba.timing;
	int32_t target = (int32_t) timing->masterCycles + cycles;
	for (;;) {
		int32_t now = (int32_t) timing->masterCycles;
		if (now >= target) {
			break;
		}
		int32_t remaining = target - now;
		int32_t next = mTimingNextEvent(timing);
		int32_t step;
		if (timing->root && next <= 0) {
			step = 0;
		} else if (!timing->root || next > remaining) {
			step = remaining;
		} else {
			step = next;
		}
		mTimingTick(timing, step);
	}
}

void oracle_write_reg(void* handle, uint16_t address, uint16_t value) {
	struct Oracle* oracle = handle;
	struct GBAAudio* audio = &oracle->gba.audio;
	switch (address) {
	case GBA_REG_SOUND1CNT_LO:
		GBAAudioWriteSOUND1CNT_LO(audio, value);
		break;
	case GBA_REG_SOUND1CNT_HI:
		GBAAudioWriteSOUND1CNT_HI(audio, value);
		break;
	case GBA_REG_SOUND1CNT_X:
		GBAAudioWriteSOUND1CNT_X(audio, value);
		break;
	case GBA_REG_SOUND2CNT_LO:
		GBAAudioWriteSOUND2CNT_LO(audio, value);
		break;
	case GBA_REG_SOUND2CNT_HI:
		GBAAudioWriteSOUND2CNT_HI(audio, value);
		break;
	case GBA_REG_SOUND3CNT_LO:
		GBAAudioWriteSOUND3CNT_LO(audio, value);
		break;
	case GBA_REG_SOUND3CNT_HI:
		GBAAudioWriteSOUND3CNT_HI(audio, value);
		break;
	case GBA_REG_SOUND3CNT_X:
		GBAAudioWriteSOUND3CNT_X(audio, value);
		break;
	case GBA_REG_SOUND4CNT_LO:
		GBAAudioWriteSOUND4CNT_LO(audio, value);
		break;
	case GBA_REG_SOUND4CNT_HI:
		GBAAudioWriteSOUND4CNT_HI(audio, value);
		break;
	case GBA_REG_SOUNDCNT_LO:
		GBAAudioWriteSOUNDCNT_LO(audio, value);
		break;
	case GBA_REG_SOUNDCNT_HI:
		GBAAudioWriteSOUNDCNT_HI(audio, value);
		break;
	case GBA_REG_SOUNDCNT_X:
		GBAAudioWriteSOUNDCNT_X(audio, value);
		break;
	case GBA_REG_SOUNDBIAS:
		GBAAudioWriteSOUNDBIAS(audio, value);
		break;
	default:
		break;
	}
}

void oracle_write_wave(void* handle, int address, uint32_t value) {
	struct Oracle* oracle = handle;
	GBAAudioWriteWaveRAM(&oracle->gba.audio, address, value);
}

uint32_t oracle_read_wave(void* handle, int address) {
	struct Oracle* oracle = handle;
	return GBAAudioReadWaveRAM(&oracle->gba.audio, address);
}

uint32_t oracle_write_fifo(void* handle, uint16_t address, uint32_t value) {
	struct Oracle* oracle = handle;
	return GBAAudioWriteFIFO(&oracle->gba.audio, address, value);
}

void oracle_sample_fifo(void* handle, int fifoId, int32_t cycles) {
	struct Oracle* oracle = handle;
	GBAAudioSampleFIFO(&oracle->gba.audio, fifoId, cycles);
}

void oracle_sample(void* handle, int32_t timestamp) {
	struct Oracle* oracle = handle;
	GBAAudioSample(&oracle->gba.audio, timestamp);
}

void oracle_write_io(void* handle, uint16_t address, uint16_t value) {
	struct Oracle* oracle = handle;
	oracle->gba.memory.io[address >> 1] = value;
}

uint16_t oracle_read_io(void* handle, uint16_t address) {
	struct Oracle* oracle = handle;
	return oracle->gba.memory.io[address >> 1];
}

void oracle_dma_config(void* handle, int channel, uint16_t reg, uint32_t dest,
                       int32_t sourceOffset, int32_t destOffset, uint32_t when,
                       int32_t nextCount) {
	struct Oracle* oracle = handle;
	if (channel < 0 || channel >= 4) {
		return;
	}
	struct GBADMA* dma = &oracle->gba.memory.dma[channel];
	dma->reg = reg;
	dma->dest = dest;
	dma->sourceOffset = sourceOffset;
	dma->destOffset = destOffset;
	dma->when = when;
	dma->nextCount = nextCount;
}

int32_t oracle_current_time(void* handle) {
	struct Oracle* oracle = handle;
	return mTimingCurrentTime(&oracle->gba.timing);
}

size_t oracle_dump_buffer(void* handle, int16_t* out, size_t maxFrames) {
	struct Oracle* oracle = handle;
	return mAudioBufferDump(&oracle->gba.audio.psg.buffer, out, maxFrames, 0);
}

/* ------------------------------------------------------------------------- */
/* State snapshot.                                                           */

static void snapshotEnvelope(struct OracleAudioState* out, int channel, const struct GBAudioEnvelope* e) {
	int32_t* base;
	if (channel == 1) {
		base = &out->ch1_env_length;
	} else if (channel == 2) {
		base = &out->ch2_env_length;
	} else {
		base = &out->ch4_env_length;
	}
	base[0] = e->length;
	base[1] = e->duty;
	base[2] = e->stepTime;
	base[3] = e->initialVolume;
	base[4] = e->currentVolume;
	base[5] = e->direction;
	base[6] = e->dead;
	base[7] = e->nextStep;
}

static void snapshotSquare(struct OracleAudioState* out, int channel, const struct GBAudioSquareChannel* ch) {
	int32_t* sweep = channel == 1 ? &out->ch1_sweep_shift : &out->ch2_sweep_shift;
	sweep[0] = ch->sweep.shift;
	sweep[1] = ch->sweep.time;
	sweep[2] = ch->sweep.step;
	sweep[3] = ch->sweep.direction;
	sweep[4] = ch->sweep.enable;
	sweep[5] = ch->sweep.occurred;
	sweep[6] = ch->sweep.realFrequency;
	snapshotEnvelope(out, channel, &ch->envelope);
	int32_t* control = channel == 1 ? &out->ch1_frequency : &out->ch2_frequency;
	control[0] = ch->control.frequency;
	control[1] = ch->control.length;
	control[2] = ch->control.stop;
	int32_t* tail = channel == 1 ? &out->ch1_last_update : &out->ch2_last_update;
	tail[0] = ch->lastUpdate;
	tail[1] = ch->index;
	tail[2] = ch->sample;
}

void oracle_get_state(void* handle, struct OracleAudioState* out) {
	struct Oracle* oracle = handle;
	struct GBAAudio* audio = &oracle->gba.audio;
	struct GBAudio* psg = &audio->psg;
	memset(out, 0, sizeof(*out));

	snapshotSquare(out, 1, &psg->ch1);
	snapshotSquare(out, 2, &psg->ch2);

	out->ch3_size = psg->ch3.size;
	out->ch3_bank = psg->ch3.bank;
	out->ch3_enable = psg->ch3.enable;
	out->ch3_sample = psg->ch3.sample;
	out->ch3_length = psg->ch3.length;
	out->ch3_volume = psg->ch3.volume;
	out->ch3_rate = psg->ch3.rate;
	out->ch3_stop = psg->ch3.stop;
	out->ch3_window = psg->ch3.window;
	out->ch3_readable = psg->ch3.readable;
	out->ch3_next_update = psg->ch3.nextUpdate;
	memcpy(out->ch3_wavedata, psg->ch3.wavedata32, sizeof(out->ch3_wavedata));

	snapshotEnvelope(out, 4, &psg->ch4.envelope);
	out->ch4_ratio = psg->ch4.ratio;
	out->ch4_frequency = psg->ch4.frequency;
	out->ch4_power = psg->ch4.power;
	out->ch4_stop = psg->ch4.stop;
	out->ch4_length = psg->ch4.length;
	out->ch4_lfsr = psg->ch4.lfsr;
	out->ch4_n_samples = psg->ch4.nSamples;
	out->ch4_samples = psg->ch4.samples;
	out->ch4_last_event = psg->ch4.lastEvent;
	out->ch4_sample = psg->ch4.sample;

	out->frame = psg->frame;
	out->skip_frame = psg->skipFrame;
	out->psg_sample_interval = psg->sampleInterval;
	out->psg_enable = psg->enable;
	out->playing[0] = psg->playingCh1;
	out->playing[1] = psg->playingCh2;
	out->playing[2] = psg->playingCh3;
	out->playing[3] = psg->playingCh4;
	out->volume_right = psg->volumeRight;
	out->volume_left = psg->volumeLeft;
	out->ch_right[0] = psg->ch1Right;
	out->ch_right[1] = psg->ch2Right;
	out->ch_right[2] = psg->ch3Right;
	out->ch_right[3] = psg->ch4Right;
	out->ch_left[0] = psg->ch1Left;
	out->ch_left[1] = psg->ch2Left;
	out->ch_left[2] = psg->ch3Left;
	out->ch_left[3] = psg->ch4Left;
	out->psg_last_sample = psg->lastSample;
	out->psg_sample_index = psg->sampleIndex;
	out->psg_cap_left = psg->capLeft;
	out->psg_cap_right = psg->capRight;
	int i;
	for (i = 0; i < GB_MAX_SAMPLES; ++i) {
		out->psg_current_samples[i * 2] = psg->currentSamples[i].left;
		out->psg_current_samples[i * 2 + 1] = psg->currentSamples[i].right;
	}

	out->volume = audio->volume;
	out->volume_ch_a = audio->volumeChA;
	out->volume_ch_b = audio->volumeChB;
	out->ch_a_right = audio->chARight;
	out->ch_a_left = audio->chALeft;
	out->ch_a_timer = audio->chATimer;
	out->ch_b_right = audio->chBRight;
	out->ch_b_left = audio->chBLeft;
	out->ch_b_timer = audio->chBTimer;
	out->enable = audio->enable;
	out->samples = (int32_t) audio->samples;
	out->soundbias = audio->soundbias;
	out->sample_interval = audio->sampleInterval;
	out->last_sample = audio->lastSample;
	out->sample_index = audio->sampleIndex;
	for (i = 0; i < GBA_MAX_SAMPLES; ++i) {
		out->current_samples[i * 2] = audio->currentSamples[i].left;
		out->current_samples[i * 2 + 1] = audio->currentSamples[i].right;
	}
	out->force_disable_ch_a = audio->forceDisableChA;
	out->force_disable_ch_b = audio->forceDisableChB;
	out->master_volume = audio->masterVolume;

	const struct GBAAudioFIFO* channels[2] = {&audio->chA, &audio->chB};
	for (i = 0; i < 2; ++i) {
		const struct GBAAudioFIFO* ch = channels[i];
		memcpy(out->fifo[i], ch->fifo, sizeof(out->fifo[i]));
		out->fifo_write[i] = ch->fifoWrite;
		out->fifo_read[i] = ch->fifoRead;
		out->internal_sample[i] = ch->internalSample;
		out->internal_remaining[i] = ch->internalRemaining;
		out->dma_source[i] = ch->dmaSource;
		memcpy(out->fifo_samples[i], ch->samples, sizeof(out->fifo_samples[i]));
	}

	out->frame_when = psg->frameEvent.when;
	out->sample_when = audio->sampleEvent.when;
	out->frame_priority = (int32_t) psg->frameEvent.priority;
	out->sample_priority = (int32_t) audio->sampleEvent.priority;
	out->frame_scheduled = mTimingIsScheduled(&oracle->gba.timing, &psg->frameEvent);
	out->sample_scheduled = mTimingIsScheduled(&oracle->gba.timing, &audio->sampleEvent);
	out->time = mTimingCurrentTime(&oracle->gba.timing);
	memcpy(out->io, oracle->gba.memory.io, sizeof(out->io));

	for (i = 0; i < 4; ++i) {
		const struct GBADMA* dma = &oracle->gba.memory.dma[i];
		out->dma_reg[i] = dma->reg;
		out->dma_dest[i] = dma->dest;
		out->dma_when[i] = dma->when;
		out->dma_next_count[i] = dma->nextCount;
		out->dma_source_offset[i] = dma->sourceOffset;
		out->dma_dest_offset[i] = dma->destOffset;
	}
	out->dma_recalc_count = oracle->dmaRecalcCount;
	out->dma_update_count = oracle->dmaUpdateCount;

	out->rate_count = oracle->rateCount;
	memcpy(out->rates, oracle->rates, sizeof(out->rates));
	out->frame_call_count = oracle->frameCount;
	if (oracle->frameCount <= ORACLE_MAX_FRAME_CALLS) {
		memcpy(out->frame_calls, oracle->frameCalls, sizeof(oracle->frameCalls));
	} else {
		memcpy(out->frame_calls, oracle->frameCalls, sizeof(oracle->frameCalls));
	}
	out->buffer_call_count = oracle->bufferCount;
	if (oracle->bufferCount <= ORACLE_MAX_BUFFER_CALLS) {
		memcpy(out->buffer_available, oracle->bufferAvailable, sizeof(oracle->bufferAvailable));
	} else {
		memcpy(out->buffer_available, oracle->bufferAvailable, sizeof(oracle->bufferAvailable));
	}
	out->produce_count = oracle->produceCount;
	out->interrupt_count = oracle->interruptCount;
	out->buffer_available_now = (uint32_t) mAudioBufferAvailable(&psg->buffer);
	out->stream_flags = oracle->streamFlags;
	out->stream_present = oracle->gba.stream != NULL;
}
