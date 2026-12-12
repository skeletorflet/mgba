/* Differential-test oracle for the SIO drivers port.
 *
 * The five C drivers (GBA lockstep/dolphin/GBP and GB lockstep/printer) are compiled
 * unmodified, together with the real src/gba/sio.c and src/gb/sio.c register paths.
 * This file supplies the machines around them:
 *
 *  - one struct GBA / struct GB per simulated console, with a real mTiming scheduler;
 *  - the external hooks the units and drivers call (logging, IRQs, GBUpdateIRQs,
 *    GBAIORegisterNames);
 *  - a deterministic mLockstep callback set for the GB link, so the two-node protocol can
 *    be stepped from a single test thread;
 *  - a GameCube-side listener for the Dolphin driver, because the real driver only speaks
 *    TCP;
 *  - a print callback recorder for the GB printer.
 *
 * Nothing here is part of the Rust crate; it is only linked into the integration tests.
 */

#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/timing.h>
#include <mgba/gba/interface.h>
#include <mgba/gb/interface.h>
#include <mgba/internal/arm/arm.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/sio.h>
#include <mgba/internal/gba/sio/dolphin.h>
#include <mgba/internal/gba/sio/gbp.h>
#include <mgba/internal/gba/sio/lockstep.h>
#include <mgba/internal/gba/video.h>
#include <mgba/internal/gb/gb.h>
#include <mgba/internal/gb/io.h>
#include <mgba/internal/gb/memory.h>
#include <mgba/internal/gb/sio.h>
#include <mgba/internal/gb/sio/lockstep.h>
#include <mgba/internal/gb/sio/printer.h>
#include <mgba/internal/sm83/sm83.h>
#include <mgba-util/hash.h>
#include <mgba-util/socket.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#ifndef _WIN32
#define SOCKET_FAILED(s) ((s) < 0)
#endif

/* ------------------------------------------------------------------ */
/* External symbols the units and drivers expect.                      */
/* ------------------------------------------------------------------ */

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

void GBARaiseIRQ(struct GBA* gba, enum GBAIRQ irq, uint32_t cyclesLate) {
	(void) gba;
	(void) irq;
	(void) cyclesLate;
}

void GBAInterrupt(struct GBA* gba) {
	(void) gba;
}

void GBInterrupt(struct GB* gb) {
	(void) gb;
}

void GBUpdateIRQs(struct GB* gb) {
	(void) gb;
}

/* ------------------------------------------------------------------ */
/* GBA lockstep                                                        */
/* ------------------------------------------------------------------ */

#define LS_PLAYERS 2

struct LockstepHost {
	struct GBA gba;
	struct ARMCore cpu;
	int32_t relativeCycles;
	int32_t nextEvent;
	struct GBASIOLockstepDriver driver;
	struct mLockstepUser user;
	int sleeps;
	int wakes;
	int changes;
	int lastChanged;
	int requested;
	int hasRequested;
};

struct LockstepOracle {
	struct GBASIOLockstepCoordinator coordinator;
	struct LockstepHost hosts[LS_PLAYERS];
};

static struct LockstepHost* LsUserHost(struct mLockstepUser* user) {
	return (struct LockstepHost*) ((uint8_t*) user - offsetof(struct LockstepHost, user));
}

static void LsSleep(struct mLockstepUser* user) {
	struct LockstepHost* host = LsUserHost(user);
	++host->sleeps;
}

static void LsWake(struct mLockstepUser* user) {
	struct LockstepHost* host = LsUserHost(user);
	++host->wakes;
}

static int LsRequested(struct mLockstepUser* user) {
	struct LockstepHost* host = LsUserHost(user);
	if (!host->hasRequested) {
		return MAX_GBAS - 1;
	}
	return host->requested;
}

static void LsChanged(struct mLockstepUser* user, int id) {
	struct LockstepHost* host = LsUserHost(user);
	++host->changes;
	host->lastChanged = id;
}

static void LsComplete(struct mTiming* timing, void* context, uint32_t cyclesLate) {
	(void) timing;
	(void) context;
	(void) cyclesLate;
}

void* oracle_ls_new(void) {
	struct LockstepOracle* oracle = calloc(1, sizeof(*oracle));
	GBASIOLockstepCoordinatorInit(&oracle->coordinator);
	int i;
	for (i = 0; i < LS_PLAYERS; ++i) {
		struct LockstepHost* host = &oracle->hosts[i];
		host->gba.cpu = &host->cpu;
		host->gba.sio.p = &host->gba;
		mTimingInit(&host->gba.timing, &host->relativeCycles, &host->nextEvent);
		host->gba.sio.mode = GBA_SIO_MULTI;
		host->gba.sio.siocnt = 0;
		host->gba.sio.rcnt = 0;
		host->gba.sio.completeEvent.context = &host->gba.sio;
		host->gba.sio.completeEvent.callback = LsComplete;
		host->gba.sio.completeEvent.priority = 0x80;
		host->user.sleep = LsSleep;
		host->user.wake = LsWake;
		host->user.requestedId = LsRequested;
		host->user.playerIdChanged = LsChanged;
		GBASIOLockstepDriverCreate(&host->driver, &host->user);
		GBASIOLockstepCoordinatorAttach(&oracle->coordinator, &host->driver);
		GBASIOSetDriver(&host->gba.sio, &host->driver.d);
	}
	return oracle;
}

void oracle_ls_free(void* handle) {
	struct LockstepOracle* oracle = handle;
	int i;
	for (i = 0; i < LS_PLAYERS; ++i) {
		GBASIOSetDriver(&oracle->hosts[i].gba.sio, NULL);
	}
	GBASIOLockstepCoordinatorDeinit(&oracle->coordinator);
	free(oracle);
}

static struct LockstepHost* LsHost(void* handle, int index) {
	return &((struct LockstepOracle*) handle)->hosts[index];
}

int oracle_ls_connected(void* handle, int index) {
	struct GBASIODriver* driver = &LsHost(handle, index)->driver.d;
	return driver->connectedDevices(driver);
}

int oracle_ls_device_id(void* handle, int index) {
	struct GBASIODriver* driver = &LsHost(handle, index)->driver.d;
	return driver->deviceId(driver);
}

int oracle_ls_handles(void* handle, int index, int mode) {
	return LsHost(handle, index)->driver.d.handlesMode(&LsHost(handle, index)->driver.d, mode);
}

void oracle_ls_set_mode(void* handle, int index, int mode) {
	struct LockstepHost* host = LsHost(handle, index);
	host->gba.sio.mode = mode;
	host->driver.d.setMode(&host->driver.d, mode);
}

int oracle_ls_start(void* handle, int index) {
	struct GBASIODriver* driver = &LsHost(handle, index)->driver.d;
	return driver->start(driver);
}

int oracle_ls_finish_multi(void* handle, int index, uint16_t out[4]) {
	LsHost(handle, index)->driver.d.finishMultiplayer(&LsHost(handle, index)->driver.d, out);
	return 0;
}

int oracle_ls_finish8(void* handle, int index) {
	struct GBASIODriver* driver = &LsHost(handle, index)->driver.d;
	return driver->finishNormal8(driver);
}

uint32_t oracle_ls_finish32(void* handle, int index) {
	struct GBASIODriver* driver = &LsHost(handle, index)->driver.d;
	return driver->finishNormal32(driver);
}

int oracle_ls_write_siocnt_direct(void* handle, int index, int value) {
	struct GBASIODriver* driver = &LsHost(handle, index)->driver.d;
	return driver->writeSIOCNT(driver, value);
}

int oracle_ls_write_rcnt_direct(void* handle, int index, int value) {
	struct GBASIODriver* driver = &LsHost(handle, index)->driver.d;
	return driver->writeRCNT(driver, value);
}

int oracle_ls_attached(void* handle) {
	return (int) GBASIOLockstepCoordinatorAttached(&((struct LockstepOracle*) handle)->coordinator);
}

int oracle_ls_player_id(void* handle, int index) {
	return LsHost(handle, index)->driver.lockstepId;
}

int oracle_ls_queue_length(void* handle, int index) {
	struct LockstepHost* host = LsHost(handle, index);
	struct GBASIOLockstepPlayer* player = TableLookup(&host->driver.coordinator->players, host->driver.lockstepId);
	int count = 0;
	struct GBASIOLockstepEvent* event = player ? player->queue : NULL;
	while (event) {
		++count;
		event = event->next;
	}
	return count;
}

int oracle_ls_asleep(void* handle, int index) {
	struct LockstepHost* host = LsHost(handle, index);
	struct GBASIOLockstepPlayer* player = TableLookup(&host->driver.coordinator->players, host->driver.lockstepId);
	return player ? player->asleep : 0;
}

int oracle_ls_sleeps(void* handle, int index) {
	return LsHost(handle, index)->sleeps;
}

int oracle_ls_wakes(void* handle, int index) {
	return LsHost(handle, index)->wakes;
}

int oracle_ls_changes(void* handle, int index) {
	return LsHost(handle, index)->changes;
}

int oracle_ls_last_changed(void* handle, int index) {
	return LsHost(handle, index)->lastChanged;
}

void oracle_ls_set_requested(void* handle, int index, int requested, int hasRequested) {
	LsHost(handle, index)->requested = requested;
	LsHost(handle, index)->hasRequested = hasRequested;
}

int oracle_ls_siocnt(void* handle, int index) {
	return LsHost(handle, index)->gba.sio.siocnt;
}

int oracle_ls_rcnt(void* handle, int index) {
	return LsHost(handle, index)->gba.sio.rcnt;
}

void oracle_ls_set_regs(void* handle, int index, int siocnt, int rcnt) {
	LsHost(handle, index)->gba.sio.siocnt = siocnt;
	LsHost(handle, index)->gba.sio.rcnt = rcnt;
}

void oracle_ls_set_io(void* handle, int index, int address, int value) {
	LsHost(handle, index)->gba.memory.io[address >> 1] = value;
}

int oracle_ls_io(void* handle, int index, int address) {
	return LsHost(handle, index)->gba.memory.io[address >> 1];
}

void oracle_ls_write_siocnt(void* handle, int index, int value) {
	GBASIOWriteSIOCNT(&LsHost(handle, index)->gba.sio, value);
}

void oracle_ls_write_rcnt(void* handle, int index, int value) {
	GBASIOWriteRCNT(&LsHost(handle, index)->gba.sio, value);
}

int oracle_ls_write_register(void* handle, int index, int address, int value) {
	struct GBA* gba = &LsHost(handle, index)->gba;
	uint16_t written = GBASIOWriteRegister(&gba->sio, address, value);
	gba->memory.io[address >> 1] = written;
	return written;
}

int oracle_ls_next_delay(void* handle, int index) {
	return mTimingNextEvent(&LsHost(handle, index)->gba.timing);
}

int oracle_ls_time(void* handle, int index) {
	return mTimingCurrentTime(&LsHost(handle, index)->gba.timing);
}

int oracle_ls_driver_scheduled(void* handle, int index) {
	struct LockstepHost* host = LsHost(handle, index);
	return mTimingIsScheduled(&host->gba.timing, &host->driver.event);
}

void oracle_ls_tick(void* handle, int index, int cycles) {
	mTimingTick(&LsHost(handle, index)->gba.timing, cycles);
}

void oracle_ls_disconnect(void* handle, int index) {
	struct LockstepOracle* oracle = handle;
	struct LockstepHost* host = &oracle->hosts[index];
	GBASIOSetDriver(&host->gba.sio, NULL);
	GBASIOLockstepCoordinatorDetach(&oracle->coordinator, &host->driver);
}

int oracle_ls_transfer_active(void* handle) {
	return ((struct LockstepOracle*) handle)->coordinator.transferActive;
}

int oracle_ls_transfer_mode(void* handle) {
	return ((struct LockstepOracle*) handle)->coordinator.transferMode;
}

int oracle_ls_cycle(void* handle) {
	return ((struct LockstepOracle*) handle)->coordinator.cycle;
}

int oracle_ls_waiting(void* handle) {
	return (int) ((struct LockstepOracle*) handle)->coordinator.waiting;
}

int oracle_ls_multi_data(void* handle, int index) {
	return ((struct LockstepOracle*) handle)->coordinator.multiData[index];
}

int oracle_ls_normal_data(void* handle, int index) {
	return (int) ((struct LockstepOracle*) handle)->coordinator.normalData[index];
}

/* ------------------------------------------------------------------ */
/* GBA Dolphin                                                         */
/* ------------------------------------------------------------------ */

struct DolphinOracle {
	struct GBA gba;
	struct ARMCore cpu;
	int32_t relativeCycles;
	int32_t nextEvent;
	struct GBASIODolphin dol;
};

void* oracle_dolphin_new(void) {
	struct DolphinOracle* oracle = calloc(1, sizeof(*oracle));
	SocketSubsystemInit();
	oracle->gba.cpu = &oracle->cpu;
	oracle->gba.sio.p = &oracle->gba;
	mTimingInit(&oracle->gba.timing, &oracle->relativeCycles, &oracle->nextEvent);
	GBASIOInit(&oracle->gba.sio);
	GBASIODolphinCreate(&oracle->dol);
	GBASIOSetDriver(&oracle->gba.sio, &oracle->dol.d);
	return oracle;
}

void oracle_dolphin_free(void* handle) {
	struct DolphinOracle* oracle = handle;
	GBASIOSetDriver(&oracle->gba.sio, NULL);
	GBASIODolphinDestroy(&oracle->dol);
	free(oracle);
	SocketSubsystemDeinit();
}

int oracle_dolphin_connect(void* handle, int dataPort, int clockPort) {
	struct DolphinOracle* oracle = handle;
	struct Address address = { .version = IPV4, .ipv4 = 0x7F000001 };
	return GBASIODolphinConnect(&oracle->dol, &address, dataPort, clockPort);
}

int oracle_dolphin_connected(void* handle) {
	return GBASIODolphinIsConnected(&((struct DolphinOracle*) handle)->dol);
}

void oracle_dolphin_set_mode(void* handle, int mode) {
	struct DolphinOracle* oracle = handle;
	oracle->dol.d.setMode(&oracle->dol.d, mode);
}

void oracle_dolphin_reset(void* handle) {
	struct DolphinOracle* oracle = handle;
	oracle->dol.d.reset(&oracle->dol.d);
}

int oracle_dolphin_state(void* handle) {
	return ((struct DolphinOracle*) handle)->dol.state;
}

int oracle_dolphin_clock_slice(void* handle) {
	return ((struct DolphinOracle*) handle)->dol.clockSlice;
}

int oracle_dolphin_active(void* handle) {
	return ((struct DolphinOracle*) handle)->dol.active;
}

void oracle_dolphin_run(void* handle, int cyclesLate) {
	struct DolphinOracle* oracle = handle;
	// The real scheduler unlinks an event before running it; this directly-invoked callback
	// must do the same or mTimingSchedule would insert it twice.
	mTimingDeschedule(&oracle->gba.timing, &oracle->dol.event);
	oracle->dol.event.callback(&oracle->gba.timing, &oracle->dol, cyclesLate);
}

void oracle_dolphin_set_io(void* handle, int address, int value) {
	((struct DolphinOracle*) handle)->gba.memory.io[address >> 1] = value;
}

int oracle_dolphin_io(void* handle, int address) {
	return ((struct DolphinOracle*) handle)->gba.memory.io[address >> 1];
}

int oracle_dolphin_next_delay(void* handle) {
	return mTimingNextEvent(&((struct DolphinOracle*) handle)->gba.timing);
}

int oracle_dolphin_handles(void* handle, int mode) {
	struct DolphinOracle* oracle = handle;
	return oracle->dol.d.handlesMode(&oracle->dol.d, mode);
}

int oracle_dolphin_connected_devices(void* handle) {
	struct DolphinOracle* oracle = handle;
	return oracle->dol.d.connectedDevices(&oracle->dol.d);
}

/* ------------------------------------------------------------------ */
/* GBA Game Boy Player                                                 */
/* ------------------------------------------------------------------ */

struct GbpOracle {
	struct GBA gba;
	struct ARMCore cpu;
	struct GBAVideoRenderer renderer;
	uint16_t vram[0x8000];
	struct mRumble rumble;
	int32_t relativeCycles;
	int32_t nextEvent;
	int rumbleCalls;
	int lastRumbleOn;
	uint32_t lastRumbleSince;
	int keyCalls;
};

static void GbpSetRumble(struct mRumble* rumble, bool enable, uint32_t sinceLast) {
	struct GbpOracle* oracle = (struct GbpOracle*) ((uint8_t*) rumble - offsetof(struct GbpOracle, rumble));
	++oracle->rumbleCalls;
	oracle->lastRumbleOn = enable;
	oracle->lastRumbleSince = sinceLast;
}

void* oracle_gbp_new(void) {
	struct GbpOracle* oracle = calloc(1, sizeof(*oracle));
	oracle->gba.cpu = &oracle->cpu;
	oracle->gba.sio.p = &oracle->gba;
	mTimingInit(&oracle->gba.timing, &oracle->relativeCycles, &oracle->nextEvent);
	GBASIOInit(&oracle->gba.sio);
	oracle->renderer.vram = oracle->vram;
	oracle->gba.video.renderer = &oracle->renderer;
	oracle->gba.video.palette[0] = 0;
	oracle->rumble.setRumble = GbpSetRumble;
	oracle->gba.rumble = &oracle->rumble;
	return oracle;
}

void oracle_gbp_free(void* handle) {
	free(handle);
}

int oracle_gbp_write_siocnt_direct(void* handle, int value) {
	struct GbpOracle* oracle = handle;
	struct GBASIODriver* driver = &oracle->gba.sio.gbp.d;
	return driver->writeSIOCNT ? driver->writeSIOCNT(driver, value) : -1;
}

int oracle_gbp_handles(void* handle, int mode) {
	struct GbpOracle* oracle = handle;
	struct GBASIODriver* driver = &oracle->gba.sio.gbp.d;
	return driver->handlesMode(driver, mode);
}

int oracle_gbp_connected(void* handle) {
	struct GbpOracle* oracle = handle;
	struct GBASIODriver* driver = &oracle->gba.sio.gbp.d;
	return driver->connectedDevices(driver);
}

int oracle_gbp_start(void* handle) {
	struct GbpOracle* oracle = handle;
	struct GBASIODriver* driver = &oracle->gba.sio.gbp.d;
	return driver->start(driver);
}

uint32_t oracle_gbp_finish32(void* handle) {
	struct GbpOracle* oracle = handle;
	struct GBASIODriver* driver = &oracle->gba.sio.gbp.d;
	return driver->finishNormal32(driver);
}

int oracle_gbp_tx_position(void* handle) {
	return ((struct GbpOracle*) handle)->gba.sio.gbp.txPosition;
}

void oracle_gbp_set_tx_position(void* handle, int value) {
	((struct GbpOracle*) handle)->gba.sio.gbp.txPosition = value;
}

void oracle_gbp_set_io(void* handle, int address, int value) {
	((struct GbpOracle*) handle)->gba.memory.io[address >> 1] = value;
}

int oracle_gbp_io(void* handle, int address) {
	return ((struct GbpOracle*) handle)->gba.memory.io[address >> 1];
}

void oracle_gbp_set_time(void* handle, int time) {
	struct GbpOracle* oracle = handle;
	oracle->gba.timing.masterCycles = (uint32_t) time;
}

void oracle_gbp_set_last_rumble(void* handle, int time) {
	((struct GbpOracle*) handle)->gba.lastRumble = (uint32_t) time;
}

int oracle_gbp_rumble_calls(void* handle) {
	return ((struct GbpOracle*) handle)->rumbleCalls;
}

int oracle_gbp_last_rumble_on(void* handle) {
	return ((struct GbpOracle*) handle)->lastRumbleOn;
}

uint32_t oracle_gbp_last_rumble_since(void* handle) {
	return ((struct GbpOracle*) handle)->lastRumbleSince;
}

int oracle_gbp_driver_attached(void* handle) {
	return ((struct GbpOracle*) handle)->gba.sio.driver != NULL;
}

int oracle_gbp_key_callback_is_gbp(void* handle) {
	struct GbpOracle* oracle = handle;
	return oracle->gba.keyCallback == &oracle->gba.sio.gbp.callback.d;
}

int oracle_gbp_inputs_posted(void* handle) {
	return ((struct GbpOracle*) handle)->gba.sio.gbp.inputsPosted;
}

void oracle_gbp_set_inputs_posted(void* handle, int value) {
	((struct GbpOracle*) handle)->gba.sio.gbp.inputsPosted = value;
}

void oracle_gbp_set_devices(void* handle, int devices) {
	((struct GbpOracle*) handle)->gba.memory.hw.devices = devices;
}

int oracle_gbp_devices(void* handle) {
	return ((struct GbpOracle*) handle)->gba.memory.hw.devices;
}

void oracle_gbp_set_key_callback_present(void* handle, int present) {
	struct GbpOracle* oracle = handle;
	oracle->gba.keyCallback = present ? (struct mKeyCallback*) &oracle->keyCalls : NULL;
}

void oracle_gbp_set_screen_palette(void* handle, int match) {
	struct GbpOracle* oracle = handle;
	if (match) {
		memcpy(oracle->gba.video.palette, oracle->gba.video.palette, sizeof(oracle->gba.video.palette));
	} else {
		oracle->gba.video.palette[0] = 0;
	}
}

void oracle_gbp_update(void* handle) {
	GBASIOPlayerUpdate(&((struct GbpOracle*) handle)->gba);
}

void oracle_gbp_reset(void* handle) {
	struct GbpOracle* oracle = handle;
	GBASIOPlayerReset(&oracle->gba.sio.gbp);
}

uint32_t oracle_hash32(const uint8_t* data, size_t len, uint32_t seed) {
	return hash32(data, len, seed);
}

/* ------------------------------------------------------------------ */
/* GB lockstep                                                         */
/* ------------------------------------------------------------------ */

struct GbLsHost {
	struct GB gb;
	struct SM83Core cpu;
	int32_t relativeCycles;
	int32_t nextEvent;
	struct GBSIOLockstepNode node;
};

struct GbLsOracle {
	struct GBSIOLockstep lockstep;
	struct GbLsHost hosts[MAX_GBS];
	int32_t cyclesPosted[MAX_GBS];
	int signals;
	int waits;
	int unloads;
};

static void GbLsLock(struct mLockstep* lockstep) {
	(void) lockstep;
}

static void GbLsUnlock(struct mLockstep* lockstep) {
	(void) lockstep;
}

static bool GbLsSignal(struct mLockstep* lockstep, unsigned mask) {
	struct GbLsOracle* oracle = lockstep->context;
	(void) mask;
	++oracle->signals;
	return true;
}

static bool GbLsWait(struct mLockstep* lockstep, unsigned mask) {
	struct GbLsOracle* oracle = lockstep->context;
	(void) mask;
	++oracle->waits;
	return true;
}

static void GbLsAddCycles(struct mLockstep* lockstep, int id, int32_t cycles) {
	struct GbLsOracle* oracle = lockstep->context;
	oracle->cyclesPosted[id] += cycles;
}

static int32_t GbLsUseCycles(struct mLockstep* lockstep, int id, int32_t cycles) {
	struct GbLsOracle* oracle = lockstep->context;
	oracle->cyclesPosted[id] -= cycles;
	return oracle->cyclesPosted[id];
}

static int32_t GbLsUnusedCycles(struct mLockstep* lockstep, int id) {
	return ((struct GbLsOracle*) lockstep->context)->cyclesPosted[id];
}

static void GbLsUnload(struct mLockstep* lockstep, int id) {
	struct GbLsOracle* oracle = lockstep->context;
	++oracle->unloads;
	oracle->cyclesPosted[id] = 0;
}

void* oracle_gbls_new(void) {
	struct GbLsOracle* oracle = calloc(1, sizeof(*oracle));
	GBSIOLockstepInit(&oracle->lockstep);
	oracle->lockstep.d.lock = GbLsLock;
	oracle->lockstep.d.unlock = GbLsUnlock;
	oracle->lockstep.d.signal = GbLsSignal;
	oracle->lockstep.d.wait = GbLsWait;
	oracle->lockstep.d.addCycles = GbLsAddCycles;
	oracle->lockstep.d.useCycles = GbLsUseCycles;
	oracle->lockstep.d.unusedCycles = GbLsUnusedCycles;
	oracle->lockstep.d.unload = GbLsUnload;
	oracle->lockstep.d.context = oracle;
	int i;
	for (i = 0; i < MAX_GBS; ++i) {
		struct GbLsHost* host = &oracle->hosts[i];
		host->gb.cpu = &host->cpu;
		host->gb.sio.p = &host->gb;
		mTimingInit(&host->gb.timing, &host->relativeCycles, &host->nextEvent);
		GBSIOInit(&host->gb.sio);
		GBSIOLockstepNodeCreate(&host->node);
		GBSIOLockstepAttachNode(&oracle->lockstep, &host->node);
		GBSIOSetDriver(&host->gb.sio, &host->node.d);
	}
	return oracle;
}

void oracle_gbls_free(void* handle) {
	struct GbLsOracle* oracle = handle;
	int i;
	for (i = 0; i < MAX_GBS; ++i) {
		GBSIOSetDriver(&oracle->hosts[i].gb.sio, NULL);
	}
	free(oracle);
}

static struct GbLsHost* GbLsHostOf(void* handle, int index) {
	return &((struct GbLsOracle*) handle)->hosts[index];
}

int oracle_gbls_attached(void* handle) {
	return ((struct GbLsOracle*) handle)->lockstep.d.attached;
}

int oracle_gbls_phase(void* handle) {
	return ((struct GbLsOracle*) handle)->lockstep.d.transferActive;
}

int oracle_gbls_transfer_cycles(void* handle) {
	return ((struct GbLsOracle*) handle)->lockstep.d.transferCycles;
}

int oracle_gbls_pending_sb(void* handle, int index) {
	return ((struct GbLsOracle*) handle)->lockstep.pendingSB[index];
}

int oracle_gbls_sio_pending(void* handle, int index) {
	return GbLsHostOf(handle, index)->gb.sio.pendingSB;
}

int oracle_gbls_remaining_bits(void* handle, int index) {
	return GbLsHostOf(handle, index)->gb.sio.remainingBits;
}

int oracle_gbls_sc(void* handle, int index) {
	return GbLsHostOf(handle, index)->gb.memory.io[GB_REG_SC];
}

int oracle_gbls_node_id(void* handle, int index) {
	return GbLsHostOf(handle, index)->node.id;
}

int oracle_gbls_next_event(void* handle, int index) {
	return GbLsHostOf(handle, index)->node.nextEvent;
}

int oracle_gbls_event_diff(void* handle, int index) {
	return GbLsHostOf(handle, index)->node.eventDiff;
}

int oracle_gbls_transfer_finished(void* handle, int index) {
	return GbLsHostOf(handle, index)->node.transferFinished;
}

int oracle_gbls_cycles_posted(void* handle, int index) {
	return ((struct GbLsOracle*) handle)->cyclesPosted[index];
}

int oracle_gbls_signals(void* handle) {
	return ((struct GbLsOracle*) handle)->signals;
}

int oracle_gbls_waits(void* handle) {
	return ((struct GbLsOracle*) handle)->waits;
}

int oracle_gbls_unloads(void* handle) {
	return ((struct GbLsOracle*) handle)->unloads;
}

void oracle_gbls_write_sb(void* handle, int index, int value) {
	struct GbLsHost* host = GbLsHostOf(handle, index);
	host->gb.memory.io[GB_REG_SB] = value;
	GBSIOWriteSB(&host->gb.sio, value);
}

int oracle_gbls_write_sc(void* handle, int index, int value) {
	struct GbLsHost* host = GbLsHostOf(handle, index);
	host->gb.memory.io[GB_REG_SC] = value;
	GBSIOWriteSC(&host->gb.sio, value);
	return host->gb.memory.io[GB_REG_SC];
}

int oracle_gbls_sb(void* handle, int index) {
	return GbLsHostOf(handle, index)->gb.memory.io[GB_REG_SB];
}

int oracle_gbls_if(void* handle, int index) {
	return GbLsHostOf(handle, index)->gb.memory.io[GB_REG_IF];
}

void oracle_gbls_detach(void* handle, int index) {
	struct GbLsOracle* oracle = handle;
	GBSIOLockstepDetachNode(&oracle->lockstep, &oracle->hosts[index].node);
}

int oracle_gbls_next_delay(void* handle, int index) {
	return mTimingNextEvent(&GbLsHostOf(handle, index)->gb.timing);
}

int oracle_gbls_time(void* handle, int index) {
	return mTimingCurrentTime(&GbLsHostOf(handle, index)->gb.timing);
}

void oracle_gbls_tick(void* handle, int index, int cycles) {
	mTimingTick(&GbLsHostOf(handle, index)->gb.timing, cycles);
}

/* ------------------------------------------------------------------ */
/* GB printer                                                          */
/* ------------------------------------------------------------------ */

struct PrinterOracle {
	struct GB gb;
	struct SM83Core cpu;
	int32_t relativeCycles;
	int32_t nextEvent;
	struct GBPrinter printer;
	int printCount;
	int printHeight;
	uint8_t printData[GB_VIDEO_HORIZONTAL_PIXELS * GB_VIDEO_VERTICAL_PIXELS / 2];
};

static void PrinterPrint(struct GBPrinter* printer, int height, const uint8_t* data) {
	struct PrinterOracle* oracle = (struct PrinterOracle*) ((uint8_t*) printer - offsetof(struct PrinterOracle, printer));
	++oracle->printCount;
	oracle->printHeight = height;
	memcpy(oracle->printData, data, sizeof(oracle->printData));
}

void* oracle_printer_new(void) {
	struct PrinterOracle* oracle = calloc(1, sizeof(*oracle));
	oracle->gb.cpu = &oracle->cpu;
	oracle->gb.sio.p = &oracle->gb;
	mTimingInit(&oracle->gb.timing, &oracle->relativeCycles, &oracle->nextEvent);
	GBSIOInit(&oracle->gb.sio);
	GBPrinterCreate(&oracle->printer);
	oracle->printer.print = PrinterPrint;
	GBSIOSetDriver(&oracle->gb.sio, &oracle->printer.d);
	return oracle;
}

void oracle_printer_free(void* handle) {
	struct PrinterOracle* oracle = handle;
	GBSIOSetDriver(&oracle->gb.sio, NULL);
	free(oracle);
}

int oracle_printer_write(void* handle, int sb, int sc) {
	struct PrinterOracle* oracle = handle;
	GBSIOWriteSB(&oracle->gb.sio, (uint8_t) sb);
	GBSIOWriteSC(&oracle->gb.sio, (uint8_t) sc);
	return oracle->gb.sio.pendingSB;
}

int oracle_printer_pending(void* handle) {
	return ((struct PrinterOracle*) handle)->gb.sio.pendingSB;
}

int oracle_printer_status(void* handle) {
	return ((struct PrinterOracle*) handle)->printer.status;
}

int oracle_printer_checksum(void* handle) {
	return ((struct PrinterOracle*) handle)->printer.checksum;
}

int oracle_printer_command(void* handle) {
	return ((struct PrinterOracle*) handle)->printer.command;
}

int oracle_printer_next(void* handle) {
	return ((struct PrinterOracle*) handle)->printer.next;
}

int oracle_printer_index(void* handle) {
	return (int) ((struct PrinterOracle*) handle)->printer.currentIndex;
}

int oracle_printer_remaining(void* handle) {
	return ((struct PrinterOracle*) handle)->printer.remainingBytes;
}

int oracle_printer_compression(void* handle) {
	return ((struct PrinterOracle*) handle)->printer.compression;
}

int oracle_printer_byte(void* handle) {
	return ((struct PrinterOracle*) handle)->printer.byte;
}

int oracle_printer_print_count(void* handle) {
	return ((struct PrinterOracle*) handle)->printCount;
}

int oracle_printer_print_height(void* handle) {
	return ((struct PrinterOracle*) handle)->printHeight;
}

const uint8_t* oracle_printer_print_data(void* handle) {
	return ((struct PrinterOracle*) handle)->printData;
}

void oracle_printer_done(void* handle) {
	GBPrinterDonePrinting(&((struct PrinterOracle*) handle)->printer);
}
