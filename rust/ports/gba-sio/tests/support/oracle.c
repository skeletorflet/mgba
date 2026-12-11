/* Test oracle for the GBA SIO port.
 *
 * src/gba/sio.c is the real C implementation. This file supplies what normally lives in
 * struct GBA (allocation and the complete event's timing), the io.c register arms that call into
 * the unit, and the external symbols sio.c needs (GBARaiseIRQ, GBASIOPlayerInit/Reset, the log
 * category registry and GBAIORegisterNames).
 *
 * The io.c helpers are reproduced here because linking io.c pulls in DMA, audio, memory and video
 * subsystems that have nothing to do with serial I/O. The arms below are byte-for-byte the ones
 * in io.c: SIOCNT masks 0x7FFF, RCNT masks 0xC1FF, JOY_TRANS_* sets JOYSTAT_TRANS before the
 * call, and the value returned by GBASIOWriteRegister is stored back into memory.io.
 *
 * The fake driver installs exactly the function pointers a configured driver would have, so
 * null-pointer branches in sio.c are exercised. Every callback appends (type, value) to a log
 * that the Rust side mirrors, which is how callback order and arguments are compared.
 *
 * struct Oracle has struct GBA as its first member, so GBARaiseIRQ can recover it with a plain
 * pointer cast; this keeps concurrent tests independent without globals.
 */

#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/sio.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_LOG_CAPACITY 8192
#define ORACLE_IRQ_CAPACITY 16384

/* Driver callback log tags; mirrored by tests/differential.rs. */
enum OracleDriverLog {
	LOG_INIT = 1,
	LOG_DEINIT,
	LOG_RESET,
	LOG_SET_MODE,
	LOG_HANDLES_MODE,
	LOG_CONNECTED_DEVICES,
	LOG_DEVICE_ID,
	LOG_WRITE_SIOCNT,
	LOG_WRITE_RCNT,
	LOG_START,
	LOG_FINISH_MULTIPLAYER,
	LOG_FINISH_NORMAL8,
	LOG_FINISH_NORMAL32,
};

/* Mirrored by #[repr(C)] in tests/differential.rs. Booleans are int32_t for a stable layout. */
struct OracleSioDriverConfig {
	int32_t id;
	int32_t connected;
	uint32_t handlesMask;
	int32_t hasDeviceId;
	int32_t hasConnected;
	int32_t hasInit;
	int32_t initResult;
	int32_t hasDeinit;
	int32_t hasReset;
	int32_t hasSetMode;
	int32_t hasWriteSiocnt;
	uint16_t siocntAnd;
	uint16_t siocntOr;
	int32_t hasWriteRcnt;
	uint16_t rcntAnd;
	uint16_t rcntOr;
	int32_t hasStart;
	int32_t startResult;
	int32_t hasFinishMulti;
	uint16_t multi[4];
	int32_t hasFinish8;
	uint8_t normal8;
	int32_t hasFinish32;
	uint32_t normal32;
};

struct Oracle;

struct OracleDriver {
	struct GBASIODriver d;
	struct Oracle* oracle;

	int32_t id;
	int32_t connected;
	uint32_t handlesMask;
	int hasDeviceId;
	int hasConnected;

	int hasInit;
	int initResult;
	int hasDeinit;
	int hasReset;
	int hasSetMode;
	int hasWriteSiocnt;
	uint16_t siocntAnd;
	uint16_t siocntOr;
	int hasWriteRcnt;
	uint16_t rcntAnd;
	uint16_t rcntOr;
	int hasStart;
	int startResult;
	int hasFinishMulti;
	uint16_t multi[4];
	int hasFinish8;
	uint8_t normal8;
	int hasFinish32;
	uint32_t normal32;
};

struct Oracle {
	struct GBA gba;
	int32_t relativeCycles;
	int32_t nextEvent;

	size_t irqCount;
	uint32_t irqLog[ORACLE_IRQ_CAPACITY];
	uint32_t irqLateLog[ORACLE_IRQ_CAPACITY];

	struct OracleDriver driver;
	size_t driverLogCount;
	uint32_t driverLogType[ORACLE_LOG_CAPACITY];
	uint32_t driverLogValue[ORACLE_LOG_CAPACITY];
};

static struct Oracle* _oracle(struct GBA* gba) {
	return (struct Oracle*) gba;
}

static void _driverLog(struct OracleDriver* driver, uint32_t type, uint32_t value) {
	struct Oracle* oracle = driver->oracle;
	if (oracle->driverLogCount < ORACLE_LOG_CAPACITY) {
		oracle->driverLogType[oracle->driverLogCount] = type;
		oracle->driverLogValue[oracle->driverLogCount] = value;
		++oracle->driverLogCount;
	}
}

void GBARaiseIRQ(struct GBA* gba, enum GBAIRQ irq, uint32_t cyclesLate) {
	struct Oracle* oracle = _oracle(gba);
	if (oracle->irqCount < ORACLE_IRQ_CAPACITY) {
		oracle->irqLog[oracle->irqCount] = (uint32_t) irq;
		oracle->irqLateLog[oracle->irqCount] = cyclesLate;
		++oracle->irqCount;
	}
}

/* sio.c logs through these; the port has no logging surface, so they are inert. */
void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

int mLogGenerateCategory(const char* name, const char* id) {
	(void) name;
	(void) id;
	return 0;
}

const char* const GBAIORegisterNames[GBA_REG(INTERNAL_MAX)] = { 0 };

/* src/gba/sio/gbp.c is out of scope. Its init/reset only wire up the GBP driver, which the
 * oracle never attaches. */
void GBASIOPlayerInit(struct GBASIOPlayer* gbp) {
	(void) gbp;
}

void GBASIOPlayerReset(struct GBASIOPlayer* gbp) {
	(void) gbp;
}

static bool _driverInit(struct GBASIODriver* driver) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_INIT, 0);
	return d->initResult != 0;
}

static void _driverDeinit(struct GBASIODriver* driver) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_DEINIT, 0);
}

static void _driverReset(struct GBASIODriver* driver) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_RESET, 0);
}

static void _driverSetMode(struct GBASIODriver* driver, enum GBASIOMode mode) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_SET_MODE, (uint32_t) mode);
}

static bool _driverHandlesMode(struct GBASIODriver* driver, enum GBASIOMode mode) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_HANDLES_MODE, (uint32_t) mode);
	return (d->handlesMask >> ((unsigned) mode & 0xF)) & 1;
}

static int _driverConnectedDevices(struct GBASIODriver* driver) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_CONNECTED_DEVICES, 0);
	return d->connected;
}

static int _driverDeviceId(struct GBASIODriver* driver) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_DEVICE_ID, 0);
	return d->id;
}

static uint16_t _driverWriteSIOCNT(struct GBASIODriver* driver, uint16_t value) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_WRITE_SIOCNT, value);
	return (value & d->siocntAnd) | d->siocntOr;
}

static uint16_t _driverWriteRCNT(struct GBASIODriver* driver, uint16_t value) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_WRITE_RCNT, value);
	return (value & d->rcntAnd) | d->rcntOr;
}

static bool _driverStart(struct GBASIODriver* driver) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_START, 0);
	return d->startResult != 0;
}

static void _driverFinishMultiplayer(struct GBASIODriver* driver, uint16_t data[4]) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_FINISH_MULTIPLAYER, 0);
	data[0] = d->multi[0];
	data[1] = d->multi[1];
	data[2] = d->multi[2];
	data[3] = d->multi[3];
}

static uint8_t _driverFinishNormal8(struct GBASIODriver* driver) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_FINISH_NORMAL8, 0);
	return d->normal8;
}

static uint32_t _driverFinishNormal32(struct GBASIODriver* driver) {
	struct OracleDriver* d = (struct OracleDriver*) driver;
	_driverLog(d, LOG_FINISH_NORMAL32, 0);
	return d->normal32;
}

static void _driverBuild(struct OracleDriver* d) {
	memset(&d->d, 0, sizeof(d->d));
	d->d.p = &d->oracle->gba.sio;
	if (d->hasInit) {
		d->d.init = _driverInit;
	}
	if (d->hasDeinit) {
		d->d.deinit = _driverDeinit;
	}
	if (d->hasReset) {
		d->d.reset = _driverReset;
	}
	if (d->hasSetMode) {
		d->d.setMode = _driverSetMode;
	}
	d->d.handlesMode = _driverHandlesMode;
	if (d->hasConnected) {
		d->d.connectedDevices = _driverConnectedDevices;
	}
	if (d->hasDeviceId) {
		d->d.deviceId = _driverDeviceId;
	}
	if (d->hasWriteSiocnt) {
		d->d.writeSIOCNT = _driverWriteSIOCNT;
	}
	if (d->hasWriteRcnt) {
		d->d.writeRCNT = _driverWriteRCNT;
	}
	if (d->hasStart) {
		d->d.start = _driverStart;
	}
	if (d->hasFinishMulti) {
		d->d.finishMultiplayer = _driverFinishMultiplayer;
	}
	if (d->hasFinish8) {
		d->d.finishNormal8 = _driverFinishNormal8;
	}
	if (d->hasFinish32) {
		d->d.finishNormal32 = _driverFinishNormal32;
	}
}

void* oracle_sio_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->driver.oracle = oracle;
	oracle->gba.sio.p = &oracle->gba;
	mTimingInit(&oracle->gba.timing, &oracle->relativeCycles, &oracle->nextEvent);
	_driverBuild(&oracle->driver);
	GBASIOInit(&oracle->gba.sio);
	return oracle;
}

void oracle_sio_free(void* handle) {
	free(handle);
}

void oracle_reset(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	GBASIOReset(&oracle->gba.sio);
}

void oracle_deinit(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	GBASIODeinit(&oracle->gba.sio);
}

void oracle_driver_config(void* handle, const struct OracleSioDriverConfig* config) {
	struct OracleDriver* d = &((struct Oracle*) handle)->driver;
	d->id = config->id;
	d->connected = config->connected;
	d->handlesMask = config->handlesMask;
	d->hasDeviceId = config->hasDeviceId;
	d->hasConnected = config->hasConnected;
	d->hasInit = config->hasInit;
	d->initResult = config->initResult;
	d->hasDeinit = config->hasDeinit;
	d->hasReset = config->hasReset;
	d->hasSetMode = config->hasSetMode;
	d->hasWriteSiocnt = config->hasWriteSiocnt;
	d->siocntAnd = config->siocntAnd;
	d->siocntOr = config->siocntOr;
	d->hasWriteRcnt = config->hasWriteRcnt;
	d->rcntAnd = config->rcntAnd;
	d->rcntOr = config->rcntOr;
	d->hasStart = config->hasStart;
	d->startResult = config->startResult;
	d->hasFinishMulti = config->hasFinishMulti;
	d->multi[0] = config->multi[0];
	d->multi[1] = config->multi[1];
	d->multi[2] = config->multi[2];
	d->multi[3] = config->multi[3];
	d->hasFinish8 = config->hasFinish8;
	d->normal8 = config->normal8;
	d->hasFinish32 = config->hasFinish32;
	d->normal32 = config->normal32;
	_driverBuild(d);
}

void oracle_set_driver(void* handle, int attached) {
	struct Oracle* oracle = (struct Oracle*) handle;
	if (attached) {
		_driverBuild(&oracle->driver);
		GBASIOSetDriver(&oracle->gba.sio, &oracle->driver.d);
	} else {
		GBASIOSetDriver(&oracle->gba.sio, NULL);
	}
}

void oracle_write_siocnt(void* handle, uint16_t value) {
	struct Oracle* oracle = (struct Oracle*) handle;
	value &= 0x7FFF;
	GBASIOWriteSIOCNT(&oracle->gba.sio, value);
	oracle->gba.memory.io[GBA_REG(SIOCNT)] = value;
}

void oracle_write_rcnt(void* handle, uint16_t value) {
	struct Oracle* oracle = (struct Oracle*) handle;
	value &= 0xC1FF;
	GBASIOWriteRCNT(&oracle->gba.sio, value);
	oracle->gba.memory.io[GBA_REG(RCNT)] = value;
}

uint16_t oracle_write_register(void* handle, uint32_t address, uint16_t value) {
	struct Oracle* oracle = (struct Oracle*) handle;
	switch (address) {
	case GBA_REG_JOY_TRANS_LO:
	case GBA_REG_JOY_TRANS_HI:
		oracle->gba.memory.io[GBA_REG(JOYSTAT)] |= JOYSTAT_TRANS;
		break;
	default:
		break;
	}
	value = GBASIOWriteRegister(&oracle->gba.sio, address, value);
	oracle->gba.memory.io[address >> 1] = value;
	return value;
}

int oracle_joy_send(void* handle, int command, uint8_t* data) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return GBASIOJOYSendCommand(&oracle->driver.d, (enum GBASIOJOYCommand) command, data);
}

int32_t oracle_transfer_cycles(int mode, uint16_t siocnt, int connected) {
	return GBASIOTransferCycles((enum GBASIOMode) mode, siocnt, connected);
}

uint16_t oracle_rcnt(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->gba.sio.rcnt;
}

uint16_t oracle_siocnt(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->gba.sio.siocnt;
}

int oracle_mode(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return (int) oracle->gba.sio.mode;
}

uint16_t oracle_io(void* handle, uint32_t address) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->gba.memory.io[address >> 1];
}

int32_t oracle_tick(void* handle, int32_t cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return mTimingTick(&oracle->gba.timing, cycles);
}

int32_t oracle_next_event(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return mTimingNextEvent(&oracle->gba.timing);
}

int32_t oracle_next_event_field(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->nextEvent;
}

int32_t oracle_is_scheduled(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return mTimingIsScheduled(&oracle->gba.timing, &oracle->gba.sio.completeEvent) ? 1 : 0;
}

void oracle_set_relative(void* handle, int32_t relative) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->relativeCycles = relative;
}

uint32_t oracle_master(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->gba.timing.masterCycles;
}

size_t oracle_irq_count(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->irqCount;
}

uint32_t oracle_irq_at(void* handle, size_t index) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->irqLog[index];
}

uint32_t oracle_irq_late_at(void* handle, size_t index) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->irqLateLog[index];
}

void oracle_clear_irqs(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->irqCount = 0;
}

size_t oracle_driver_log_count(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->driverLogCount;
}

uint32_t oracle_driver_log_type_at(void* handle, size_t index) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->driverLogType[index];
}

uint32_t oracle_driver_log_value_at(void* handle, size_t index) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->driverLogValue[index];
}

void oracle_clear_driver_log(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->driverLogCount = 0;
}
