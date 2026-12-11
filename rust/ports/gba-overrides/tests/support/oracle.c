/* Test oracle for the GBA override database port.
 *
 * The real `src/gba/overrides.c` and the configuration stack are compiled unmodified. This file
 * supplies the GBA core side effects `overrides.c` calls into and a small FFI surface that lets
 * the Rust differential tests drive the original and inspect every resulting field.
 *
 * The hardware/savedata functions below mirror the observable parts of `src/gba/cart/gpio.c` and
 * `src/gba/savedata.c` so that the oracle state is the same state the real core would end up in.
 */

#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/overrides.h>
#include <mgba/internal/gba/cart/ereader.h>
#include <mgba/internal/gba/cart/gpio.h>
#include <mgba-util/configuration.h>
#include <mgba-util/vfs.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct OracleOverride {
	uint8_t id[4];
	int32_t savetype;
	int32_t hardware;
	uint32_t idle_loop;
	int32_t vba_bug_compat;
};

struct OracleGba {
	struct GBA gba;
	uint8_t* rom;
	uint32_t rtc_reads;
	uint32_t ereader_inits;
};

struct OracleGbaInit {
	int32_t savedata_type;
	uint32_t devices;
	int32_t vba_bug_compat;
	int32_t idle_optimization;
	uint32_t idle_loop;

	int32_t hw_read_write;
	int32_t hw_write_latch;
	int32_t hw_pin_state;
	int32_t hw_direction;

	int32_t rtc_control;
	int32_t rtc_bytes_remaining;
	int32_t rtc_bits_read;
	int32_t rtc_bits;
	int32_t rtc_command_active;
	int32_t rtc_sck_edge;
	int32_t rtc_sio_output;
	uint32_t rtc_command;
	uint8_t rtc_time[7];
	int64_t rtc_last_latch;
	int64_t rtc_offset;

	uint16_t gyro_sample;
	int32_t gyro_edge;

	uint32_t light_counter;
	int32_t light_sample;
	int32_t light_edge;

	uint16_t tilt_x;
	uint16_t tilt_y;
	int32_t tilt_state;
};

struct OracleGbaState {
	int32_t savedata_type;
	int32_t vba_bug_compat;
	uint32_t devices;

	int32_t hw_read_write;
	int32_t hw_write_latch;
	int32_t hw_pin_state;
	int32_t hw_direction;

	int32_t rtc_control;
	int32_t rtc_bytes_remaining;
	int32_t rtc_bits_read;
	int32_t rtc_bits;
	int32_t rtc_command_active;
	int32_t rtc_sck_edge;
	int32_t rtc_sio_output;
	uint32_t rtc_command;
	uint8_t rtc_time[7];
	int64_t rtc_last_latch;
	int64_t rtc_offset;

	uint16_t gyro_sample;
	int32_t gyro_edge;

	uint32_t light_counter;
	int32_t light_sample;
	int32_t light_edge;

	uint16_t tilt_x;
	uint16_t tilt_y;
	int32_t tilt_state;

	uint32_t idle_loop;
	int32_t idle_optimization;
	uint32_t rtc_reads;
	uint32_t ereader_inits;
};

/* --- GBA core side effects (mirrors gpio.c / savedata.c / ereader.c) --- */

void GBAHardwareClear(struct GBACartridgeHardware* hw) {
	hw->devices = HW_NO_OVERRIDE | (hw->devices & HW_GB_PLAYER_DETECTION);
	hw->readWrite = GPIO_WRITE_ONLY;
	hw->writeLatch = 0;
	hw->pinState = 0;
	hw->direction = 0;
}

void GBAHardwareInitRTC(struct GBACartridgeHardware* hw) {
	hw->devices |= HW_RTC;
	hw->rtc.bytesRemaining = 0;
	hw->rtc.bitsRead = 0;
	hw->rtc.bits = 0;
	hw->rtc.commandActive = false;
	hw->rtc.sckEdge = true;
	hw->rtc.sioOutput = true;
	hw->rtc.command = 0;
	hw->rtc.control = 0x40;
	memset(hw->rtc.time, 0, sizeof(hw->rtc.time));
	hw->rtc.lastLatch = 0;
	hw->rtc.offset = 0;
}

void GBAHardwareInitGyro(struct GBACartridgeHardware* hw) {
	hw->devices |= HW_GYRO;
	hw->gyroSample = 0;
	hw->gyroEdge = 0;
}

void GBAHardwareInitRumble(struct GBACartridgeHardware* hw) {
	hw->devices |= HW_RUMBLE;
}

void GBAHardwareInitLight(struct GBACartridgeHardware* hw) {
	hw->devices |= HW_LIGHT_SENSOR;
	hw->lightCounter = 0;
	hw->lightEdge = false;
	hw->lightSample = 0xFF;
}

void GBAHardwareInitTilt(struct GBACartridgeHardware* hw) {
	hw->devices |= HW_TILT;
	hw->tiltX = 0xFFF;
	hw->tiltY = 0xFFF;
	hw->tiltState = 0;
}

void GBASavedataForceType(struct GBASavedata* savedata, enum GBASavedataType type) {
	if (savedata->type == type) {
		return;
	}
	if (savedata->type != GBA_SAVEDATA_AUTODETECT) {
		/* GBASavedataDeinit + GBASavedataInit reset the type to autodetect. */
		savedata->type = GBA_SAVEDATA_AUTODETECT;
	}
	switch (type) {
	case GBA_SAVEDATA_FLASH512:
	case GBA_SAVEDATA_FLASH1M:
	case GBA_SAVEDATA_EEPROM:
	case GBA_SAVEDATA_EEPROM512:
		savedata->type = type;
		break;
	case GBA_SAVEDATA_SRAM:
		if (savedata->type == GBA_SAVEDATA_AUTODETECT) {
			savedata->type = GBA_SAVEDATA_SRAM;
		}
		break;
	case GBA_SAVEDATA_SRAM512:
		if (savedata->type == GBA_SAVEDATA_AUTODETECT) {
			savedata->type = GBA_SAVEDATA_SRAM512;
		}
		break;
	case GBA_SAVEDATA_FORCE_NONE:
		savedata->type = GBA_SAVEDATA_FORCE_NONE;
		break;
	case GBA_SAVEDATA_AUTODETECT:
		break;
	}
}

void GBASavedataRTCRead(struct GBASavedata* savedata) {
	struct OracleGba* wrapper = (struct OracleGba*) savedata->p;
	if (!savedata->vf) {
		++wrapper->rtc_reads;
		return;
	}
	++wrapper->rtc_reads;
}

void GBACartEReaderInit(struct GBACartEReader* ereader) {
	struct OracleGba* wrapper = (struct OracleGba*) ereader->p;
	ereader->p->memory.hw.devices |= HW_EREADER;
	++wrapper->ereader_inits;
}

/* --- Override FFI --- */

static void oracle_read_override(const struct OracleOverride* in, struct GBACartridgeOverride* out) {
	memcpy(out->id, in->id, sizeof(out->id));
	out->savetype = (enum GBASavedataType) in->savetype;
	out->hardware = in->hardware;
	out->idleLoop = in->idle_loop;
	out->vbaBugCompat = in->vba_bug_compat != 0;
}

static void oracle_write_override(const struct GBACartridgeOverride* in, struct OracleOverride* out) {
	memcpy(out->id, in->id, sizeof(out->id));
	out->savetype = (int32_t) in->savetype;
	out->hardware = in->hardware;
	out->idle_loop = in->idleLoop;
	out->vba_bug_compat = in->vbaBugCompat;
}

int oracle_find(const void* config, const struct OracleOverride* in, struct OracleOverride* out) {
	struct GBACartridgeOverride override_;
	oracle_read_override(in, &override_);
	bool found = GBAOverrideFind((const struct Configuration*) config, &override_);
	oracle_write_override(&override_, out);
	return found;
}

int oracle_find_config(const void* config, const struct OracleOverride* in, struct OracleOverride* out) {
	struct GBACartridgeOverride override_;
	oracle_read_override(in, &override_);
	bool found = GBAOverrideFindConfig((const struct Configuration*) config, &override_);
	oracle_write_override(&override_, out);
	return found;
}

void oracle_save(void* config, const struct OracleOverride* in) {
	struct GBACartridgeOverride override_;
	oracle_read_override(in, &override_);
	GBAOverrideSave((struct Configuration*) config, &override_);
}

/* --- Configuration FFI --- */

void* oracle_config_new(void) {
	struct Configuration* config = calloc(1, sizeof(*config));
	ConfigurationInit(config);
	return config;
}

void oracle_config_free(void* config) {
	ConfigurationDeinit((struct Configuration*) config);
	free(config);
}

void oracle_config_clear(void* config) {
	struct Configuration* c = config;
	ConfigurationDeinit(c);
	ConfigurationInit(c);
}

int oracle_config_parse(void* config, const char* text, size_t len) {
	struct Configuration* c = config;
	if (!len) {
		oracle_config_clear(c);
		return 1;
	}
	struct VFile* vf = VFileFromMemory((void*) text, len);
	if (!vf) {
		return 0;
	}
	bool res = ConfigurationReadVFile(c, vf);
	vf->close(vf);
	return res;
}

void oracle_config_set(void* config, const char* section, const char* key, const char* value) {
	ConfigurationSetValue((struct Configuration*) config, (section && section[0]) ? section : NULL, key, value);
}

const char* oracle_config_get(void* config, const char* section, const char* key) {
	return ConfigurationGetValue((const struct Configuration*) config, (section && section[0]) ? section : NULL, key);
}

/* --- GBA FFI --- */

void* oracle_gba_new(void) {
	struct OracleGba* wrapper = calloc(1, sizeof(*wrapper));
	struct GBA* gba = &wrapper->gba;
	gba->memory.hw.p = gba;
	gba->memory.savedata.p = gba;
	gba->memory.ereader.p = gba;
	gba->memory.rom = NULL;
	return wrapper;
}

void oracle_gba_free(void* p) {
	struct OracleGba* wrapper = p;
	free(wrapper->rom);
	free(wrapper);
}

void oracle_gba_init(void* p, const struct OracleGbaInit* init) {
	struct OracleGba* wrapper = p;
	struct GBA* gba = &wrapper->gba;
	gba->memory.savedata.type = (enum GBASavedataType) init->savedata_type;
	gba->memory.hw.devices = init->devices;
	gba->vbaBugCompat = init->vba_bug_compat != 0;
	gba->idleOptimization = (enum GBAIdleLoopOptimization) init->idle_optimization;
	gba->idleLoop = init->idle_loop;

	gba->memory.hw.readWrite = (enum GPIODirection) init->hw_read_write;
	gba->memory.hw.writeLatch = (uint8_t) init->hw_write_latch;
	gba->memory.hw.pinState = (uint8_t) init->hw_pin_state;
	gba->memory.hw.direction = (uint8_t) init->hw_direction;

	gba->memory.hw.rtc.control = (RTCControl) init->rtc_control;
	gba->memory.hw.rtc.bytesRemaining = init->rtc_bytes_remaining;
	gba->memory.hw.rtc.bitsRead = init->rtc_bits_read;
	gba->memory.hw.rtc.bits = init->rtc_bits;
	gba->memory.hw.rtc.commandActive = init->rtc_command_active != 0;
	gba->memory.hw.rtc.sckEdge = init->rtc_sck_edge != 0;
	gba->memory.hw.rtc.sioOutput = init->rtc_sio_output != 0;
	gba->memory.hw.rtc.command = init->rtc_command;
	memcpy(gba->memory.hw.rtc.time, init->rtc_time, sizeof(init->rtc_time));
	gba->memory.hw.rtc.lastLatch = init->rtc_last_latch;
	gba->memory.hw.rtc.offset = init->rtc_offset;

	gba->memory.hw.gyroSample = init->gyro_sample;
	gba->memory.hw.gyroEdge = init->gyro_edge != 0;
	gba->memory.hw.lightCounter = init->light_counter;
	gba->memory.hw.lightSample = (uint8_t) init->light_sample;
	gba->memory.hw.lightEdge = init->light_edge != 0;
	gba->memory.hw.tiltX = init->tilt_x;
	gba->memory.hw.tiltY = init->tilt_y;
	gba->memory.hw.tiltState = init->tilt_state;

	wrapper->rtc_reads = 0;
	wrapper->ereader_inits = 0;
}

void oracle_gba_set_rom(void* p, const uint8_t* rom, size_t size) {
	struct OracleGba* wrapper = p;
	free(wrapper->rom);
	wrapper->rom = NULL;
	if (rom && size) {
		wrapper->rom = malloc(size);
		memcpy(wrapper->rom, rom, size);
		wrapper->gba.memory.rom = (uint32_t*) wrapper->rom;
		wrapper->gba.memory.romSize = size;
	} else {
		wrapper->gba.memory.rom = NULL;
		wrapper->gba.memory.romSize = 0;
	}
}

void oracle_gba_set_crc(void* p, uint32_t crc) {
	struct OracleGba* wrapper = p;
	wrapper->gba.romCrc32 = crc;
}

void oracle_gba_set_unl(void* p, int32_t type) {
	struct OracleGba* wrapper = p;
	wrapper->gba.memory.unl.type = (enum GBAUnlCartType) type;
}

void oracle_apply(void* p, const struct OracleOverride* in) {
	struct OracleGba* wrapper = p;
	struct GBACartridgeOverride override_;
	oracle_read_override(in, &override_);
	GBAOverrideApply(&wrapper->gba, &override_);
}

void oracle_apply_defaults(void* p, const void* config) {
	struct OracleGba* wrapper = p;
	GBAOverrideApplyDefaults(&wrapper->gba, (const struct Configuration*) config);
}

void oracle_gba_get_state(void* p, struct OracleGbaState* out) {
	struct OracleGba* wrapper = p;
	struct GBA* gba = &wrapper->gba;
	struct GBACartridgeHardware* hw = &gba->memory.hw;

	out->savedata_type = (int32_t) gba->memory.savedata.type;
	out->vba_bug_compat = gba->vbaBugCompat;
	out->devices = hw->devices;

	out->hw_read_write = (int32_t) hw->readWrite;
	out->hw_write_latch = hw->writeLatch;
	out->hw_pin_state = hw->pinState;
	out->hw_direction = hw->direction;

	out->rtc_control = (int32_t) hw->rtc.control;
	out->rtc_bytes_remaining = hw->rtc.bytesRemaining;
	out->rtc_bits_read = hw->rtc.bitsRead;
	out->rtc_bits = hw->rtc.bits;
	out->rtc_command_active = hw->rtc.commandActive;
	out->rtc_sck_edge = hw->rtc.sckEdge;
	out->rtc_sio_output = hw->rtc.sioOutput;
	out->rtc_command = hw->rtc.command;
	memcpy(out->rtc_time, hw->rtc.time, sizeof(out->rtc_time));
	out->rtc_last_latch = hw->rtc.lastLatch;
	out->rtc_offset = hw->rtc.offset;

	out->gyro_sample = hw->gyroSample;
	out->gyro_edge = hw->gyroEdge;
	out->light_counter = hw->lightCounter;
	out->light_sample = hw->lightSample;
	out->light_edge = hw->lightEdge;
	out->tilt_x = hw->tiltX;
	out->tilt_y = hw->tiltY;
	out->tilt_state = hw->tiltState;

	out->idle_loop = gba->idleLoop;
	out->idle_optimization = (int32_t) gba->idleOptimization;
	out->rtc_reads = wrapper->rtc_reads;
	out->ereader_inits = wrapper->ereader_inits;
}
