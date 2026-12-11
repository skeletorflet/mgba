/* Differential-test oracle for the GB memory bank controllers.
 *
 * The real `src/gb/mbc.c` and `src/gb/mbc/*.c` translation units are compiled unmodified.
 * This file supplies the machine around them: a fake `struct GB` with in-memory ROM/SRAM,
 * an RTC/rumble/rotation/camera source, and the handful of helpers the mapper code calls.
 */

#include <mgba/internal/gb/gb.h>
#include <mgba/internal/sm83/sm83.h>
#include <mgba/core/interface.h>
#include <mgba/core/timing.h>
#include <mgba-util/vfs.h>
#include <mgba-util/image.h>
#include <mgba-util/math.h>
#include <mgba-util/crc32.h>

#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

DEFINE_VECTOR(mCoreCallbacksList, struct mCoreCallbacks)

/* ----------------------------------------------------------------------------------------- */
/* Logging and helpers the mappers call.                                                     */
/* ----------------------------------------------------------------------------------------- */

int mLogGenerateCategory(const char* name, const char* id) {
	UNUSED(name);
	UNUSED(id);
	return 1;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	UNUSED(category);
	UNUSED(level);
	UNUSED(format);
}

static const uint8_t _knownHeader[4] = {0xCE, 0xED, 0x66, 0x66};
static const uint8_t _knownHeaderSachen[4] = {0x7C, 0xE7, 0xC0, 0x00};

bool GBIsROM(struct VFile* vf) {
	if (!vf) {
		return false;
	}
	vf->seek(vf, 0x100, SEEK_SET);
	uint8_t header[0x100];
	if (vf->read(vf, &header, sizeof(header)) < (ssize_t) sizeof(header)) {
		return false;
	}
	if (memcmp(&header[4], _knownHeader, sizeof(_knownHeader)) == 0) {
		return true;
	}
	if (memcmp(&header[4], _knownHeaderSachen, sizeof(_knownHeaderSachen)) == 0) {
		return true;
	}
	if (header[0x04] == _knownHeader[0] && header[0x44] == _knownHeader[1] &&
	    header[0x14] == _knownHeader[2] && header[0x54] == _knownHeader[3]) {
		return true;
	}
	if (header[0x04] == _knownHeaderSachen[0] && header[0x44] == _knownHeaderSachen[1] &&
	    header[0x14] == _knownHeaderSachen[2] && header[0x54] == _knownHeaderSachen[3]) {
		return true;
	}
	uint8_t footer[16];
	vf->seek(vf, -16, SEEK_END);
	if (vf->read(vf, footer, sizeof(footer)) < (ssize_t) sizeof(footer)) {
		return false;
	}
	uint32_t size = ((uint32_t) footer[0] << 24) | ((uint32_t) footer[1] << 16) |
	                ((uint32_t) footer[2] << 8) | footer[3];
	uint32_t vers = ((uint32_t) footer[4] << 24) | ((uint32_t) footer[5] << 16) |
	                ((uint32_t) footer[6] << 8) | footer[7];
	if (memcmp(&footer[12], "GBX!", 4) == 0 && size == 0x40 && vers == 1) {
		return true;
	}
	return false;
}

void GBResizeSram(struct GB* gb, size_t size) {
	if (gb->memory.sram && size <= gb->sramSize) {
		return;
	}
	if (size) {
		uint8_t* newSram = malloc(size);
		if (gb->memory.sram) {
			if (size > gb->sramSize) {
				memcpy(newSram, gb->memory.sram, gb->sramSize);
				memset(&newSram[gb->sramSize], 0xFF, size - gb->sramSize);
			} else {
				memcpy(newSram, gb->memory.sram, size);
			}
			free(gb->memory.sram);
		} else {
			memset(newSram, 0xFF, size);
		}
		gb->memory.sram = newSram;
	}
	if (gb->sramSize < size) {
		gb->sramSize = (uint32_t) size;
	}
}

int32_t mTimingCurrentTime(const struct mTiming* timing) {
	return (int32_t) timing->masterCycles + *timing->relativeCycles;
}

uint32_t mColorConvert(uint32_t color, enum mColorFormat from, enum mColorFormat to) {
	if (from == to) {
		return color;
	}
	uint32_t r = 0;
	uint32_t g = 0;
	uint32_t b = 0;
	switch (from) {
	case mCOLOR_ARGB8:
	case mCOLOR_XRGB8:
	case mCOLOR_RGB8:
		r = (color >> 16) & 0xFF;
		g = (color >> 8) & 0xFF;
		b = color & 0xFF;
		break;
	case mCOLOR_ABGR8:
	case mCOLOR_XBGR8:
	case mCOLOR_BGR8:
		b = (color >> 16) & 0xFF;
		g = (color >> 8) & 0xFF;
		r = color & 0xFF;
		break;
	case mCOLOR_RGBA8:
	case mCOLOR_RGBX8:
		r = (color >> 24) & 0xFF;
		g = (color >> 16) & 0xFF;
		b = (color >> 8) & 0xFF;
		break;
	case mCOLOR_BGRA8:
	case mCOLOR_BGRX8:
		b = (color >> 24) & 0xFF;
		g = (color >> 16) & 0xFF;
		r = (color >> 8) & 0xFF;
		break;
	case mCOLOR_ARGB5:
	case mCOLOR_RGB5:
		r = (((color >> 10) & 0x1F) * 0x21) >> 2;
		g = (((color >> 5) & 0x1F) * 0x21) >> 2;
		b = ((color & 0x1F) * 0x21) >> 2;
		break;
	case mCOLOR_ABGR5:
	case mCOLOR_BGR5:
		b = (((color >> 10) & 0x1F) * 0x21) >> 2;
		g = (((color >> 5) & 0x1F) * 0x21) >> 2;
		r = ((color & 0x1F) * 0x21) >> 2;
		break;
	case mCOLOR_RGBA5:
		r = (((color >> 11) & 0x1F) * 0x21) >> 2;
		g = (((color >> 6) & 0x1F) * 0x21) >> 2;
		b = (((color >> 1) & 0x1F) * 0x21) >> 2;
		break;
	case mCOLOR_BGRA5:
		b = (((color >> 11) & 0x1F) * 0x21) >> 2;
		g = (((color >> 6) & 0x1F) * 0x21) >> 2;
		r = (((color >> 1) & 0x1F) * 0x21) >> 2;
		break;
	case mCOLOR_RGB565:
		r = (((color >> 11) & 0x1F) * 0x21) >> 2;
		g = (((color >> 5) & 0x3F) * 0x41) >> 4;
		b = ((color & 0x1F) * 0x21) >> 2;
		break;
	case mCOLOR_BGR565:
		b = (((color >> 11) & 0x1F) * 0x21) >> 2;
		g = (((color >> 5) & 0x3F) * 0x41) >> 4;
		r = ((color & 0x1F) * 0x21) >> 2;
		break;
	case mCOLOR_L8:
		r = color;
		g = color;
		b = color;
		break;
	default:
		return 0;
	}
	if (to == mCOLOR_L8) {
		return (55 * r + 184 * g + 18 * b) >> 8;
	}
	return 0;
}

/* ----------------------------------------------------------------------------------------- */
/* In-memory const VFile.                                                                    */
/* ----------------------------------------------------------------------------------------- */

struct OracleVFile {
	struct VFile d;
	const uint8_t* data;
	size_t size;
	size_t pos;
};

static bool _ovfClose(struct VFile* vf) {
	free(vf);
	return true;
}

static off_t _ovfSeek(struct VFile* vf, off_t offset, int whence) {
	struct OracleVFile* file = (struct OracleVFile*) vf;
	off_t base;
	switch (whence) {
	case SEEK_SET:
		base = 0;
		break;
	case SEEK_CUR:
		base = (off_t) file->pos;
		break;
	default:
		base = (off_t) file->size;
		break;
	}
	off_t target = base + offset;
	if (target < 0) {
		return -1;
	}
	file->pos = (size_t) target;
	return target;
}

static ssize_t _ovfRead(struct VFile* vf, void* buffer, size_t size) {
	struct OracleVFile* file = (struct OracleVFile*) vf;
	if (file->pos >= file->size) {
		return 0;
	}
	size_t available = file->size - file->pos;
	if (size > available) {
		size = available;
	}
	memcpy(buffer, &file->data[file->pos], size);
	file->pos += size;
	return (ssize_t) size;
}

static ssize_t _ovfSize(struct VFile* vf) {
	struct OracleVFile* file = (struct OracleVFile*) vf;
	return (ssize_t) file->size;
}

struct VFile* VFileFromConstMemory(const void* mem, size_t size) {
	struct OracleVFile* file = calloc(1, sizeof(*file));
	file->data = mem;
	file->size = size;
	file->d.close = _ovfClose;
	file->d.seek = _ovfSeek;
	file->d.read = _ovfRead;
	file->d.size = _ovfSize;
	return &file->d;
}

/* ----------------------------------------------------------------------------------------- */
/* Machine and device sources.                                                               */
/* ----------------------------------------------------------------------------------------- */

struct OracleRTC {
	struct mRTCSource d;
	int64_t time;
	int samples;
};

struct OracleRumble {
	struct mRumble d;
	int calls;
	int lastEnable;
	uint32_t lastSince;
};

struct OracleRotation {
	struct mRotationSource d;
	int32_t x;
	int32_t y;
	int samples;
};

struct OracleCam {
	struct mImageSource d;
	const void* buffer;
	size_t stride;
	enum mColorFormat format;
	int startRequests;
};

struct OracleMachine {
	struct GB gb;
	struct SM83Core cpu;
	struct OracleRTC rtc;
	struct OracleRumble rumble;
	struct OracleRotation rotation;
	struct OracleCam cam;
	uint8_t* rom;
	size_t romLen;
	int32_t relativeCycles;
	int activeRegionCalls;
};

static struct OracleMachine* _machineFromCpu(struct SM83Core* cpu) {
	return (struct OracleMachine*) ((uint8_t*) cpu - offsetof(struct OracleMachine, cpu));
}

static void _setActiveRegion(struct SM83Core* cpu, uint16_t address) {
	UNUSED(address);
	struct OracleMachine* machine = _machineFromCpu(cpu);
	++machine->activeRegionCalls;
}

static struct OracleRTC* _rtcFromSource(struct mRTCSource* d) {
	return (struct OracleRTC*) ((uint8_t*) d - offsetof(struct OracleRTC, d));
}

static void _rtcSample(struct mRTCSource* d) {
	++_rtcFromSource(d)->samples;
}

static time_t _rtcUnixTime(struct mRTCSource* d) {
	return (time_t) _rtcFromSource(d)->time;
}

static struct OracleRumble* _rumbleFrom(struct mRumble* d) {
	return (struct OracleRumble*) ((uint8_t*) d - offsetof(struct OracleRumble, d));
}

static void _setRumble(struct mRumble* d, bool enable, uint32_t sinceLast) {
	struct OracleRumble* rumble = _rumbleFrom(d);
	++rumble->calls;
	rumble->lastEnable = enable ? 1 : 0;
	rumble->lastSince = sinceLast;
}

static struct OracleRotation* _rotationFrom(struct mRotationSource* d) {
	return (struct OracleRotation*) ((uint8_t*) d - offsetof(struct OracleRotation, d));
}

static void _rotationSample(struct mRotationSource* d) {
	++_rotationFrom(d)->samples;
}

static int32_t _readTiltX(struct mRotationSource* d) {
	return _rotationFrom(d)->x;
}

static int32_t _readTiltY(struct mRotationSource* d) {
	return _rotationFrom(d)->y;
}

static struct OracleCam* _camFrom(struct mImageSource* d) {
	return (struct OracleCam*) ((uint8_t*) d - offsetof(struct OracleCam, d));
}

static void _camStart(struct mImageSource* d, unsigned w, unsigned h, int colorFormats) {
	UNUSED(w);
	UNUSED(h);
	UNUSED(colorFormats);
	++_camFrom(d)->startRequests;
}

static void _camRequest(struct mImageSource* d, const void** buffer, size_t* stride,
                        enum mColorFormat* colorFormat) {
	struct OracleCam* cam = _camFrom(d);
	*buffer = cam->buffer;
	*stride = cam->stride;
	*colorFormat = cam->format;
}

struct OracleMachine* oracle_create(const uint8_t* rom, size_t romLen, int gbxMbc,
                                    uint32_t gbxRomSize, uint32_t gbxRamSize,
                                    const uint8_t* mapperVars) {
	struct OracleMachine* machine = calloc(1, sizeof(*machine));
	machine->romLen = romLen;
	machine->rom = malloc(romLen ? romLen : 1);
	if (romLen) {
		memcpy(machine->rom, rom, romLen);
	}
	machine->gb.cpu = &machine->cpu;
	machine->cpu.memory.setActiveRegion = _setActiveRegion;
	machine->cpu.pc = 0;
	machine->gb.memory.rom = machine->rom;
	machine->gb.memory.romBase = machine->rom;
	machine->gb.memory.romBank = machine->rom + (romLen > 0x4000 ? 0x4000 : 0);
	machine->gb.memory.romSize = romLen;
	machine->gb.memory.mbcType = GB_MBC_AUTODETECT;
	machine->gb.gbx.mbc = (enum GBMemoryBankControllerType) gbxMbc;
	machine->gb.gbx.romSize = gbxRomSize;
	machine->gb.gbx.ramSize = gbxRamSize;
	if (mapperVars) {
		memcpy(machine->gb.gbx.mapperVars.u8, mapperVars, 32);
	}

	machine->rtc.d.sample = _rtcSample;
	machine->rtc.d.unixTime = _rtcUnixTime;
	machine->gb.memory.rtc = &machine->rtc.d;

	machine->rumble.d.setRumble = _setRumble;
	machine->gb.memory.rumble = &machine->rumble.d;

	machine->rotation.d.sample = _rotationSample;
	machine->rotation.d.readTiltX = _readTiltX;
	machine->rotation.d.readTiltY = _readTiltY;
	machine->gb.memory.rotation = &machine->rotation.d;

	machine->cam.d.startRequestImage = _camStart;
	machine->cam.d.requestImage = _camRequest;
	machine->cam.format = mCOLOR_L8;
	machine->gb.memory.cam = &machine->cam.d;

	machine->gb.timing.relativeCycles = &machine->relativeCycles;
	return machine;
}

void oracle_destroy(struct OracleMachine* machine) {
	free(machine->gb.memory.sram);
	free(machine->rom);
	free(machine);
}

void oracle_init(struct OracleMachine* machine) {
	GBMBCInit(&machine->gb);
}

void oracle_reset(struct OracleMachine* machine) {
	GBMBCReset(&machine->gb);
}

void oracle_set_rtc(struct OracleMachine* machine, int64_t time) {
	machine->rtc.time = time;
}

void oracle_set_rtc_present(struct OracleMachine* machine, int present) {
	machine->gb.memory.rtc = present ? &machine->rtc.d : NULL;
}

void oracle_set_rumble_present(struct OracleMachine* machine, int present) {
	machine->gb.memory.rumble = present ? &machine->rumble.d : NULL;
}

void oracle_set_camera_present(struct OracleMachine* machine, int present) {
	machine->gb.memory.cam = present ? &machine->cam.d : NULL;
}

void oracle_set_rotation_present(struct OracleMachine* machine, int present) {
	machine->gb.memory.rotation = present ? &machine->rotation.d : NULL;
}

void oracle_set_rotation(struct OracleMachine* machine, int32_t x, int32_t y) {
	machine->rotation.x = x;
	machine->rotation.y = y;
}

void oracle_set_camera_image(struct OracleMachine* machine, const void* data, size_t stride,
                             int format) {
	machine->cam.buffer = data;
	machine->cam.stride = stride;
	machine->cam.format = (enum mColorFormat) format;
}

void oracle_set_time(struct OracleMachine* machine, int32_t time) {
	machine->gb.timing.masterCycles = (uint32_t) time;
}

void oracle_set_pc(struct OracleMachine* machine, uint16_t pc) {
	machine->cpu.pc = pc;
}

int oracle_active_region_calls(const struct OracleMachine* machine) {
	return machine->activeRegionCalls;
}

int oracle_rtc_samples(const struct OracleMachine* machine) {
	return machine->rtc.samples;
}

int oracle_rumble_calls(const struct OracleMachine* machine) {
	return machine->rumble.calls;
}

int oracle_rumble_last_enable(const struct OracleMachine* machine) {
	return machine->rumble.lastEnable;
}

uint32_t oracle_rumble_last_since(const struct OracleMachine* machine) {
	return machine->rumble.lastSince;
}

int oracle_camera_start_requests(const struct OracleMachine* machine) {
	return machine->cam.startRequests;
}

int oracle_rotation_samples(const struct OracleMachine* machine) {
	return machine->rotation.samples;
}

void oracle_write(struct OracleMachine* machine, uint16_t address, uint8_t value) {
	struct GBMemory* memory = &machine->gb.memory;
	switch (address >> 12) {
	case 0x0:
	case 0x1:
	case 0x2:
	case 0x3:
	case 0x4:
	case 0x5:
	case 0x6:
	case 0x7:
		memory->mbcWrite(&machine->gb, address, value);
		break;
	case 0x8:
	case 0x9:
		break;
	case 0xA:
	case 0xB:
		if (memory->rtcAccess) {
			memory->rtcRegs[memory->activeRtcReg] = value;
		} else if (memory->sramAccess && memory->sram && memory->directSramAccess) {
			memory->sramBank[address & (GB_SIZE_EXTERNAL_RAM - 1)] = value;
		} else {
			memory->mbcWrite(&machine->gb, address, value);
		}
		break;
	case 0xC:
	case 0xD:
	case 0xE:
		if (memory->mbcWriteHigh) {
			memory->mbcWrite(&machine->gb, address, value);
		}
		break;
	default:
		break;
	}
}

uint8_t oracle_read(struct OracleMachine* machine, uint16_t address) {
	struct GBMemory* memory = &machine->gb.memory;
	switch (address >> 12) {
	case 0x0:
	case 0x1:
	case 0x2:
	case 0x3:
		if (address >= memory->romSize) {
			return 0xFF;
		}
		if (memory->mbcReadBank0) {
			return memory->mbcRead(memory, address);
		}
		return memory->romBase[address & (GB_SIZE_CART_BANK0 - 1)];
	case 0x4:
	case 0x5:
		if (address >= memory->romSize) {
			return 0xFF;
		}
		if (memory->mbcReadBank1) {
			return memory->mbcRead(memory, address);
		}
		return memory->romBank[address & (GB_SIZE_CART_BANK0 - 1)];
	case 0x6:
	case 0x7:
		if (memory->mbcType == GB_MBC6 ||
		    (memory->mbcType == GB_UNL_NT_NEW && memory->mbcState.ntNew.splitMode)) {
			return memory->romBank1[address & (GB_SIZE_CART_HALFBANK - 1)];
		}
		if (address >= memory->romSize) {
			return 0xFF;
		}
		if (memory->mbcReadBank1) {
			return memory->mbcRead(memory, address);
		}
		return memory->romBank[address & (GB_SIZE_CART_BANK0 - 1)];
	case 0xA:
	case 0xB:
		if (memory->rtcAccess) {
			return memory->rtcRegs[memory->activeRtcReg];
		}
		if (memory->mbcRead) {
			return memory->mbcRead(memory, address);
		}
		if (memory->sramAccess && memory->sram) {
			return memory->sramBank[address & (GB_SIZE_EXTERNAL_RAM - 1)];
		}
		if (memory->mbcType == GB_HuC3) {
			return 0x01;
		}
		return 0xFF;
	case 0xC:
	case 0xD:
	case 0xE:
		if (memory->mbcReadHigh) {
			memory->mbcRead(memory, address);
		}
		return 0xFF;
	default:
		return 0xFF;
	}
}

uint8_t oracle_bank_byte(struct OracleMachine* machine, int which, uint32_t index) {
	struct GBMemory* memory = &machine->gb.memory;
	const uint8_t* pointer;
	switch (which) {
	case 0:
		pointer = memory->romBase;
		break;
	case 1:
		pointer = memory->romBank;
		break;
	case 2:
		pointer = memory->romBank1;
		break;
	case 3:
		pointer = memory->sramBank;
		break;
	case 4:
		pointer = memory->sramBank1;
		break;
	default:
		return 0xFF;
	}
	if (!pointer) {
		return 0xFF;
	}
	return pointer[index];
}

/* ----------------------------------------------------------------------------------------- */
/* Snapshot.                                                                                 */
/* ----------------------------------------------------------------------------------------- */

struct OracleSnapshot {
	int32_t mbcType;
	int32_t currentBank;
	int32_t currentBank0;
	int32_t currentBank1;
	int32_t sramCurrentBank;
	int32_t currentSramBank1;
	int64_t romBankOffset;
	int64_t romBank0Offset;
	int64_t romBank1Offset;
	int32_t romBankInSram;
	int32_t romBank1InSram;
	int64_t sramBankOffset;
	int64_t sramBank1Offset;
	int64_t sramSize;
	int32_t sramAccess;
	int32_t directSramAccess;
	int32_t rtcAccess;
	int32_t activeRtcReg;
	int32_t rtcLatched;
	uint8_t rtcRegs[5];
	int64_t rtcLastLatch;
	int32_t lastRumble;
	int32_t cartBusDecay;
	int32_t mbcReadBank0;
	int32_t mbcReadBank1;
	int32_t mbcReadHigh;
	int32_t mbcWriteHigh;

	int32_t mbc1Mode;
	int32_t mbc1Stride;
	uint8_t mbc1BankLo;
	uint8_t mbc1BankHi;

	int32_t mbc6Flash0;
	int32_t mbc6Flash1;

	int32_t mbc7State;
	int32_t mbc7SrBits;
	uint16_t mbc7Sr;
	uint8_t mbc7Address;
	uint8_t mbc7Writable;
	uint8_t mbc7Access;
	uint8_t mbc7Latch;
	uint8_t mbc7Eeprom;

	int32_t mmm01Locked;
	int32_t mmm01Bank0;

	int32_t pocketCamRegistersActive;
	uint8_t pocketCamRegisters[0x36];

	int32_t tama5Reg;
	int32_t tama5Disabled;
	uint8_t tama5Registers[8];
	uint8_t tama5TimerPage[16];
	uint8_t tama5AlarmPage[16];
	uint8_t tama5FreePage0[16];
	uint8_t tama5FreePage1[16];

	int32_t huc3Index;
	int32_t huc3Value;
	int32_t huc3Mode;
	uint8_t huc3Registers[256];

	int32_t m161Locked;
	int32_t m161Bank;

	int32_t ntOldSwapped;
	int32_t ntOldBaseBank;
	int32_t ntOldBankCount;
	int32_t ntOldRumble;

	int32_t ntNewSplitMode;

	uint8_t pkjdReg[2];

	int32_t bbdDataSwapMode;
	int32_t bbdBankSwapMode;

	int32_t sachenLocked;
	int32_t sachenTransition;
	uint8_t sachenMask;
	uint8_t sachenUnmaskedBank;
	uint8_t sachenBaseBank;

	int32_t sintaxMode;
	int32_t sintaxBankNo;
	int32_t sintaxRomBankXor;
	uint8_t sintaxXorValues[4];
};

static int64_t _bankOffset(const struct OracleMachine* machine, const uint8_t* pointer,
                           int* inSram) {
	if (!pointer) {
		return -1;
	}
	const struct GBMemory* memory = &machine->gb.memory;
	if (pointer >= machine->rom && pointer < machine->rom + machine->romLen) {
		*inSram = 0;
		return pointer - machine->rom;
	}
	if (memory->sram && pointer >= memory->sram &&
	    pointer < memory->sram + machine->gb.sramSize) {
		*inSram = 1;
		return pointer - memory->sram;
	}
	*inSram = 0;
	return -1;
}

static int64_t _romOffset(const struct OracleMachine* machine, const uint8_t* pointer) {
	if (!pointer) {
		return -1;
	}
	return pointer - machine->rom;
}

static int64_t _sramOffset(const struct OracleMachine* machine, const uint8_t* pointer) {
	if (!pointer) {
		return -1;
	}
	return pointer - machine->gb.memory.sram;
}

void oracle_snapshot(struct OracleMachine* machine, struct OracleSnapshot* out) {
	struct GBMemory* memory = &machine->gb.memory;
	memset(out, 0, sizeof(*out));
	out->mbcType = memory->mbcType;
	out->currentBank = memory->currentBank;
	out->currentBank0 = memory->currentBank0;
	out->currentBank1 = memory->currentBank1;
	out->sramCurrentBank = memory->sramCurrentBank;
	out->currentSramBank1 = memory->currentSramBank1;
	out->romBankOffset = _bankOffset(machine, memory->romBank, &out->romBankInSram);
	out->romBank0Offset = _romOffset(machine, memory->romBase);
	out->romBank1Offset = _bankOffset(machine, memory->romBank1, &out->romBank1InSram);
	out->sramBankOffset = _sramOffset(machine, memory->sramBank);
	out->sramBank1Offset = _sramOffset(machine, memory->sramBank1);
	out->sramSize = machine->gb.sramSize;
	out->sramAccess = memory->sramAccess;
	out->directSramAccess = memory->directSramAccess;
	out->rtcAccess = memory->rtcAccess;
	out->activeRtcReg = memory->activeRtcReg;
	out->rtcLatched = memory->rtcLatched;
	memcpy(out->rtcRegs, memory->rtcRegs, sizeof(out->rtcRegs));
	out->rtcLastLatch = memory->rtcLastLatch;
	out->lastRumble = memory->lastRumble;
	out->cartBusDecay = memory->cartBusDecay;
	out->mbcReadBank0 = memory->mbcReadBank0;
	out->mbcReadBank1 = memory->mbcReadBank1;
	out->mbcReadHigh = memory->mbcReadHigh;
	out->mbcWriteHigh = memory->mbcWriteHigh;

	switch (memory->mbcType) {
	case GB_MBC1:
		out->mbc1Mode = memory->mbcState.mbc1.mode;
		out->mbc1Stride = memory->mbcState.mbc1.multicartStride;
		out->mbc1BankLo = memory->mbcState.mbc1.bankLo;
		out->mbc1BankHi = memory->mbcState.mbc1.bankHi;
		break;
	case GB_MBC6:
		out->mbc6Flash0 = memory->mbcState.mbc6.flashBank0;
		out->mbc6Flash1 = memory->mbcState.mbc6.flashBank1;
		break;
	case GB_MBC7:
		out->mbc7State = memory->mbcState.mbc7.state;
		out->mbc7SrBits = memory->mbcState.mbc7.srBits;
		out->mbc7Sr = memory->mbcState.mbc7.sr;
		out->mbc7Address = memory->mbcState.mbc7.address;
		out->mbc7Writable = memory->mbcState.mbc7.writable;
		out->mbc7Access = memory->mbcState.mbc7.access;
		out->mbc7Latch = memory->mbcState.mbc7.latch;
		out->mbc7Eeprom = memory->mbcState.mbc7.eeprom;
		break;
	case GB_MMM01:
		out->mmm01Locked = memory->mbcState.mmm01.locked;
		out->mmm01Bank0 = memory->mbcState.mmm01.currentBank0;
		break;
	case GB_POCKETCAM:
		out->pocketCamRegistersActive = memory->mbcState.pocketCam.registersActive;
		memcpy(out->pocketCamRegisters, memory->mbcState.pocketCam.registers,
		       sizeof(out->pocketCamRegisters));
		break;
	case GB_TAMA5:
		out->tama5Reg = memory->mbcState.tama5.reg;
		out->tama5Disabled = memory->mbcState.tama5.disabled;
		memcpy(out->tama5Registers, memory->mbcState.tama5.registers,
		       sizeof(out->tama5Registers));
		memcpy(out->tama5TimerPage, memory->mbcState.tama5.rtcTimerPage,
		       sizeof(out->tama5TimerPage));
		memcpy(out->tama5AlarmPage, memory->mbcState.tama5.rtcAlarmPage,
		       sizeof(out->tama5AlarmPage));
		memcpy(out->tama5FreePage0, memory->mbcState.tama5.rtcFreePage0,
		       sizeof(out->tama5FreePage0));
		memcpy(out->tama5FreePage1, memory->mbcState.tama5.rtcFreePage1,
		       sizeof(out->tama5FreePage1));
		break;
	case GB_HuC3:
		out->huc3Index = memory->mbcState.huc3.index;
		out->huc3Value = memory->mbcState.huc3.value;
		out->huc3Mode = memory->mbcState.huc3.mode;
		memcpy(out->huc3Registers, memory->mbcState.huc3.registers,
		       sizeof(out->huc3Registers));
		break;
	case GB_M161:
		out->m161Locked = memory->mbcState.m161.locked;
		out->m161Bank = memory->mbcState.m161.bank;
		break;
	case GB_UNL_NT_OLD_1:
	case GB_UNL_NT_OLD_2:
		out->ntOldSwapped = memory->mbcState.ntOld.swapped;
		out->ntOldBaseBank = memory->mbcState.ntOld.baseBank;
		out->ntOldBankCount = memory->mbcState.ntOld.bankCount;
		out->ntOldRumble = memory->mbcState.ntOld.rumble;
		break;
	case GB_UNL_NT_NEW:
		out->ntNewSplitMode = memory->mbcState.ntNew.splitMode;
		break;
	case GB_UNL_PKJD:
		memcpy(out->pkjdReg, memory->mbcState.pkjd.reg, sizeof(out->pkjdReg));
		break;
	case GB_UNL_BBD:
	case GB_UNL_HITEK:
	case GB_UNL_GGB81:
		out->bbdDataSwapMode = memory->mbcState.bbd.dataSwapMode;
		out->bbdBankSwapMode = memory->mbcState.bbd.bankSwapMode;
		break;
	case GB_UNL_SACHEN_MMC1:
	case GB_UNL_SACHEN_MMC2:
		out->sachenLocked = memory->mbcState.sachen.locked;
		out->sachenTransition = memory->mbcState.sachen.transition;
		out->sachenMask = memory->mbcState.sachen.mask;
		out->sachenUnmaskedBank = memory->mbcState.sachen.unmaskedBank;
		out->sachenBaseBank = memory->mbcState.sachen.baseBank;
		break;
	case GB_UNL_SINTAX:
		out->sintaxMode = memory->mbcState.sintax.mode;
		out->sintaxBankNo = memory->mbcState.sintax.bankNo;
		out->sintaxRomBankXor = memory->mbcState.sintax.romBankXor;
		memcpy(out->sintaxXorValues, memory->mbcState.sintax.xorValues,
		       sizeof(out->sintaxXorValues));
		break;
	default:
		break;
	}
}

int oracle_type_from_gbx(const uint8_t fourcc[4]) {
	return (int) GBMBCFromGBX(fourcc);
}

uint32_t oracle_crc32(const uint8_t* data, size_t size) {
	return doCrc32(data, size);
}

size_t oracle_sram_size(struct OracleMachine* machine) {
	return machine->gb.sramSize;
}

uint8_t oracle_sram_byte(struct OracleMachine* machine, size_t index) {
	return machine->gb.memory.sram[index];
}

size_t oracle_rom_bank_byte_offset(struct OracleMachine* machine, int which) {
	struct GBMemory* memory = &machine->gb.memory;
	const uint8_t* pointer = which == 0 ? memory->romBase : which == 1 ? memory->romBank
	                                                                   : memory->romBank1;
	if (!pointer) {
		return (size_t) -1;
	}
	if (which == 0) {
		return (size_t) (pointer - machine->rom);
	}
	int inSram = 0;
	return (size_t) _bankOffset(machine, pointer, &inSram);
}
