/* Test oracle: links the original src/core/interface.c against synthetic RTC and rumble
 * peers. The synthetic core only provides the three clock counters the generic RTC source
 * queries; nothing here is part of the Rust API. */

#include <mgba/core/core.h>
#include <mgba/core/interface.h>
#include <mgba/core/serialize.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_PAYLOAD_MAX 64
#define ORACLE_LEVEL_MAX 4096

struct Oracle {
	/* Must stay first: the fake mCore callbacks cast back to this struct. */
	struct mCore core;
	struct mRTCGenericSource rtc;
	struct mRTCSource custom;

	uint32_t frames;
	int32_t cycles;
	int32_t frequency;

	int sampleCount;
	int64_t customTime;

	int32_t payloadSize;
	uint8_t payload[ORACLE_PAYLOAD_MAX];

	int customDeserializeResult;
	int deserializeCount;
	int32_t deserializedSize;
	uint8_t deserialized[ORACLE_PAYLOAD_MAX];
};

static const struct Oracle* _oracleFromCore(const struct mCore* core) {
	return (const struct Oracle*) core;
}

static struct Oracle* _oracleFromCustom(struct mRTCSource* source) {
	return containerof(source, struct Oracle, custom);
}

static uint32_t _frameCounter(const struct mCore* core) {
	return _oracleFromCore(core)->frames;
}

static int32_t _frameCycles(const struct mCore* core) {
	return _oracleFromCore(core)->cycles;
}

static int32_t _frequency(const struct mCore* core) {
	return _oracleFromCore(core)->frequency;
}

static void _customSample(struct mRTCSource* source) {
	++_oracleFromCustom(source)->sampleCount;
}

static int64_t _customUnixTime(struct mRTCSource* source) {
	return _oracleFromCustom(source)->customTime;
}

static void _freePayload(void* data) {
	free(data);
}

static void _customSerialize(struct mRTCSource* source, struct mStateExtdataItem* item) {
	struct Oracle* oracle = _oracleFromCustom(source);
	item->size = oracle->payloadSize;
	item->data = malloc((size_t) oracle->payloadSize + 1);
	memcpy(item->data, oracle->payload, (size_t) oracle->payloadSize);
	item->clean = _freePayload;
}

static bool _customDeserialize(struct mRTCSource* source, const struct mStateExtdataItem* item) {
	struct Oracle* oracle = _oracleFromCustom(source);
	++oracle->deserializeCount;
	oracle->deserializedSize = item->size;
	if (item->size > 0 && item->size <= ORACLE_PAYLOAD_MAX) {
		memcpy(oracle->deserialized, item->data, (size_t) item->size);
	}
	return oracle->customDeserializeResult != 0;
}

void* oracle_rtc_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->core.frameCounter = _frameCounter;
	oracle->core.frameCycles = _frameCycles;
	oracle->core.frequency = _frequency;
	oracle->cycles = 280896;
	oracle->frequency = 16777216;
	oracle->customDeserializeResult = 1;
	mRTCGenericSourceInit(&oracle->rtc, &oracle->core);
	return oracle;
}

void oracle_rtc_free(void* handle) {
	free(handle);
}

void oracle_rtc_set_clock(void* handle, uint32_t frames, int32_t cycles, int32_t frequency) {
	struct Oracle* oracle = handle;
	oracle->frames = frames;
	oracle->cycles = cycles;
	oracle->frequency = frequency;
}

void oracle_rtc_set_override(void* handle, int32_t raw) {
	struct Oracle* oracle = handle;
	oracle->rtc.override = (enum mRTCGenericType) raw;
}

void oracle_rtc_set_value(void* handle, int64_t value) {
	((struct Oracle*) handle)->rtc.value = value;
}

int32_t oracle_rtc_get_override(void* handle) {
	return (int32_t) ((struct Oracle*) handle)->rtc.override;
}

int64_t oracle_rtc_get_value(void* handle) {
	return ((struct Oracle*) handle)->rtc.value;
}

int64_t oracle_rtc_unix_time(void* handle) {
	struct Oracle* oracle = handle;
	return (int64_t) oracle->rtc.d.unixTime(&oracle->rtc.d);
}

void oracle_rtc_sample(void* handle) {
	struct Oracle* oracle = handle;
	if (oracle->rtc.d.sample) {
		oracle->rtc.d.sample(&oracle->rtc.d);
	}
}

int32_t oracle_rtc_serialize(void* handle, uint8_t* out, int32_t capacity) {
	struct Oracle* oracle = handle;
	struct mStateExtdataItem item = { 0, NULL, NULL };
	oracle->rtc.d.serialize(&oracle->rtc.d, &item);
	int32_t size = item.size;
	if (out && size > 0 && size <= capacity) {
		memcpy(out, item.data, (size_t) size);
	}
	if (item.clean) {
		item.clean(item.data);
	}
	return size;
}

int oracle_rtc_deserialize(void* handle, const uint8_t* data, int32_t size) {
	struct Oracle* oracle = handle;
	struct mStateExtdataItem item = { size, (void*) data, NULL };
	return oracle->rtc.d.deserialize(&oracle->rtc.d, &item) ? 1 : 0;
}

void oracle_custom_attach(void* handle, int attach) {
	struct Oracle* oracle = handle;
	oracle->rtc.custom = attach ? &oracle->custom : NULL;
}

void oracle_custom_set_sample(void* handle, int present) {
	struct Oracle* oracle = handle;
	oracle->custom.sample = present ? _customSample : NULL;
}

void oracle_custom_set_unix_time(void* handle, int present, int64_t value) {
	struct Oracle* oracle = handle;
	oracle->customTime = value;
	oracle->custom.unixTime = present ? _customUnixTime : NULL;
}

void oracle_custom_set_serialize(void* handle, int present, const uint8_t* payload, int32_t size) {
	struct Oracle* oracle = handle;
	if (present && size >= 0 && size <= ORACLE_PAYLOAD_MAX) {
		oracle->payloadSize = size;
		memcpy(oracle->payload, payload, (size_t) size);
		oracle->custom.serialize = _customSerialize;
	} else {
		oracle->custom.serialize = NULL;
	}
}

void oracle_custom_set_deserialize(void* handle, int present, int result) {
	struct Oracle* oracle = handle;
	oracle->customDeserializeResult = result;
	oracle->custom.deserialize = present ? _customDeserialize : NULL;
}

int32_t oracle_custom_sample_count(void* handle) {
	return ((struct Oracle*) handle)->sampleCount;
}

int32_t oracle_custom_deserialize_count(void* handle) {
	return ((struct Oracle*) handle)->deserializeCount;
}

int32_t oracle_custom_deserialized_size(void* handle) {
	return ((struct Oracle*) handle)->deserializedSize;
}

int32_t oracle_custom_deserialized(void* handle, uint8_t* out, int32_t capacity) {
	struct Oracle* oracle = handle;
	int32_t size = oracle->deserializedSize;
	if (out && size > 0 && size <= capacity) {
		memcpy(out, oracle->deserialized, (size_t) size);
	}
	return size;
}

struct OracleRumble {
	/* Must stay first: the float setRumble callback casts back to this struct. */
	struct mRumbleIntegrator integrator;
	int levelCount;
	uint32_t levels[ORACLE_LEVEL_MAX];
};

static void _oracleSetRumble(struct mRumbleIntegrator* integrator, float value) {
	struct OracleRumble* oracle = (struct OracleRumble*) integrator;
	if (oracle->levelCount < ORACLE_LEVEL_MAX) {
		memcpy(&oracle->levels[oracle->levelCount], &value, sizeof(value));
		++oracle->levelCount;
	}
}

void* oracle_rumble_new(void) {
	struct OracleRumble* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	mRumbleIntegratorInit(&oracle->integrator);
	oracle->integrator.setRumble = _oracleSetRumble;
	return oracle;
}

void oracle_rumble_free(void* handle) {
	free(handle);
}

void oracle_rumble_reset(void* handle, int enable) {
	struct OracleRumble* oracle = handle;
	oracle->integrator.d.reset(&oracle->integrator.d, enable != 0);
}

void oracle_rumble_set_rumble(void* handle, int enable, uint32_t sinceLast) {
	struct OracleRumble* oracle = handle;
	oracle->integrator.d.setRumble(&oracle->integrator.d, enable != 0, sinceLast);
}

void oracle_rumble_integrate(void* handle, uint32_t period) {
	struct OracleRumble* oracle = handle;
	oracle->integrator.d.integrate(&oracle->integrator.d, period);
}

void oracle_rumble_module_reset(void* handle) {
	struct OracleRumble* oracle = handle;
	mRumbleIntegratorReset(&oracle->integrator);
}

int oracle_rumble_state(void* handle) {
	return ((struct OracleRumble*) handle)->integrator.state ? 1 : 0;
}

uint32_t oracle_rumble_time_on(void* handle) {
	return ((struct OracleRumble*) handle)->integrator.timeOn;
}

uint32_t oracle_rumble_total_time(void* handle) {
	return ((struct OracleRumble*) handle)->integrator.totalTime;
}

int32_t oracle_rumble_level_count(void* handle) {
	return ((struct OracleRumble*) handle)->levelCount;
}

uint32_t oracle_rumble_level_bits(void* handle, int32_t index) {
	const struct OracleRumble* oracle = handle;
	uint32_t bits = 0;
	if (index >= 0 && index < oracle->levelCount) {
		memcpy(&bits, &oracle->levels[index], sizeof(bits));
	}
	return bits;
}
