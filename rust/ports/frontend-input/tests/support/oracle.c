/* Differential oracle for src/platform/sdl/sdl-events.c.
 *
 * The SDL dependency is replaced by tests/support/fake-sdl/SDL.h; the core thread and core
 * callbacks are stubs that record what the event handlers did. Everything below only exercises
 * mSDLInitBindingsGBA, mSDLHandleEvent and the input map.
 */
#include "sdl-events.h"

#include <mgba/core/core.h>
#include <mgba/core/interface.h>
#include <mgba/core/log.h>
#include <mgba/core/thread.h>
#include <mgba/debugger/debugger.h>
#include <mgba/internal/gba/input.h>

#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct OracleObserved {
	int audio_wait;
	int rewinding;
	int fullscreen;
	int window_updated;
	int frame_callback;
	int pause_count;
	int unpause_count;
	int toggle_count;
	int reset_count;
	int load_slot;
	int save_slot;
	int screenshot_count;
	int debugger_count;
	int end_count;
};

struct OracleSdl {
	struct mCore core;
	struct mCoreThread thread;
	struct mCoreThreadInternal impl;
	struct mSDLPlayer player;
	struct mInputMap map;
	struct OracleObserved observed;
	uint32_t keys;
};

static struct OracleSdl* g_current;

static void _addKeys(struct mCore* core, uint32_t keys) {
	(void) core;
	if (g_current) {
		g_current->keys |= keys;
	}
}

static void _clearKeys(struct mCore* core, uint32_t keys) {
	(void) core;
	if (g_current) {
		g_current->keys &= ~keys;
	}
}

void* oracle_sdl_new(void) {
	struct OracleSdl* o = calloc(1, sizeof(*o));
	if (!o) {
		return NULL;
	}
	mInputMapInit(&o->map, &GBAInputInfo);
	mSDLInitBindingsGBA(&o->map);
	o->core.addKeys = _addKeys;
	o->core.clearKeys = _clearKeys;
	o->core.debugger = (struct mDebugger*) o;
	o->thread.core = &o->core;
	o->thread.impl = &o->impl;
	o->player.bindings = &o->map;
	g_current = o;
	return o;
}

void oracle_sdl_free(void* handle) {
	struct OracleSdl* o = handle;
	if (!o) {
		return;
	}
	if (g_current == o) {
		g_current = NULL;
	}
	mInputMapDeinit(&o->map);
	free(o);
}

int oracle_sdl_query_key(void* handle, int input) {
	struct OracleSdl* o = handle;
	return mInputQueryBinding(&o->map, SDL_BINDING_KEY, input);
}

int oracle_sdl_query_controller(void* handle, int input) {
	struct OracleSdl* o = handle;
	return mInputQueryBinding(&o->map, SDL_BINDING_CONTROLLER, input);
}

int oracle_sdl_query_button(void* handle, int input) {
	struct OracleSdl* o = handle;
	return mInputQueryBinding(&o->map, SDL_BINDING_BUTTON, input);
}

int oracle_sdl_map_key(void* handle, int type, int key) {
	struct OracleSdl* o = handle;
	return mInputMapKey(&o->map, (uint32_t) type, key);
}

int oracle_sdl_map_axis(void* handle, int type, int axis, int value) {
	struct OracleSdl* o = handle;
	return mInputMapAxis(&o->map, (uint32_t) type, axis, (int16_t) value);
}

int oracle_sdl_map_hat(void* handle, int type, int hat, int direction) {
	struct OracleSdl* o = handle;
	return mInputMapHat(&o->map, (uint32_t) type, hat, direction);
}

int oracle_sdl_query_axis(void* handle, int type, int axis, int* high, int* low, int* deadHigh,
	int* deadLow) {
	struct OracleSdl* o = handle;
	const struct mInputAxis* description = mInputQueryAxis(&o->map, (uint32_t) type, axis);
	if (!description) {
		return 0;
	}
	if (high) {
		*high = description->highDirection;
	}
	if (low) {
		*low = description->lowDirection;
	}
	if (deadHigh) {
		*deadHigh = description->deadHigh;
	}
	if (deadLow) {
		*deadLow = description->deadLow;
	}
	return 1;
}

int oracle_sdl_query_hat(void* handle, int type, int hat, int* up, int* right, int* down,
	int* left) {
	struct OracleSdl* o = handle;
	struct mInputHatBindings bindings;
	if (!mInputQueryHat(&o->map, (uint32_t) type, hat, &bindings)) {
		return 0;
	}
	if (up) {
		*up = bindings.up;
	}
	if (right) {
		*right = bindings.right;
	}
	if (down) {
		*down = bindings.down;
	}
	if (left) {
		*left = bindings.left;
	}
	return 1;
}

void oracle_sdl_bind_key(void* handle, int type, int key, int input) {
	struct OracleSdl* o = handle;
	mInputBindKey(&o->map, (uint32_t) type, key, input);
}

void oracle_sdl_bind_axis(void* handle, int type, int axis, int high, int low, int deadHigh,
	int deadLow) {
	struct OracleSdl* o = handle;
	struct mInputAxis description = {
		.highDirection = high,
		.lowDirection = low,
		.deadHigh = (int16_t) deadHigh,
		.deadLow = (int16_t) deadLow,
	};
	mInputBindAxis(&o->map, (uint32_t) type, axis, &description);
}

void oracle_sdl_bind_hat(void* handle, int type, int hat, int up, int right, int down, int left) {
	struct OracleSdl* o = handle;
	struct mInputHatBindings bindings = { up, right, down, left };
	mInputBindHat(&o->map, (uint32_t) type, hat, &bindings);
}

static void _reset(void) {
	struct OracleSdl* o = g_current;
	if (!o) {
		return;
	}
	memset(&o->observed, 0, sizeof(o->observed));
	o->thread.frameCallback = NULL;
	o->impl.sync.audioWait = false;
	o->player.fullscreen = 0;
	o->player.windowUpdated = 0;
}

void oracle_sdl_key(void* handle, int keycode, int modifiers, int down) {
	struct OracleSdl* o = handle;
	g_current = o;
	_reset();
	SDL_Event event;
	memset(&event, 0, sizeof(event));
	event.type = down ? SDL_KEYDOWN : SDL_KEYUP;
	event.key.keysym.sym = (SDL_Keycode) keycode;
	event.key.keysym.mod = (SDL_Keymod) modifiers;
	mSDLHandleEvent(&o->thread, &o->player, &event);
}

void oracle_sdl_button(void* handle, int button, int down) {
	struct OracleSdl* o = handle;
	g_current = o;
	_reset();
	SDL_Event event;
	memset(&event, 0, sizeof(event));
	event.type = down ? SDL_CONTROLLERBUTTONDOWN : SDL_CONTROLLERBUTTONUP;
	event.cbutton.button = (uint8_t) button;
	mSDLHandleEvent(&o->thread, &o->player, &event);
}

void oracle_sdl_axis(void* handle, int axis, int value) {
	struct OracleSdl* o = handle;
	g_current = o;
	_reset();
	SDL_Event event;
	memset(&event, 0, sizeof(event));
	event.type = SDL_CONTROLLERAXISMOTION;
	event.caxis.axis = (uint8_t) axis;
	event.caxis.value = (int16_t) value;
	mSDLHandleEvent(&o->thread, &o->player, &event);
}

void oracle_sdl_joystick_axis(void* handle, int axis, int value) {
	struct OracleSdl* o = handle;
	g_current = o;
	_reset();
	SDL_Event event;
	memset(&event, 0, sizeof(event));
	event.type = SDL_JOYAXISMOTION;
	event.jaxis.axis = (uint8_t) axis;
	event.jaxis.value = (int16_t) value;
	mSDLHandleEvent(&o->thread, &o->player, &event);
}

void oracle_sdl_observe(void* handle, struct OracleObserved* out) {
	struct OracleSdl* o = handle;
	*out = o->observed;
	out->audio_wait = o->impl.sync.audioWait;
	out->frame_callback = o->thread.frameCallback != NULL;
	out->fullscreen = o->player.fullscreen;
	out->window_updated = o->player.windowUpdated;
}

uint32_t oracle_sdl_keys(void* handle) {
	struct OracleSdl* o = handle;
	return o->keys;
}

void oracle_sdl_set_keys(void* handle, uint32_t keys) {
	struct OracleSdl* o = handle;
	o->keys = keys;
}

/* Core thread stubs: record the observable side effects of the hotkeys. */
void mCoreThreadInterrupt(struct mCoreThread* threadContext) {
	(void) threadContext;
}

void mCoreThreadContinue(struct mCoreThread* threadContext) {
	(void) threadContext;
}

void mCoreThreadPause(struct mCoreThread* threadContext) {
	(void) threadContext;
	if (g_current) {
		++g_current->observed.pause_count;
	}
}

void mCoreThreadUnpause(struct mCoreThread* threadContext) {
	(void) threadContext;
	if (g_current) {
		++g_current->observed.unpause_count;
	}
}

void mCoreThreadPauseFromThread(struct mCoreThread* threadContext) {
	(void) threadContext;
}

void mCoreThreadTogglePause(struct mCoreThread* threadContext) {
	(void) threadContext;
	if (g_current) {
		++g_current->observed.toggle_count;
	}
}

void mCoreThreadReset(struct mCoreThread* threadContext) {
	(void) threadContext;
	if (g_current) {
		++g_current->observed.reset_count;
	}
}

void mCoreThreadEnd(struct mCoreThread* threadContext) {
	(void) threadContext;
	if (g_current) {
		++g_current->observed.end_count;
	}
}

void mCoreThreadSetRewinding(struct mCoreThread* threadContext, bool rewinding) {
	(void) threadContext;
	if (g_current) {
		g_current->observed.rewinding = rewinding;
	}
}

bool mCoreSaveState(struct mCore* core, int slot, int flags) {
	(void) core;
	(void) flags;
	if (g_current) {
		g_current->observed.save_slot = slot;
	}
	return true;
}

bool mCoreLoadState(struct mCore* core, int slot, int flags) {
	(void) core;
	(void) flags;
	if (g_current) {
		g_current->observed.load_slot = slot;
	}
	return true;
}

void mCoreTakeScreenshot(struct mCore* core) {
	(void) core;
	if (g_current) {
		++g_current->observed.screenshot_count;
	}
}

void mDebuggerEnter(struct mDebugger* debugger, enum mDebuggerEntryReason reason,
	struct mDebuggerEntryInfo* info) {
	(void) debugger;
	(void) reason;
	(void) info;
	if (g_current) {
		++g_current->observed.debugger_count;
	}
}

void mCoreConfigDirectory(char* out, size_t outLength) {
	if (out && outLength) {
		out[0] = '\0';
	}
}

int mLogGenerateCategory(const char* name, const char* id) {
	(void) name;
	(void) id;
	return 0;
}

void mRumbleIntegratorInit(struct mRumbleIntegrator* rumble) {
	(void) rumble;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}
