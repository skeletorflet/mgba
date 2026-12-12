/* Differential-test oracle for the GBA cartridge hardware port.
 *
 * `src/gba/cart/{gpio,matrix,unlicensed,vfame}.c` are compiled unmodified. This file supplies
 * the machine they reach into: a heap `struct GBA` whose ROM buffer and VFile are controllable,
 * a deterministic clock (the RTC source is a settable Unix time and `localtime_r` is UTC), the
 * timing scheduler the multicart settling event uses, and the log functions. Every wrapper
 * exposes the C state a differential test compares against the Rust port.
 */

#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/timing.h>
#include <mgba/gba/interface.h>
#include <mgba/internal/gba/cart/gpio.h>
#include <mgba/internal/gba/cart/matrix.h>
#include <mgba/internal/gba/cart/unlicensed.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/memory.h>
#include <mgba/internal/gba/savedata.h>
#include <mgba/internal/gba/serialize.h>
#include <mgba-util/common.h>
#include <mgba-util/formatting.h>
#include <mgba-util/vfs.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(_MSC_VER)
#define ORACLE_TLS __declspec(thread)
#else
#define ORACLE_TLS _Thread_local
#endif

/* ------------------------------------------------------------------------- */
/* Logging: none of the ported units has an observable log side effect.       */

int _mLOG_CAT_GBA_MEM;
int _mLOG_CAT_GBA_STATE;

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
/* A deterministic local calendar: UTC, so the Rust default matches.          */

struct tm* localtime_r(const time_t* t, struct tm* out) {
#if defined(_MSC_VER)
	if (gmtime_s(out, t) != 0) {
		return NULL;
	}
#else
	struct tm* tmp = gmtime(t);
	if (!tmp) {
		return NULL;
	}
	*out = *tmp;
#endif
	return out;
}

/* ------------------------------------------------------------------------- */
/* Timing: one event is either armed or not, like the savedata oracle.        */

static ORACLE_TLS int32_t g_relativeCycles;
static ORACLE_TLS int32_t g_nextEvent;

void mTimingSchedule(struct mTiming* timing, struct mTimingEvent* event, int32_t when) {
	int32_t nextEvent = when + *timing->relativeCycles;
	event->when = nextEvent + timing->masterCycles;
	event->next = (struct mTimingEvent*) 1;
}

void mTimingDeschedule(struct mTiming* timing, struct mTimingEvent* event) {
	UNUSED(timing);
	event->next = NULL;
}

bool mTimingIsScheduled(const struct mTiming* timing, const struct mTimingEvent* event) {
	UNUSED(timing);
	return event->next != NULL;
}

int32_t mTimingCurrentTime(const struct mTiming* timing) {
	return (int32_t) (timing->masterCycles + (uint32_t) *timing->relativeCycles);
}

/* ------------------------------------------------------------------------- */
/* The two GBA units the ported files call into but that are linked elsewhere. */

void GBASavedataInitSRAM(struct GBASavedata* savedata) {
	savedata->type = GBA_SAVEDATA_SRAM;
}

void GBASIOSetDriver(struct GBASIO* sio, struct GBASIODriver* driver) {
	UNUSED(sio);
	UNUSED(driver);
}

/* ------------------------------------------------------------------------- */
/* An in-memory VFile for the ROM file (`gba->romVf`).                        */

struct OracleVFile {
	struct VFile d;
	uint8_t* data;
	size_t size;
	off_t position;
};

static bool _vfClose(struct VFile* vf) {
	UNUSED(vf);
	return true;
}

static off_t _vfSeek(struct VFile* vf, off_t offset, int whence) {
	struct OracleVFile* file = (struct OracleVFile*) vf;
	off_t base = 0;
	switch (whence) {
	case SEEK_SET:
		base = 0;
		break;
	case SEEK_CUR:
		base = file->position;
		break;
	case SEEK_END:
		base = (off_t) file->size;
		break;
	default:
		return -1;
	}
	off_t position = base + offset;
	if (position < 0 || (size_t) position > file->size) {
		return -1;
	}
	file->position = position;
	return position;
}

static ssize_t _vfRead(struct VFile* vf, void* buffer, size_t size) {
	struct OracleVFile* file = (struct OracleVFile*) vf;
	size_t available = file->size - (size_t) file->position;
	if (size > available) {
		size = available;
	}
	memcpy(buffer, file->data + file->position, size);
	file->position += (off_t) size;
	return (ssize_t) size;
}

static ssize_t _vfWrite(struct VFile* vf, const void* buffer, size_t size) {
	struct OracleVFile* file = (struct OracleVFile*) vf;
	size_t position = (size_t) file->position;
	if (position + size > file->size) {
		size = file->size - position;
	}
	memcpy(file->data + position, buffer, size);
	file->position += (off_t) size;
	return (ssize_t) size;
}

static void* _vfMap(struct VFile* vf, size_t size, int flags) {
	UNUSED(size);
	UNUSED(flags);
	return ((struct OracleVFile*) vf)->data;
}

static void _vfUnmap(struct VFile* vf, void* memory, size_t size) {
	UNUSED(vf);
	UNUSED(memory);
	UNUSED(size);
}

static ssize_t _vfSize(struct VFile* vf) {
	return (ssize_t) ((struct OracleVFile*) vf)->size;
}

/* ------------------------------------------------------------------------- */
/* Deterministic peripheral sources.                                          */

struct OracleRtc {
	struct mRTCSource d;
	time_t time;
	int samples;
};

static void _rtcSample(struct mRTCSource* source) {
	((struct OracleRtc*) source)->samples++;
}

static time_t _rtcUnixTime(struct mRTCSource* source) {
	return ((struct OracleRtc*) source)->time;
}

struct OracleRotation {
	struct mRotationSource d;
	int32_t gyroZ;
	int32_t tiltX;
	int32_t tiltY;
	int attached;
	int gyroSamples;
	int tiltSamples;
};

static void _rotationSample(struct mRotationSource* source) {
	UNUSED(source);
}

static int32_t _readGyroZ(struct mRotationSource* source) {
	struct OracleRotation* rotation = (struct OracleRotation*) source;
	rotation->gyroSamples++;
	return rotation->gyroZ;
}

static int32_t _readTiltX(struct mRotationSource* source) {
	struct OracleRotation* rotation = (struct OracleRotation*) source;
	rotation->tiltSamples++;
	return rotation->tiltX;
}

static int32_t _readTiltY(struct mRotationSource* source) {
	return ((struct OracleRotation*) source)->tiltY;
}

struct OracleRumble {
	struct mRumble d;
	int calls;
	int enable;
	uint32_t sinceLast;
};

static void _setRumble(struct mRumble* rumble, bool enable, uint32_t sinceLast) {
	struct OracleRumble* sink = (struct OracleRumble*) rumble;
	sink->calls++;
	sink->enable = enable;
	sink->sinceLast = sinceLast;
}

struct OracleLuminance {
	struct GBALuminanceSource d;
	uint8_t value;
	int samples;
	int attached;
};

static void _luminanceSample(struct GBALuminanceSource* source) {
	((struct OracleLuminance*) source)->samples++;
}

static uint8_t _readLuminance(struct GBALuminanceSource* source) {
	return ((struct OracleLuminance*) source)->value;
}

/* ------------------------------------------------------------------------- */
/* The fake machine.                                                          */

struct OracleGba {
	struct GBA* gba;
	uint8_t* rom;
	struct OracleRtc rtc;
	struct OracleRotation rotation;
	struct OracleRumble rumble;
	struct OracleLuminance luminance;
	struct OracleVFile* file;
};

static struct OracleVFile* _newFile(size_t size) {
	struct OracleVFile* file = calloc(1, sizeof(*file));
	file->data = calloc(1, size ? size : 1);
	file->size = size;
	file->d.close = _vfClose;
	file->d.seek = _vfSeek;
	file->d.read = _vfRead;
	file->d.write = _vfWrite;
	file->d.map = _vfMap;
	file->d.unmap = _vfUnmap;
	file->d.size = _vfSize;
	return file;
}

static void _freeFile(struct OracleVFile* file) {
	if (!file) {
		return;
	}
	free(file->data);
	free(file);
}

struct OracleGba* oracle_gba_new(size_t romAlloc, size_t romSize, size_t fileSize) {
	struct OracleGba* oracle = calloc(1, sizeof(*oracle));
	struct GBA* gba = calloc(1, sizeof(*gba));
	oracle->gba = gba;
	if (romAlloc < 0x1000) {
		romAlloc = 0x1000;
	}
	gba->memory.rom = calloc(1, romAlloc);
	oracle->rom = (uint8_t*) gba->memory.rom;
	gba->memory.romSize = romSize;
	gba->memory.romMask = 0x1FFFFFF;
	gba->memory.hw.p = gba;
	gba->memory.savedata.data = calloc(1, GBA_SIZE_SRAM);
	gba->timing.relativeCycles = &g_relativeCycles;
	gba->timing.nextEvent = &g_nextEvent;
	gba->timing.masterCycles = 0;
	gba->timing.globalCycles = 0;

	oracle->rtc.d.sample = _rtcSample;
	oracle->rtc.d.unixTime = _rtcUnixTime;
	gba->rtcSource = &oracle->rtc.d;

	oracle->rotation.d.sample = _rotationSample;
	gba->rotationSource = &oracle->rotation.d;

	oracle->rumble.d.setRumble = _setRumble;
	gba->rumble = &oracle->rumble.d;

	oracle->luminance.d.sample = _luminanceSample;
	gba->luminanceSource = &oracle->luminance.d;

	if (fileSize) {
		oracle->file = _newFile(fileSize);
		gba->romVf = &oracle->file->d;
		gba->pristineRomSize = fileSize;
	}

	GBAHardwareInit(&gba->memory.hw, (uint16_t*) gba->memory.rom + (GPIO_REG_DATA >> 1));
	return oracle;
}

void oracle_gba_free(struct OracleGba* oracle) {
	if (!oracle) {
		return;
	}
	_freeFile(oracle->file);
	free(oracle->gba->memory.savedata.data);
	free(oracle->rom);
	free(oracle->gba);
	free(oracle);
}

struct GBA* oracle_gba(struct OracleGba* oracle) {
	return oracle->gba;
}

/* ------------------------------------------------------------------------- */
/* Machine knobs.                                                             */

void oracle_set_time(struct OracleGba* oracle, int64_t time) {
	oracle->rtc.time = (time_t) time;
	oracle->rtc.samples = 0;
}

int oracle_rtc_samples(struct OracleGba* oracle) {
	return oracle->rtc.samples;
}

void oracle_set_vba_bug(struct OracleGba* oracle, int enabled) {
	oracle->gba->vbaBugCompat = enabled != 0;
}

void oracle_set_timing(struct OracleGba* oracle, uint32_t masterCycles) {
	oracle->gba->timing.masterCycles = masterCycles;
}

uint32_t oracle_timing(struct OracleGba* oracle) {
	return oracle->gba->timing.masterCycles;
}

void oracle_rom_write(struct OracleGba* oracle, uint32_t offset, const uint8_t* data,
                      size_t size) {
	memcpy((uint8_t*) oracle->gba->memory.rom + offset, data, size);
}

void oracle_rom_fill(struct OracleGba* oracle, uint32_t offset, size_t size, uint8_t value) {
	memset((uint8_t*) oracle->gba->memory.rom + offset, value, size);
}

void oracle_rom_read(struct OracleGba* oracle, uint32_t offset, uint8_t* data, size_t size) {
	memcpy(data, (const uint8_t*) oracle->gba->memory.rom + offset, size);
}

uint32_t oracle_rom_size(struct OracleGba* oracle) {
	return oracle->gba->memory.romSize;
}

void oracle_set_rom_size(struct OracleGba* oracle, uint32_t size) {
	oracle->gba->memory.romSize = size;
}

void oracle_vf_write(struct OracleGba* oracle, uint32_t offset, const uint8_t* data,
                     size_t size) {
	memcpy(oracle->file->data + offset, data, size);
}

void oracle_vf_fill(struct OracleGba* oracle, uint32_t offset, size_t size, uint8_t value) {
	memset(oracle->file->data + offset, value, size);
}

size_t oracle_vf_size(struct OracleGba* oracle) {
	return oracle->file ? oracle->file->size : 0;
}

void oracle_set_rom_crc32(struct OracleGba* oracle, uint32_t crc) {
	oracle->gba->romCrc32 = crc;
}

void oracle_set_pristine(struct OracleGba* oracle, int pristine) {
	oracle->gba->isPristine = pristine != 0;
}

/* ------------------------------------------------------------------------- */
/* Hardware.                                                                  */

void oracle_hw_init(struct OracleGba* oracle, uint32_t devices) {
	GBAHardwareInit(&oracle->gba->memory.hw,
	                (uint16_t*) oracle->gba->memory.rom + (GPIO_REG_DATA >> 1));
	oracle->gba->memory.hw.devices |= devices;
}

void oracle_hw_clear(struct OracleGba* oracle) {
	GBAHardwareClear(&oracle->gba->memory.hw);
}

void oracle_hw_reset(struct OracleGba* oracle) {
	GBAHardwareReset(&oracle->gba->memory.hw);
}

void oracle_hw_init_rtc(struct OracleGba* oracle) {
	GBAHardwareInitRTC(&oracle->gba->memory.hw);
}

void oracle_hw_init_gyro(struct OracleGba* oracle) {
	GBAHardwareInitGyro(&oracle->gba->memory.hw);
}

void oracle_hw_init_rumble(struct OracleGba* oracle) {
	GBAHardwareInitRumble(&oracle->gba->memory.hw);
}

void oracle_hw_init_light(struct OracleGba* oracle) {
	GBAHardwareInitLight(&oracle->gba->memory.hw);
}

void oracle_hw_init_tilt(struct OracleGba* oracle) {
	GBAHardwareInitTilt(&oracle->gba->memory.hw);
}

void oracle_hw_gpio_write(struct OracleGba* oracle, uint32_t address, uint16_t value) {
	GBAHardwareGPIOWrite(&oracle->gba->memory.hw, address, value);
}

void oracle_hw_tilt_write(struct OracleGba* oracle, uint32_t address, uint8_t value) {
	GBAHardwareTiltWrite(&oracle->gba->memory.hw, address, value);
}

uint8_t oracle_hw_tilt_read(struct OracleGba* oracle, uint32_t address) {
	return GBAHardwareTiltRead(&oracle->gba->memory.hw, address);
}

uint32_t oracle_hw_devices(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.devices;
}

void oracle_hw_set_devices(struct OracleGba* oracle, uint32_t devices) {
	oracle->gba->memory.hw.devices = devices;
}

uint8_t oracle_hw_pin_state(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.pinState;
}

uint8_t oracle_hw_write_latch(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.writeLatch;
}

uint8_t oracle_hw_direction(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.direction;
}

uint8_t oracle_hw_read_write(struct OracleGba* oracle) {
	return (uint8_t) oracle->gba->memory.hw.readWrite;
}

uint32_t oracle_hw_rtc_command(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.rtc.command;
}

int32_t oracle_hw_rtc_bits(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.rtc.bits;
}

int32_t oracle_hw_rtc_bits_read(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.rtc.bitsRead;
}

int32_t oracle_hw_rtc_bytes_remaining(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.rtc.bytesRemaining;
}

int32_t oracle_hw_rtc_command_active(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.rtc.commandActive;
}

int32_t oracle_hw_rtc_sck_edge(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.rtc.sckEdge;
}

int32_t oracle_hw_rtc_sio_output(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.rtc.sioOutput;
}

uint8_t oracle_hw_rtc_control(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.rtc.control;
}

uint8_t oracle_hw_rtc_time(struct OracleGba* oracle, int index) {
	return oracle->gba->memory.hw.rtc.time[index];
}

int64_t oracle_hw_rtc_last_latch(struct OracleGba* oracle) {
	return (int64_t) oracle->gba->memory.hw.rtc.lastLatch;
}

int64_t oracle_hw_rtc_offset(struct OracleGba* oracle) {
	return (int64_t) oracle->gba->memory.hw.rtc.offset;
}

uint16_t oracle_hw_gyro_sample(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.gyroSample;
}

int32_t oracle_hw_gyro_edge(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.gyroEdge;
}

uint16_t oracle_hw_light_counter(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.lightCounter;
}

uint8_t oracle_hw_light_sample(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.lightSample;
}

int32_t oracle_hw_light_edge(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.lightEdge;
}

uint16_t oracle_hw_tilt_x(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.tiltX;
}

uint16_t oracle_hw_tilt_y(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.tiltY;
}

int32_t oracle_hw_tilt_state(struct OracleGba* oracle) {
	return oracle->gba->memory.hw.tiltState;
}

/* ------------------------------------------------------------------------- */
/* Peripheral sources.                                                        */

void oracle_attach_rotation(struct OracleGba* oracle, int gyro, int tilt) {
	oracle->rotation.attached = 1;
	oracle->rotation.d.readGyroZ = gyro ? _readGyroZ : NULL;
	oracle->rotation.d.readTiltX = tilt ? _readTiltX : NULL;
	oracle->rotation.d.readTiltY = tilt ? _readTiltY : NULL;
}

void oracle_set_rotation(struct OracleGba* oracle, int32_t gyroZ) {
	oracle->rotation.gyroZ = gyroZ;
}

void oracle_set_tilt(struct OracleGba* oracle, int32_t x, int32_t y) {
	oracle->rotation.tiltX = x;
	oracle->rotation.tiltY = y;
}

int oracle_rotation_gyro_samples(struct OracleGba* oracle) {
	return oracle->rotation.gyroSamples;
}

int oracle_rotation_tilt_samples(struct OracleGba* oracle) {
	return oracle->rotation.tiltSamples;
}

void oracle_attach_luminance(struct OracleGba* oracle, uint8_t value) {
	oracle->luminance.attached = 1;
	oracle->luminance.value = value;
	oracle->luminance.d.readLuminance = _readLuminance;
}

int oracle_luminance_samples(struct OracleGba* oracle) {
	return oracle->luminance.samples;
}

int oracle_rumble_calls(struct OracleGba* oracle) {
	return oracle->rumble.calls;
}

int oracle_rumble_enable(struct OracleGba* oracle) {
	return oracle->rumble.enable;
}

uint32_t oracle_rumble_since_last(struct OracleGba* oracle) {
	return oracle->rumble.sinceLast;
}

int32_t oracle_last_rumble(struct OracleGba* oracle) {
	return oracle->gba->lastRumble;
}

/* ------------------------------------------------------------------------- */
/* Hardware serialization.                                                    */

void oracle_hw_serialize(struct OracleGba* oracle, uint8_t* out) {
	struct GBASerializedState* state = calloc(1, sizeof(*state));
	GBAHardwareSerialize(&oracle->gba->memory.hw, state);
	memcpy(out, &state->hw, sizeof(state->hw));
	free(state);
}

void oracle_hw_serialize_sio(struct OracleGba* oracle, uint8_t* out, int32_t nextEvent) {
	struct GBASerializedState* state = calloc(1, sizeof(*state));
	oracle->gba->sio.gbp.inputsPosted = 2;
	oracle->gba->sio.gbp.txPosition = 5;
	oracle->gba->timing.masterCycles = 0x100;
	oracle->gba->sio.completeEvent.when = 0x180;
	GBAHardwareSerialize(&oracle->gba->memory.hw, state);
	oracle->gba->sio.gbp.inputsPosted = 0;
	oracle->gba->sio.gbp.txPosition = 0;
	oracle->gba->sio.completeEvent.when = 0;
	oracle->gba->timing.masterCycles = 0;
	memcpy(out, &state->hw, sizeof(state->hw));
	UNUSED(nextEvent);
	free(state);
}

void oracle_hw_deserialize(struct OracleGba* oracle, const uint8_t* in) {
	struct GBASerializedState* state = calloc(1, sizeof(*state));
	memcpy(&state->hw, in, sizeof(state->hw));
	GBAHardwareDeserialize(&oracle->gba->memory.hw, state);
	free(state);
}

/* ------------------------------------------------------------------------- */
/* Matrix.                                                                    */

void oracle_matrix_reset(struct OracleGba* oracle) {
	GBAMatrixReset(oracle->gba);
}

void oracle_matrix_write(struct OracleGba* oracle, uint32_t address, uint32_t value) {
	GBAMatrixWrite(oracle->gba, address, value);
}

void oracle_matrix_write16(struct OracleGba* oracle, uint32_t address, uint16_t value) {
	GBAMatrixWrite16(oracle->gba, address, value);
}

uint32_t oracle_matrix_cmd(struct OracleGba* oracle) {
	return oracle->gba->memory.matrix.cmd;
}

uint32_t oracle_matrix_paddr(struct OracleGba* oracle) {
	return oracle->gba->memory.matrix.paddr;
}

uint32_t oracle_matrix_vaddr(struct OracleGba* oracle) {
	return oracle->gba->memory.matrix.vaddr;
}

uint32_t oracle_matrix_size(struct OracleGba* oracle) {
	return oracle->gba->memory.matrix.size;
}

uint32_t oracle_matrix_mapping(struct OracleGba* oracle, int index) {
	return oracle->gba->memory.matrix.mappings[index];
}

void oracle_matrix_serialize(struct OracleGba* oracle, uint8_t* outMatrix, uint8_t* outCart) {
	struct GBASerializedState* state = calloc(1, sizeof(*state));
	GBAMatrixSerialize(oracle->gba, state);
	memcpy(outMatrix, &state->matrix, sizeof(state->matrix));
	memcpy(outCart, state->matrix2.mappings, sizeof(state->matrix2.mappings));
	free(state);
}

void oracle_matrix_deserialize(struct OracleGba* oracle, const uint8_t* inMatrix,
                               const uint8_t* inCart) {
	struct GBASerializedState* state = calloc(1, sizeof(*state));
	memcpy(&state->matrix, inMatrix, sizeof(state->matrix));
	memcpy(state->matrix2.mappings, inCart, sizeof(state->matrix2.mappings));
	GBAMatrixDeserialize(oracle->gba, state);
	free(state);
}

/* ------------------------------------------------------------------------- */
/* Unlicensed carts.                                                          */

void oracle_unl_init(struct OracleGba* oracle) {
	GBAUnlCartInit(oracle->gba);
}

int oracle_unl_detect(struct OracleGba* oracle) {
	GBAUnlCartDetect(oracle->gba);
	return (int) oracle->gba->memory.unl.type;
}

void oracle_unl_reset(struct OracleGba* oracle) {
	GBAUnlCartReset(oracle->gba);
}

void oracle_unl_unload(struct OracleGba* oracle) {
	GBAUnlCartUnload(oracle->gba);
}

void oracle_unl_write_sram(struct OracleGba* oracle, uint32_t address, uint8_t value) {
	GBAUnlCartWriteSRAM(oracle->gba, address, value);
}

void oracle_unl_write_rom(struct OracleGba* oracle, uint32_t address, uint16_t value) {
	GBAUnlCartWriteROM(oracle->gba, address, value);
}

void oracle_unl_settle(struct OracleGba* oracle) {
	if (oracle->gba->memory.unl.multi.settle.callback) {
		oracle->gba->memory.unl.multi.settle.callback(&oracle->gba->timing,
		                                              oracle->gba->memory.unl.multi.settle.context,
		                                              0);
	}
}

int32_t oracle_unl_type(struct OracleGba* oracle) {
	return (int32_t) oracle->gba->memory.unl.type;
}

uint32_t oracle_unl_rom_pointer_offset(struct OracleGba* oracle) {
	return (uint32_t) (oracle->gba->memory.rom - oracle->gba->memory.unl.multi.rom) * 4;
}

uint8_t oracle_unl_sram(struct OracleGba* oracle, uint32_t address) {
	return oracle->gba->memory.savedata.data[address & (GBA_SIZE_SRAM - 1)];
}

void oracle_unl_sram_fill(struct OracleGba* oracle, uint8_t value) {
	memset(oracle->gba->memory.savedata.data, value, GBA_SIZE_SRAM);
}

int oracle_unl_vfame_cart_type(struct OracleGba* oracle) {
	return (int) oracle->gba->memory.unl.vfame.cartType;
}

int32_t oracle_unl_vfame_sram_mode(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.vfame.sramMode;
}

int32_t oracle_unl_vfame_rom_mode(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.vfame.romMode;
}

int32_t oracle_unl_vfame_accepting(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.vfame.acceptingModeChange;
}

uint8_t oracle_unl_vfame_sequence(struct OracleGba* oracle, int index) {
	return (uint8_t) oracle->gba->memory.unl.vfame.writeSequence[index];
}

uint8_t oracle_unl_multi_bank(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.multi.bank;
}

uint8_t oracle_unl_multi_offset(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.multi.offset;
}

uint8_t oracle_unl_multi_size(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.multi.size;
}

int oracle_unl_multi_sram_active(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.multi.sramActive;
}

int oracle_unl_multi_locked(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.multi.locked;
}

uint8_t oracle_unl_multi_unk(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.multi.unk;
}

size_t oracle_unl_multi_full_size(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.multi.fullSize;
}

int oracle_unl_multi_scheduled(struct OracleGba* oracle) {
	return mTimingIsScheduled(&oracle->gba->timing,
	                          &oracle->gba->memory.unl.multi.settle);
}

int32_t oracle_unl_multi_when(struct OracleGba* oracle) {
	return oracle->gba->memory.unl.multi.settle.when;
}

void oracle_unl_serialize(struct OracleGba* oracle, uint8_t* outHw, uint8_t* outCart) {
	struct GBASerializedState* state = calloc(1, sizeof(*state));
	GBAUnlCartSerialize(oracle->gba, state);
	outHw[0] = (uint8_t) (state->hw.unlCartFlags & 0xFF);
	outHw[1] = (uint8_t) (state->hw.unlCartFlags >> 8);
	memcpy(outCart, &state->multicart, sizeof(state->multicart));
	free(state);
}

void oracle_unl_deserialize(struct OracleGba* oracle, const uint8_t* inHw, const uint8_t* inCart) {
	struct GBASerializedState* state = calloc(1, sizeof(*state));
	state->hw.unlCartFlags = (uint16_t) (inHw[0] | (inHw[1] << 8));
	memcpy(&state->multicart, inCart, sizeof(state->multicart));
	GBAUnlCartDeserialize(oracle->gba, state);
	free(state);
}

/* ------------------------------------------------------------------------- */
/* VFame helpers.                                                             */

int oracle_vfame_pattern(uint32_t address, int bits) {
	return (int) GBAVFameGetPatternValue(address, bits);
}

/* ------------------------------------------------------------------------- */
/* Calendar and the RTC save buffer.                                          */

void oracle_localtime(int64_t time, int* year, int* month, int* day, int* hour, int* minute,
                      int* second, int* weekday) {
	time_t value = (time_t) time;
	struct tm date;
	localtime_r(&value, &date);
	*year = date.tm_year;
	*month = date.tm_mon;
	*day = date.tm_mday;
	*hour = date.tm_hour;
	*minute = date.tm_min;
	*second = date.tm_sec;
	*weekday = date.tm_wday;
}
