/* Test oracle for src/core/thread.c.
 *
 * The real thread.c is linked against a deterministic fake core. Run loops are gated: the
 * core thread blocks inside its run loop until the test grants permits, which makes every
 * scenario reproducible instead of depending on scheduler timing.
 */

#include <mgba/core/thread.h>

#include <mgba/core/core.h>
#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/rewind.h>
#include <mgba/core/sync.h>
#include <mgba-util/threading.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define ORACLE_CONTAINER_OF(ptr, type, member) \
	((type*) ((uintptr_t) (ptr) - offsetof(type, member)))

enum OracleEvent {
	ORACLE_START = 1,
	ORACLE_RESET_CALLBACK,
	ORACLE_CLEAN,
	ORACLE_FRAME_CALLBACK,
	ORACLE_SLEEP_CALLBACK,
	ORACLE_PAUSE_CALLBACK,
	ORACLE_UNPAUSE_CALLBACK,
	ORACLE_CORE_RESET,
	ORACLE_RUN_ENTER,
	ORACLE_FRAME_START,
	ORACLE_FRAME_END,
	ORACLE_LOG_FATAL,
};

enum { ORACLE_MAX_EVENTS = 8192 };

struct OracleThread {
	struct mCoreThread thread;
	struct mCore core;
	struct mCoreCallbacks callbacks;
	struct mCoreSync* sync;
	struct mLogger delegate;

	Mutex mutex;
	Condition cond;
	Mutex eventMutex;
	int gateEnabled;
	int permits;
	int stop;
	int entered;

	int frames;
	int resets;
	int runEntries;

	int restoreResult;
	int postFrameAt;
	int postEntered;
	int crashAt;
	int shutdownAt;
	int waitAt;
	int pauseAt;
	int logAt;

	int events[ORACLE_MAX_EVENTS];
	int eventCount;
};

static void _push(struct OracleThread* o, int event) {
	MutexLock(&o->eventMutex);
	if (o->eventCount < ORACLE_MAX_EVENTS) {
		o->events[o->eventCount++] = event;
	}
	MutexUnlock(&o->eventMutex);
}

static void _gateWait(struct OracleThread* o) {
	MutexLock(&o->mutex);
	++o->entered;
	ConditionWake(&o->cond);
	while (!o->stop && o->gateEnabled && o->permits <= 0) {
		ConditionWait(&o->cond, &o->mutex);
	}
	if (o->stop) {
		MutexUnlock(&o->mutex);
		return;
	}
	if (o->gateEnabled && o->permits > 0) {
		--o->permits;
	}
	MutexUnlock(&o->mutex);
}

static void _callbackStart(struct mCoreThread* thread) {
	_push(thread->userData, ORACLE_START);
}

static void _callbackReset(struct mCoreThread* thread) {
	_push(thread->userData, ORACLE_RESET_CALLBACK);
}

static void _callbackClean(struct mCoreThread* thread) {
	_push(thread->userData, ORACLE_CLEAN);
}

static void _callbackFrame(struct mCoreThread* thread) {
	_push(thread->userData, ORACLE_FRAME_CALLBACK);
}

static void _callbackSleep(struct mCoreThread* thread) {
	_push(thread->userData, ORACLE_SLEEP_CALLBACK);
}

static void _callbackPause(struct mCoreThread* thread) {
	_push(thread->userData, ORACLE_PAUSE_CALLBACK);
}

static void _callbackUnpause(struct mCoreThread* thread) {
	_push(thread->userData, ORACLE_UNPAUSE_CALLBACK);
}

static void _coreLog(struct mLogger* logger, int category, enum mLogLevel level, const char* format, va_list args) {
	(void) category;
	(void) format;
	(void) args;
	struct OracleThread* o = ORACLE_CONTAINER_OF(logger, struct OracleThread, delegate);
	if (level == mLOG_FATAL) {
		_push(o, ORACLE_LOG_FATAL);
	}
}

static void _fakeSetSync(struct mCore* core, struct mCoreSync* sync) {
	struct OracleThread* o = ORACLE_CONTAINER_OF(core, struct OracleThread, core);
	o->sync = sync;
}

static void _fakeAddCoreCallbacks(struct mCore* core, const struct mCoreCallbacks* callbacks) {
	struct OracleThread* o = ORACLE_CONTAINER_OF(core, struct OracleThread, core);
	o->callbacks = *callbacks;
}

static void _fakeClearCoreCallbacks(struct mCore* core) {
	struct OracleThread* o = ORACLE_CONTAINER_OF(core, struct OracleThread, core);
	memset(&o->callbacks, 0, sizeof(o->callbacks));
}

static void _fakeReset(struct mCore* core) {
	struct OracleThread* o = ORACLE_CONTAINER_OF(core, struct OracleThread, core);
	MutexLock(&o->eventMutex);
	++o->resets;
	MutexUnlock(&o->eventMutex);
	_push(o, ORACLE_CORE_RESET);
}

static struct mAudioBuffer* _fakeGetAudioBuffer(struct mCore* core) {
	(void) core;
	return NULL;
}

static void _fakeRunLoop(struct mCore* core) {
	struct OracleThread* o = ORACLE_CONTAINER_OF(core, struct OracleThread, core);
	MutexLock(&o->eventMutex);
	++o->runEntries;
	MutexUnlock(&o->eventMutex);
	_push(o, ORACLE_RUN_ENTER);
	_gateWait(o);
	if (o->stop) {
		return;
	}

	_push(o, ORACLE_FRAME_START);
	if (o->callbacks.videoFrameStarted) {
		o->callbacks.videoFrameStarted(o->callbacks.context);
	}
	MutexLock(&o->eventMutex);
	++o->frames;
	MutexUnlock(&o->eventMutex);
	if (o->callbacks.videoFrameEnded) {
		o->callbacks.videoFrameEnded(o->callbacks.context);
	}
	_push(o, ORACLE_FRAME_END);

	if (o->postFrameAt > 0 && o->frames == o->postFrameAt && o->sync) {
		MutexLock(&o->mutex);
		o->postEntered = 1;
		ConditionWake(&o->cond);
		MutexUnlock(&o->mutex);
		mCoreSyncPostFrame(o->sync);
		MutexLock(&o->mutex);
		o->postEntered = 0;
		MutexUnlock(&o->mutex);
	}

	if (o->pauseAt > 0 && o->frames == o->pauseAt) {
		mCoreThreadPauseFromThread(&o->thread);
	}
	if (o->waitAt > 0 && o->frames == o->waitAt) {
		if (o->callbacks.sleep) {
			o->callbacks.sleep(o->callbacks.context);
		}
		mCoreThreadWaitFromThread(&o->thread);
	}
	if (o->crashAt > 0 && o->frames == o->crashAt) {
		if (o->callbacks.coreCrashed) {
			o->callbacks.coreCrashed(o->callbacks.context);
		}
	}
	if (o->logAt > 0 && o->frames == o->logAt) {
		struct mLogger* logger = &o->thread.logger.d;
		va_list args;
		memset(&args, 0, sizeof(args));
		logger->log(logger, 0, mLOG_FATAL, "fatal", args);
	}
	if (o->shutdownAt > 0 && o->frames == o->shutdownAt) {
		if (o->callbacks.shutdown) {
			o->callbacks.shutdown(o->callbacks.context);
		}
	}
}

void* oracle_thread_new(int gateEnabled) {
	struct OracleThread* o = calloc(1, sizeof(*o));
	o->gateEnabled = gateEnabled;
	o->restoreResult = 1;

	MutexInit(&o->mutex);
	ConditionInit(&o->cond);
	MutexInit(&o->eventMutex);

	o->core.setSync = _fakeSetSync;
	o->core.addCoreCallbacks = _fakeAddCoreCallbacks;
	o->core.clearCoreCallbacks = _fakeClearCoreCallbacks;
	o->core.reset = _fakeReset;
	o->core.runLoop = _fakeRunLoop;
	o->core.getAudioBuffer = _fakeGetAudioBuffer;

	o->thread.core = &o->core;
	o->thread.userData = o;
	o->thread.startCallback = _callbackStart;
	o->thread.resetCallback = _callbackReset;
	o->thread.cleanCallback = _callbackClean;
	o->thread.frameCallback = _callbackFrame;
	o->thread.sleepCallback = _callbackSleep;
	o->thread.pauseCallback = _callbackPause;
	o->thread.unpauseCallback = _callbackUnpause;
	o->delegate.log = _coreLog;
	o->delegate.filter = NULL;
	o->thread.logger.logger = &o->delegate;
	o->thread.logger.d.log = NULL;
	o->thread.logger.d.filter = NULL;
	return o;
}

void oracle_thread_free(void* context) {
	struct OracleThread* o = context;
	if (!o) {
		return;
	}
	MutexDeinit(&o->mutex);
	ConditionDeinit(&o->cond);
	MutexDeinit(&o->eventMutex);
	free(o);
}

void oracle_set_opts(void* context, int audioSync, int videoSync, float fpsTarget,
	int rewindEnable, int rewindCapacity, int rewindInterval) {
	struct OracleThread* o = context;
	o->core.opts.audioSync = audioSync;
	o->core.opts.videoSync = videoSync;
	o->core.opts.fpsTarget = fpsTarget;
	o->core.opts.rewindEnable = rewindEnable;
	o->core.opts.rewindBufferCapacity = rewindCapacity;
	o->core.opts.rewindBufferInterval = rewindInterval;
}

void oracle_set_rewind_restore_result(void* context, int result) {
	((struct OracleThread*) context)->restoreResult = result;
}

void oracle_set_post_frame(void* context, int at) {
	((struct OracleThread*) context)->postFrameAt = at;
}

int oracle_wait_post_frame(void* context, int timeoutMs) {
	struct OracleThread* o = context;
	int elapsed = 0;
	MutexLock(&o->mutex);
	while (!o->postEntered) {
		if (elapsed >= timeoutMs) {
			MutexUnlock(&o->mutex);
			return 0;
		}
		ConditionWaitTimed(&o->cond, &o->mutex, 1);
		++elapsed;
	}
	MutexUnlock(&o->mutex);
	return 1;
}

void oracle_set_auto(void* context, int crashAt, int shutdownAt, int waitAt, int pauseAt, int logAt) {
	struct OracleThread* o = context;
	o->crashAt = crashAt;
	o->shutdownAt = shutdownAt;
	o->waitAt = waitAt;
	o->pauseAt = pauseAt;
	o->logAt = logAt;
}

void oracle_gate_set(void* context, int permits) {
	struct OracleThread* o = context;
	MutexLock(&o->mutex);
	o->permits = permits;
	ConditionWake(&o->cond);
	MutexUnlock(&o->mutex);
}

void oracle_gate_stop(void* context) {
	struct OracleThread* o = context;
	MutexLock(&o->mutex);
	o->stop = 1;
	ConditionWake(&o->cond);
	MutexUnlock(&o->mutex);
}

int oracle_wait_entered(void* context, int count, int timeoutMs) {
	struct OracleThread* o = context;
	int elapsed = 0;
	MutexLock(&o->mutex);
	while (o->entered < count) {
		if (elapsed >= timeoutMs) {
			MutexUnlock(&o->mutex);
			return 0;
		}
		ConditionWaitTimed(&o->cond, &o->mutex, 1);
		++elapsed;
	}
	MutexUnlock(&o->mutex);
	return 1;
}

int oracle_state(void* context) {
	struct OracleThread* o = context;
	if (!o->thread.impl) {
		return -2;
	}
	MutexLock(&o->thread.impl->stateMutex);
	int state = (int) o->thread.impl->state;
	MutexUnlock(&o->thread.impl->stateMutex);
	return state;
}

int oracle_frames(void* context) {
	struct OracleThread* o = context;
	MutexLock(&o->eventMutex);
	int value = o->frames;
	MutexUnlock(&o->eventMutex);
	return value;
}

int oracle_resets(void* context) {
	struct OracleThread* o = context;
	MutexLock(&o->eventMutex);
	int value = o->resets;
	MutexUnlock(&o->eventMutex);
	return value;
}

int oracle_run_entries(void* context) {
	struct OracleThread* o = context;
	MutexLock(&o->eventMutex);
	int value = o->runEntries;
	MutexUnlock(&o->eventMutex);
	return value;
}

int oracle_events(void* context) {
	struct OracleThread* o = context;
	MutexLock(&o->eventMutex);
	int value = o->eventCount;
	MutexUnlock(&o->eventMutex);
	return value;
}

int oracle_event_at(void* context, int index) {
	struct OracleThread* o = context;
	MutexLock(&o->eventMutex);
	int value = (index < 0 || index >= o->eventCount) ? 0 : o->events[index];
	MutexUnlock(&o->eventMutex);
	return value;
}

int oracle_start(void* context) {
	return mCoreThreadStart(&((struct OracleThread*) context)->thread);
}

int oracle_has_started(void* context) {
	return mCoreThreadHasStarted(&((struct OracleThread*) context)->thread);
}

int oracle_has_exited(void* context) {
	return mCoreThreadHasExited(&((struct OracleThread*) context)->thread);
}

int oracle_has_crashed(void* context) {
	return mCoreThreadHasCrashed(&((struct OracleThread*) context)->thread);
}

int oracle_is_active(void* context) {
	return mCoreThreadIsActive(&((struct OracleThread*) context)->thread);
}

int oracle_is_paused(void* context) {
	return mCoreThreadIsPaused(&((struct OracleThread*) context)->thread);
}

void oracle_pause(void* context) {
	mCoreThreadPause(&((struct OracleThread*) context)->thread);
}

void oracle_unpause(void* context) {
	mCoreThreadUnpause(&((struct OracleThread*) context)->thread);
}

void oracle_toggle_pause(void* context) {
	mCoreThreadTogglePause(&((struct OracleThread*) context)->thread);
}

void oracle_pause_from_thread(void* context) {
	mCoreThreadPauseFromThread(&((struct OracleThread*) context)->thread);
}

void oracle_wait_from_thread(void* context) {
	mCoreThreadWaitFromThread(&((struct OracleThread*) context)->thread);
}

void oracle_stop_waiting(void* context) {
	mCoreThreadStopWaiting(&((struct OracleThread*) context)->thread);
}

void oracle_reset(void* context) {
	mCoreThreadReset(&((struct OracleThread*) context)->thread);
}

void oracle_end(void* context) {
	mCoreThreadEnd(&((struct OracleThread*) context)->thread);
}

void oracle_join(void* context) {
	mCoreThreadJoin(&((struct OracleThread*) context)->thread);
}

void oracle_mark_crashed(void* context) {
	mCoreThreadMarkCrashed(&((struct OracleThread*) context)->thread);
}

void oracle_clear_crashed(void* context) {
	mCoreThreadClearCrashed(&((struct OracleThread*) context)->thread);
}

void oracle_interrupt(void* context) {
	mCoreThreadInterrupt(&((struct OracleThread*) context)->thread);
}

void oracle_interrupt_from_thread(void* context) {
	mCoreThreadInterruptFromThread(&((struct OracleThread*) context)->thread);
}

void oracle_continue(void* context) {
	mCoreThreadContinue(&((struct OracleThread*) context)->thread);
}

void oracle_set_rewinding(void* context, int rewinding) {
	mCoreThreadSetRewinding(&((struct OracleThread*) context)->thread, rewinding);
}

int oracle_sync_video_wait(void* context) {
	struct OracleThread* o = context;
	return o->sync ? o->sync->videoFrameWait : -1;
}

int oracle_sync_audio_wait(void* context) {
	struct OracleThread* o = context;
	return o->sync ? o->sync->audioWait : -1;
}

/* --- Stubs for the pieces of the core outside this unit. --- */

void mLogSetThreadLogger(struct mLogger* logger) {
	(void) logger;
}

struct mLogger* mLogGetThreadLogger(void) {
	return NULL;
}

void mLogFilterInit(struct mLogFilter* filter) {
	memset(filter, 0, sizeof(*filter));
}

void mLogFilterDeinit(struct mLogFilter* filter) {
	(void) filter;
}

void mLogFilterLoad(struct mLogFilter* filter, const struct mCoreConfig* config) {
	(void) filter;
	(void) config;
}

const char* mLogCategoryName(int category) {
	static char name[32];
	snprintf(name, sizeof(name), "category-%d", category);
	return name;
}

void mCoreRewindContextInit(struct mCoreRewindContext* rewind, size_t entries, bool onThread) {
	(void) rewind;
	(void) entries;
	(void) onThread;
}

void mCoreRewindContextDeinit(struct mCoreRewindContext* rewind) {
	(void) rewind;
}

void mCoreRewindAppend(struct mCoreRewindContext* rewind, struct mCore* core) {
	(void) rewind;
	(void) core;
}

bool mCoreRewindRestore(struct mCoreRewindContext* rewind, struct mCore* core, unsigned count) {
	(void) rewind;
	(void) count;
	struct OracleThread* o = ORACLE_CONTAINER_OF(core, struct OracleThread, core);
	return o->restoreResult != 0;
}
