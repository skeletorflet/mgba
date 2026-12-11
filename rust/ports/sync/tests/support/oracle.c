/* Test oracle for the core sync and lockstep ports.
 *
 * sync.c and lockstep.c are the real C implementations. This file only provides allocation
 * (the C structs are normally embedded in mCoreThreadInternal) and thin accessors for fields
 * that C callers read directly.
 *
 * The mutexes/conditions in mCoreSync are initialised with the platform primitives, and
 * lockstep.c is compiled with DISABLE_THREADING in a separate archive, so the mLockstep state
 * and mLockstepUser callback contract here are exactly the ones the C library uses on every
 * build. The omitted mLockstepThreadUser adapter only forwards to the core thread scheduler.
 */

#include <mgba/core/config.h>
#include <mgba/core/lockstep.h>
#include <mgba/core/sync.h>
#include <mgba-util/audio-buffer.h>

#include <limits.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* --- CoreSync ------------------------------------------------------------------------- */

static struct mCoreSync* _sync(void* p) {
	return (struct mCoreSync*) p;
}

void* oracle_sync_new(void) {
	struct mCoreSync* sync = calloc(1, sizeof(*sync));
	MutexInit(&sync->videoFrameMutex);
	ConditionInit(&sync->videoFrameAvailableCond);
	ConditionInit(&sync->videoFrameRequiredCond);
	MutexInit(&sync->audioBufferMutex);
	ConditionInit(&sync->audioRequiredCond);
	return sync;
}

void oracle_sync_free(void* p) {
	struct mCoreSync* sync = _sync(p);
	if (!sync) {
		return;
	}
	MutexDeinit(&sync->videoFrameMutex);
	ConditionDeinit(&sync->videoFrameAvailableCond);
	ConditionDeinit(&sync->videoFrameRequiredCond);
	MutexDeinit(&sync->audioBufferMutex);
	ConditionDeinit(&sync->audioRequiredCond);
	free(sync);
}

void oracle_sync_load_core_opts(void* p, int audioSync, int videoSync, float fpsTarget) {
	struct mCoreOptions opts;
	memset(&opts, 0, sizeof(opts));
	opts.audioSync = audioSync != 0;
	opts.videoSync = videoSync != 0;
	opts.fpsTarget = fpsTarget;
	mCoreSyncLoadCoreOpts(_sync(p), &opts);
}

int oracle_sync_pending(void* p) {
	struct mCoreSync* sync = _sync(p);
	MutexLock(&sync->videoFrameMutex);
	int pending = sync->videoFramePending;
	MutexUnlock(&sync->videoFrameMutex);
	return pending;
}

void oracle_sync_set_pending(void* p, int pending) {
	struct mCoreSync* sync = _sync(p);
	MutexLock(&sync->videoFrameMutex);
	sync->videoFramePending = pending;
	MutexUnlock(&sync->videoFrameMutex);
}

int oracle_sync_video_wait(void* p) {
	struct mCoreSync* sync = _sync(p);
	MutexLock(&sync->videoFrameMutex);
	int wait = sync->videoFrameWait;
	MutexUnlock(&sync->videoFrameMutex);
	return wait;
}

void oracle_sync_set_video_wait(void* p, int wait) {
	struct mCoreSync* sync = _sync(p);
	MutexLock(&sync->videoFrameMutex);
	sync->videoFrameWait = wait != 0;
	MutexUnlock(&sync->videoFrameMutex);
}

int oracle_sync_audio_wait(void* p) {
	struct mCoreSync* sync = _sync(p);
	MutexLock(&sync->audioBufferMutex);
	int wait = sync->audioWait;
	MutexUnlock(&sync->audioBufferMutex);
	return wait;
}

void oracle_sync_set_audio_wait(void* p, int wait) {
	struct mCoreSync* sync = _sync(p);
	MutexLock(&sync->audioBufferMutex);
	sync->audioWait = wait != 0;
	MutexUnlock(&sync->audioBufferMutex);
}

size_t oracle_sync_audio_high_water(void* p) {
	struct mCoreSync* sync = _sync(p);
	MutexLock(&sync->audioBufferMutex);
	size_t highWater = sync->audioHighWater;
	MutexUnlock(&sync->audioBufferMutex);
	return highWater;
}

void oracle_sync_set_audio_high_water(void* p, size_t highWater) {
	struct mCoreSync* sync = _sync(p);
	MutexLock(&sync->audioBufferMutex);
	sync->audioHighWater = highWater;
	MutexUnlock(&sync->audioBufferMutex);
}

float oracle_sync_fps_target(void* p) {
	return _sync(p)->fpsTarget;
}

void oracle_sync_set_fps_target(void* p, float fpsTarget) {
	_sync(p)->fpsTarget = fpsTarget;
}

void oracle_sync_post_frame(void* p) {
	mCoreSyncPostFrame(_sync(p));
}

void oracle_sync_force_frame(void* p) {
	mCoreSyncForceFrame(_sync(p));
}

int oracle_sync_wait_frame_start(void* p) {
	return mCoreSyncWaitFrameStart(_sync(p)) != 0;
}

void oracle_sync_wait_frame_end(void* p) {
	mCoreSyncWaitFrameEnd(_sync(p));
}

void oracle_sync_set_video_sync(void* p, int wait) {
	mCoreSyncSetVideoSync(_sync(p), wait != 0);
}

void oracle_sync_lock_audio(void* p) {
	mCoreSyncLockAudio(_sync(p));
}

void oracle_sync_unlock_audio(void* p) {
	mCoreSyncUnlockAudio(_sync(p));
}

void oracle_sync_consume_audio(void* p) {
	mCoreSyncConsumeAudio(_sync(p));
}

int oracle_sync_produce_audio(void* p, void* buffer) {
	return mCoreSyncProduceAudio(_sync(p), (const struct mAudioBuffer*) buffer) != 0;
}

/* --- mAudioBuffer ---------------------------------------------------------------------- */

void* oracle_audio_new(size_t capacity, unsigned channels) {
	struct mAudioBuffer* buffer = malloc(sizeof(*buffer));
	mAudioBufferInit(buffer, capacity, channels);
	return buffer;
}

void oracle_audio_free(void* p) {
	struct mAudioBuffer* buffer = p;
	if (!buffer) {
		return;
	}
	mAudioBufferDeinit(buffer);
	free(buffer);
}

size_t oracle_audio_capacity(void* p) {
	return mAudioBufferCapacity((const struct mAudioBuffer*) p);
}

size_t oracle_audio_available(void* p) {
	return mAudioBufferAvailable((const struct mAudioBuffer*) p);
}

size_t oracle_audio_write(void* p, const int16_t* samples, size_t frames) {
	return mAudioBufferWrite((struct mAudioBuffer*) p, samples, frames);
}

size_t oracle_audio_read(void* p, int16_t* samples, size_t frames) {
	return mAudioBufferRead((struct mAudioBuffer*) p, samples, frames);
}

/* --- mLockstep ------------------------------------------------------------------------- */

struct OracleLockstepOps {
	int locks;
	int unlocks;
	int signals;
	int waits;
	int adds;
	int uses;
	int unused;
	int unloads;
	int signalResult;
	int waitResult;
	int32_t useResult;
	int32_t unusedResult;
	unsigned lastMask;
	int lastId;
	int32_t lastCycles;
};

struct OracleLockstep {
	struct mLockstep d;
	struct OracleLockstepOps ops;
	int hasCallbacks;
};

static struct OracleLockstep* _lockstep(void* p) {
	return (struct OracleLockstep*) p;
}

void* oracle_lockstep_new(void) {
	struct OracleLockstep* lockstep = calloc(1, sizeof(*lockstep));
	mLockstepInit(&lockstep->d);
	return lockstep;
}

void oracle_lockstep_free(void* p) {
	if (!p) {
		return;
	}
	mLockstepDeinit(&_lockstep(p)->d);
	free(p);
}

int oracle_lockstep_attached(void* p) {
	return _lockstep(p)->d.attached;
}

int oracle_lockstep_phase(void* p) {
	return _lockstep(p)->d.transferActive;
}

void oracle_lockstep_set(void* p, int attached, int phase, int32_t cycles) {
	struct mLockstep* lockstep = &_lockstep(p)->d;
	lockstep->attached = attached;
	lockstep->transferActive = (enum mLockstepPhase) phase;
	lockstep->transferCycles = cycles;
}

int32_t oracle_lockstep_cycles(void* p) {
	return _lockstep(p)->d.transferCycles;
}

int oracle_lockstep_transfer_id(void* p) {
#ifndef NDEBUG
	return _lockstep(p)->d.transferId;
#else
	return 0;
#endif
}

int oracle_lockstep_phase_constant(int index) {
	switch (index) {
	case 0:
		return TRANSFER_IDLE;
	case 1:
		return TRANSFER_STARTING;
	case 2:
		return TRANSFER_STARTED;
	case 3:
		return TRANSFER_FINISHING;
	case 4:
		return TRANSFER_FINISHED;
	default:
		return -1;
	}
}

static void _opsLock(struct mLockstep* lockstep) {
	++((struct OracleLockstepOps*) lockstep->context)->locks;
}

static void _opsUnlock(struct mLockstep* lockstep) {
	++((struct OracleLockstepOps*) lockstep->context)->unlocks;
}

static bool _opsSignal(struct mLockstep* lockstep, unsigned mask) {
	struct OracleLockstepOps* ops = lockstep->context;
	++ops->signals;
	ops->lastMask = mask;
	return ops->signalResult != 0;
}

static bool _opsWait(struct mLockstep* lockstep, unsigned mask) {
	struct OracleLockstepOps* ops = lockstep->context;
	++ops->waits;
	ops->lastMask = mask;
	return ops->waitResult != 0;
}

static void _opsAddCycles(struct mLockstep* lockstep, int id, int32_t cycles) {
	struct OracleLockstepOps* ops = lockstep->context;
	++ops->adds;
	ops->lastId = id;
	ops->lastCycles = cycles;
}

static int32_t _opsUseCycles(struct mLockstep* lockstep, int id, int32_t cycles) {
	struct OracleLockstepOps* ops = lockstep->context;
	++ops->uses;
	ops->lastId = id;
	ops->lastCycles = cycles;
	return ops->useResult;
}

static int32_t _opsUnusedCycles(struct mLockstep* lockstep, int id) {
	struct OracleLockstepOps* ops = lockstep->context;
	++ops->unused;
	ops->lastId = id;
	return ops->unusedResult;
}

static void _opsUnload(struct mLockstep* lockstep, int id) {
	struct OracleLockstepOps* ops = lockstep->context;
	++ops->unloads;
	ops->lastId = id;
}

void* oracle_lockstep_ops_new(int signalResult, int waitResult, int32_t useResult, int32_t unusedResult) {
	struct OracleLockstep* lockstep = oracle_lockstep_new();
	struct OracleLockstepOps* ops = &lockstep->ops;
	lockstep->hasCallbacks = 1;
	lockstep->d.context = ops;
	lockstep->d.lock = _opsLock;
	lockstep->d.unlock = _opsUnlock;
	lockstep->d.signal = _opsSignal;
	lockstep->d.wait = _opsWait;
	lockstep->d.addCycles = _opsAddCycles;
	lockstep->d.useCycles = _opsUseCycles;
	lockstep->d.unusedCycles = _opsUnusedCycles;
	lockstep->d.unload = _opsUnload;
	ops->signalResult = signalResult;
	ops->waitResult = waitResult;
	ops->useResult = useResult;
	ops->unusedResult = unusedResult;
	return lockstep;
}

void oracle_lockstep_lock(void* p) {
	mLockstepLock(&_lockstep(p)->d);
}

void oracle_lockstep_unlock(void* p) {
	mLockstepUnlock(&_lockstep(p)->d);
}

int oracle_lockstep_signal(void* p, unsigned mask) {
	return _lockstep(p)->d.signal(&_lockstep(p)->d, mask) != 0;
}

int oracle_lockstep_wait(void* p, unsigned mask) {
	return _lockstep(p)->d.wait(&_lockstep(p)->d, mask) != 0;
}

void oracle_lockstep_add_cycles(void* p, int id, int32_t cycles) {
	_lockstep(p)->d.addCycles(&_lockstep(p)->d, id, cycles);
}

int32_t oracle_lockstep_use_cycles(void* p, int id, int32_t cycles) {
	return _lockstep(p)->d.useCycles(&_lockstep(p)->d, id, cycles);
}

int32_t oracle_lockstep_unused_cycles(void* p, int id) {
	return _lockstep(p)->d.unusedCycles(&_lockstep(p)->d, id);
}

void oracle_lockstep_unload(void* p, int id) {
	_lockstep(p)->d.unload(&_lockstep(p)->d, id);
}

int oracle_lockstep_ops_locks(void* p) {
	return _lockstep(p)->ops.locks;
}

int oracle_lockstep_ops_unlocks(void* p) {
	return _lockstep(p)->ops.unlocks;
}

int oracle_lockstep_ops_signals(void* p) {
	return _lockstep(p)->ops.signals;
}

int oracle_lockstep_ops_waits(void* p) {
	return _lockstep(p)->ops.waits;
}

int oracle_lockstep_ops_adds(void* p) {
	return _lockstep(p)->ops.adds;
}

int oracle_lockstep_ops_uses(void* p) {
	return _lockstep(p)->ops.uses;
}

int oracle_lockstep_ops_unused(void* p) {
	return _lockstep(p)->ops.unused;
}

int oracle_lockstep_ops_unloads(void* p) {
	return _lockstep(p)->ops.unloads;
}

unsigned oracle_lockstep_ops_last_mask(void* p) {
	return _lockstep(p)->ops.lastMask;
}

int oracle_lockstep_ops_last_id(void* p) {
	return _lockstep(p)->ops.lastId;
}

int32_t oracle_lockstep_ops_last_cycles(void* p) {
	return _lockstep(p)->ops.lastCycles;
}

/* --- mLockstepUser --------------------------------------------------------------------- */

struct OracleUser {
	struct mLockstepUser d;
	int sleeps;
	int wakes;
	int requestedCalls;
	int changedCalls;
	int requestedId;
	int lastChangedId;
};

static struct OracleUser* _user(void* p) {
	return (struct OracleUser*) p;
}

static void _userSleep(struct mLockstepUser* user) {
	++((struct OracleUser*) user)->sleeps;
}

static void _userWake(struct mLockstepUser* user) {
	++((struct OracleUser*) user)->wakes;
}

static int _userRequestedId(struct mLockstepUser* user) {
	struct OracleUser* self = (struct OracleUser*) user;
	++self->requestedCalls;
	return self->requestedId;
}

static void _userPlayerIdChanged(struct mLockstepUser* user, int id) {
	struct OracleUser* self = (struct OracleUser*) user;
	++self->changedCalls;
	self->lastChangedId = id;
}

void* oracle_user_new(int hasRequestedId, int requestedId) {
	struct OracleUser* user = calloc(1, sizeof(*user));
	user->d.sleep = _userSleep;
	user->d.wake = _userWake;
	user->d.playerIdChanged = _userPlayerIdChanged;
	if (hasRequestedId) {
		user->d.requestedId = _userRequestedId;
	}
	user->requestedId = requestedId;
	return user;
}

void oracle_user_free(void* p) {
	free(p);
}

void oracle_user_sleep(void* p) {
	_user(p)->d.sleep(&_user(p)->d);
}

void oracle_user_wake(void* p) {
	_user(p)->d.wake(&_user(p)->d);
}

int oracle_user_requested_id(void* p) {
	struct OracleUser* user = _user(p);
	if (!user->d.requestedId) {
		return INT_MIN;
	}
	return user->d.requestedId(&user->d);
}

void oracle_user_player_id_changed(void* p, int id) {
	struct OracleUser* user = _user(p);
	if (user->d.playerIdChanged) {
		user->d.playerIdChanged(&user->d, id);
	}
}

int oracle_user_sleeps(void* p) {
	return _user(p)->sleeps;
}

int oracle_user_wakes(void* p) {
	return _user(p)->wakes;
}

int oracle_user_requested_calls(void* p) {
	return _user(p)->requestedCalls;
}

int oracle_user_changed_calls(void* p) {
	return _user(p)->changedCalls;
}

int oracle_user_last_changed_id(void* p) {
	return _user(p)->lastChangedId;
}
