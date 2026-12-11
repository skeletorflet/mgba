#include <mgba/core/cheats.h>
#include <mgba/core/config.h>
#include <mgba/core/core.h>
#include <mgba/core/input.h>
#include <mgba/core/log.h>
#include <mgba/core/version.h>
#include <mgba/gba/interface.h>
#include <mgba/internal/gba/cheats.h>
#include <mgba-util/gui.h>
#include <mgba-util/gui/menu.h>
#include <mgba-util/string.h>
#include <mgba-util/vfs.h>

#include "feature/gui/gui-runner.h"
#include "feature/gui/remap.h"

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/*
 * The GUI code drives menus, file pickers and the emulator core through callbacks. The
 * oracle scripts those callbacks instead of drawing anything: every menu is captured, and
 * the script says which item to accept (or which submenu to inspect) on each call.
 */

DEFINE_VECTOR(GUIMenuItemList, struct GUIMenuItem);

#define ORACLE_MAX_STEPS 64
#define ORACLE_STEP_LEN 192
#define ORACLE_MAX_SNAPSHOTS 64
#define ORACLE_MAX_ITEMS 80
#define ORACLE_SNAP_TEXT 16384
#define ORACLE_ITEM_TITLE 192
#define ORACLE_ITEM_TEXT 1024

#define FS '\x1f'
#define VS '\x1e'

struct OracleSnapItem {
	char title[ORACLE_ITEM_TITLE];
	unsigned state;
	unsigned nStates;
	int dataType;
	unsigned dataU;
	int dataI;
	char dataS[ORACLE_ITEM_TITLE];
	char valid[ORACLE_ITEM_TEXT];
};

struct OracleSnapshot {
	int count;
	char text[ORACLE_SNAP_TEXT];
};

static struct OracleSnapshot _snapshots[ORACLE_MAX_SNAPSHOTS];
static int _nSnapshots;

static char _steps[ORACLE_MAX_STEPS][ORACLE_STEP_LEN];
static int _nSteps;
static int _step;
static char _keyboard[ORACLE_MAX_STEPS][ORACLE_ITEM_TITLE];
static int _nKeyboard;
static int _keyboardStep;

static void _set_script(const char* script) {
	_nSteps = 0;
	_step = 0;
	if (!script) {
		return;
	}
	const char* start = script;
	while (*start && _nSteps < ORACLE_MAX_STEPS) {
		const char* end = strchr(start, ';');
		size_t len = end ? (size_t) (end - start) : strlen(start);
		if (len >= ORACLE_STEP_LEN) {
			len = ORACLE_STEP_LEN - 1;
		}
		memcpy(_steps[_nSteps], start, len);
		_steps[_nSteps][len] = '\0';
		++_nSteps;
		if (!end) {
			break;
		}
		start = end + 1;
	}
}

static void _set_keyboard_script(const char* script) {
	_nKeyboard = 0;
	_keyboardStep = 0;
	if (!script) {
		return;
	}
	const char* start = script;
	while (*start && _nKeyboard < ORACLE_MAX_STEPS) {
		const char* end = strchr(start, ';');
		size_t len = end ? (size_t) (end - start) : strlen(start);
		if (len >= ORACLE_ITEM_TITLE) {
			len = ORACLE_ITEM_TITLE - 1;
		}
		memcpy(_keyboard[_nKeyboard], start, len);
		_keyboard[_nKeyboard][len] = '\0';
		++_nKeyboard;
		if (!end) {
			break;
		}
		start = end + 1;
	}
}

static void _append(char* out, size_t capacity, size_t* length, const char* text) {
	if (!text) {
		text = "";
	}
	size_t len = strlen(text);
	if (*length + len >= capacity) {
		len = capacity - *length - 1;
	}
	memcpy(out + *length, text, len);
	*length += len;
	out[*length] = '\0';
}

static void _snapshot(struct GUIMenu* menu) {
	if (_nSnapshots >= ORACLE_MAX_SNAPSHOTS) {
		return;
	}
	struct OracleSnapshot* snapshot = &_snapshots[_nSnapshots++];
	memset(snapshot, 0, sizeof(*snapshot));
	char* text = snapshot->text;
	size_t length = 0;
	_append(text, ORACLE_SNAP_TEXT, &length, "MENU");
	_append(text, ORACLE_SNAP_TEXT, &length, "\x1f");
	_append(text, ORACLE_SNAP_TEXT, &length, menu->title ? menu->title : "");
	_append(text, ORACLE_SNAP_TEXT, &length, "\x1f");
	_append(text, ORACLE_SNAP_TEXT, &length, menu->subtitle ? menu->subtitle : "");
	_append(text, ORACLE_SNAP_TEXT, &length, "\n");

	size_t i;
	for (i = 0; i < GUIMenuItemListSize(&menu->items); ++i) {
		if (snapshot->count >= ORACLE_MAX_ITEMS) {
			break;
		}
		struct GUIMenuItem* item = GUIMenuItemListGetPointer(&menu->items, i);
		_append(text, ORACLE_SNAP_TEXT, &length, "ITEM\x1f");
		_append(text, ORACLE_SNAP_TEXT, &length, item->title ? item->title : "");
		char number[256];
		snprintf(number, sizeof(number), "\x1f%u\x1f%u\x1f%d\x1f%u\x1f%d\x1f",
			item->state, item->nStates, item->data.type, item->data.v.u, item->data.v.i);
		_append(text, ORACLE_SNAP_TEXT, &length, number);
		if (item->data.type == GUI_VARIANT_STRING && item->data.v.s) {
			_append(text, ORACLE_SNAP_TEXT, &length, item->data.v.s);
		}
		_append(text, ORACLE_SNAP_TEXT, &length, "\x1f");
		unsigned j;
		for (j = 0; j < item->nStates; ++j) {
			if (j) {
				_append(text, ORACLE_SNAP_TEXT, &length, "\x1e");
			}
			const char* label = item->validStates ? item->validStates[j] : NULL;
			_append(text, ORACLE_SNAP_TEXT, &length, label ? label : "~");
		}
		_append(text, ORACLE_SNAP_TEXT, &length, "\n");
		++snapshot->count;
	}
}

static struct GUIMenuItem* _find_item(struct GUIMenu* menu, const char* title) {
	size_t i;
	if (title[0] == '#') {
		char* end;
		unsigned long index = strtoul(title + 1, &end, 10);
		if (*end == '\0' && index < GUIMenuItemListSize(&menu->items)) {
			return GUIMenuItemListGetPointer(&menu->items, index);
		}
	}
	for (i = 0; i < GUIMenuItemListSize(&menu->items); ++i) {
		struct GUIMenuItem* item = GUIMenuItemListGetPointer(&menu->items, i);
		if (item->title && strcmp(item->title, title) == 0) {
			return item;
		}
	}
	return NULL;
}

enum GUIMenuExitReason GUIShowMenu(struct GUIParams* params, struct GUIMenu* menu,
	struct GUIMenuItem** item) {
	(void) params;
	_snapshot(menu);
	while (true) {
		if (_step >= _nSteps) {
			*item = NULL;
			return GUI_MENU_EXIT_CANCEL;
		}
		char step[ORACLE_STEP_LEN];
		strlcpy(step, _steps[_step++], sizeof(step));
		if (step[0] == '>') {
			// Entering a submenu does not return to the caller; capture it and keep going.
			struct GUIMenuItem* submenuItem = _find_item(menu, step + 1);
			if (submenuItem && submenuItem->submenu) {
				_snapshot(submenuItem->submenu);
			}
			continue;
		}
		char* state = strchr(step, '=');
		if (state) {
			*state = '\0';
			++state;
		}
		struct GUIMenuItem* found = _find_item(menu, step);
		if (!found) {
			*item = NULL;
			return GUI_MENU_EXIT_CANCEL;
		}
		if (state) {
			found->state = (unsigned) strtoul(state, NULL, 10);
		}
		*item = found;
		return GUI_MENU_EXIT_ACCEPT;
	}
}

static const char* const _biosProbes[] = {
	"foo.bin",
	"foo",
	"foo.bios",
	"BIOS.GBA",
	"gba_bios.bin",
	"mybiosfile",
	"bios.gba",
	"game.gba",
	"foo.BIN",
	"dir/bios.zip",
	"bios",
	"build.info/game.gba",
	"dir.v1/file",
};

static char _biosResults[ORACLE_SNAP_TEXT];
static char _selectPath[PATH_MAX] = "";
static int _selectOk;

bool GUISelectFile(struct GUIParams* params, char* outPath, size_t outLen,
	bool (*filterName)(const char* name), bool (*filterContents)(struct VFile*),
	const char* preselect) {
	(void) params;
	(void) filterContents;
	(void) preselect;
	size_t length = 0;
	_biosResults[0] = '\0';
	if (filterName) {
		size_t i;
		for (i = 0; i < sizeof(_biosProbes) / sizeof(*_biosProbes); ++i) {
			char result[ORACLE_STEP_LEN];
			snprintf(result, sizeof(result), "%s=%d;", _biosProbes[i],
				filterName(_biosProbes[i]) ? 1 : 0);
			_append(_biosResults, sizeof(_biosResults), &length, result);
		}
	}
	if (!_selectOk || !_selectPath[0]) {
		return false;
	}
	strlcpy(outPath, _selectPath, outLen);
	return true;
}

void GUIKeyboardParamsInit(struct GUIKeyboardParams* keyboard) {
	memset(keyboard->title, 0, sizeof(keyboard->title));
	memset(keyboard->result, 0, sizeof(keyboard->result));
	keyboard->maxLen = sizeof(keyboard->result);
	keyboard->multiline = false;
}

static enum GUIKeyboardStatus _oracle_get_text(struct GUIKeyboardParams* keyboard) {
	if (_keyboardStep >= _nKeyboard) {
		keyboard->result[0] = '\0';
		return GUI_KEYBOARD_CANCEL;
	}
	strlcpy(keyboard->result, _keyboard[_keyboardStep++], keyboard->maxLen);
	return GUI_KEYBOARD_DONE;
}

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

const char* mLogCategoryName(int category) {
	(void) category;
	return "oracle";
}

void GBASetBreakpoint(struct GBA* gba, struct mCPUComponent* component, uint32_t address,
	enum ExecutionMode mode, uint32_t* opcode) {
	(void) gba;
	(void) component;
	(void) address;
	(void) mode;
	(void) opcode;
}

void GBAClearBreakpoint(struct GBA* gba, uint32_t address, enum ExecutionMode mode,
	uint32_t opcode) {
	(void) gba;
	(void) address;
	(void) mode;
	(void) opcode;
}

static const struct mCoreMemoryBlock _block = {
	.start = 0,
	.end = 0xFFFFFFFF,
	.size = 0xFFFFFFFF,
	.maxSegment = 4,
};

const struct mCoreMemoryBlock* mCoreGetMemoryBlockInfo(const struct mCore* core,
	uint32_t address) {
	(void) core;
	(void) address;
	return &_block;
}

struct VFile* mDirectorySetOpenSuffix(struct mDirectorySet* dirs, struct VDir* dir,
	const char* suffix, int mode) {
	(void) dirs;
	(void) dir;
	(void) suffix;
	(void) mode;
	return NULL;
}

void mCoreLoadForeignConfig(struct mCore* core, const struct mCoreConfig* config) {
	(void) core;
	(void) config;
}

bool GBAIsBIOS(struct VFile* vf) {
	(void) vf;
	return false;
}

bool GBIsBIOS(struct VFile* vf) {
	(void) vf;
	return false;
}

MGBA_EXPORT const char* const binaryName = "mgba";
MGBA_EXPORT const char* const projectName = "mGBA";
MGBA_EXPORT const char* const projectVersion = "0.0";

char* oracle_strcasestr(const char* haystack, const char* needle) {
	size_t needleLength = strlen(needle);
	if (!needleLength) {
		return (char*) haystack;
	}
	const char* cursor;
	for (cursor = haystack; *cursor; ++cursor) {
		size_t i;
		for (i = 0; i < needleLength; ++i) {
			if (!cursor[i]) {
				return NULL;
			}
			char a = cursor[i];
			char b = needle[i];
			if (a >= 'A' && a <= 'Z') {
				a = (char) (a - 'A' + 'a');
			}
			if (b >= 'A' && b <= 'Z') {
				b = (char) (b - 'A' + 'a');
			}
			if (a != b) {
				break;
			}
		}
		if (i == needleLength) {
			return (char*) cursor;
		}
	}
	return NULL;
}

/* ------------------------------------------------------------------------- */
/* Configuration                                                             */
/* ------------------------------------------------------------------------- */

struct OracleConfig {
	struct mGUIRunner runner;
	unsigned char* saved;
	size_t savedSize;
	int saveCount;
	int snapshots;
};

static struct OracleConfig* _activeConfig;

bool oracle_config_save(const struct mCoreConfig* config);

bool oracle_config_save(const struct mCoreConfig* config) {
	if (!_activeConfig) {
		return true;
	}
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (!vf) {
		return false;
	}
	mCoreConfigSaveVFile(config, vf);
	ssize_t size = vf->size(vf);
	if (size < 0) {
		size = 0;
	}
	void* mem = vf->map(vf, (size_t) size, MAP_READ);
	if (mem) {
		free(_activeConfig->saved);
		_activeConfig->saved = malloc((size_t) size + 1);
		if (_activeConfig->saved) {
			memcpy(_activeConfig->saved, mem, (size_t) size);
			_activeConfig->saved[size] = '\0';
			_activeConfig->savedSize = (size_t) size;
		}
		vf->unmap(vf, mem, (size_t) size);
	}
	vf->close(vf);
	++_activeConfig->saveCount;
	return true;
}

struct OracleConfig* oracle_config_new(const char* port, const void* ini, size_t size) {
	struct OracleConfig* o = calloc(1, sizeof(*o));
	if (!o) {
		return NULL;
	}
	mCoreConfigInit(&o->runner.config, port);
	mCoreConfigSetDefaultIntValue(&o->runner.config, "volume", 0x100);
	mCoreConfigSetDefaultValue(&o->runner.config, "idleOptimization", "detect");
	mCoreConfigSetDefaultIntValue(&o->runner.config, "autoload", true);
	mCoreConfigSetDefaultIntValue(&o->runner.config, "autosave", true);
	mCoreConfigSetDefaultIntValue(&o->runner.config, "showOSD", true);
	if (ini && size) {
		struct VFile* vf = VFileMemChunk(ini, size);
		if (vf) {
			mCoreConfigLoadVFile(&o->runner.config, vf);
			vf->close(vf);
		}
	}
	o->runner.keySources = NULL;
	_activeConfig = o;
	_nSnapshots = 0;
	return o;
}

void oracle_config_free(struct OracleConfig* o) {
	if (!o) {
		return;
	}
	if (_activeConfig == o) {
		_activeConfig = NULL;
	}
	mCoreConfigDeinit(&o->runner.config);
	free(o->saved);
	free(o);
}

int oracle_config_run(struct OracleConfig* o, const char* script) {
	_activeConfig = o;
	_nSnapshots = 0;
	_set_script(script);
	mGUIShowConfig(&o->runner, NULL, 0);
	o->snapshots = _nSnapshots;
	return _nSnapshots;
}

void oracle_config_select_path(const char* path) {
	if (path) {
		strlcpy(_selectPath, path, sizeof(_selectPath));
		_selectOk = 1;
	} else {
		_selectPath[0] = '\0';
		_selectOk = 0;
	}
}

const char* oracle_config_bios_results(void) {
	return _biosResults;
}

size_t oracle_config_saved_size(struct OracleConfig* o) {
	return o->savedSize;
}

size_t oracle_config_saved_copy(struct OracleConfig* o, void* out, size_t capacity) {
	size_t size = o->savedSize < capacity ? o->savedSize : capacity;
	if (size && o->saved && out) {
		memcpy(out, o->saved, size);
	}
	return o->savedSize;
}

int oracle_config_save_count(struct OracleConfig* o) {
	return o->saveCount;
}

/* ------------------------------------------------------------------------- */
/* Remapping                                                                 */
/* ------------------------------------------------------------------------- */

#define ORACLE_GAME_KEYS 8
#define ORACLE_GUI_KEYS 32
#define ORACLE_KEY_SOURCE_ID 1

struct OracleRemap {
	struct GUIParams params;
	struct mInputMap game;
	struct mInputMap gui;
	struct GUIInputKeys keys;
	struct mInputPlatformInfo gameInfo;
	struct mInputPlatformInfo guiInfo;
	const char* gameKeyIds[ORACLE_GAME_KEYS];
	const char* guiKeyIds[ORACLE_GUI_KEYS];
	const char* keyNames[ORACLE_GAME_KEYS];
};

struct OracleRemap* oracle_remap_new(void) {
	struct OracleRemap* o = calloc(1, sizeof(*o));
	if (!o) {
		return NULL;
	}
	static const char* const gameKeys[ORACLE_GAME_KEYS] = {
		"A", "B", "Select", "Start", "Right", "Left", "Up", "Down",
	};
	static const char* const sourceKeys[ORACLE_GAME_KEYS] = {
		"Key A", "Key B", "Key Select", "Key Start",
		"Key Right", "Key Left", "Key Up", "Key Down",
	};
	static const char* const guiKeys[ORACLE_GUI_KEYS] = {
		"Select", "Back", "Cancel", "Up", "Down", "Left", "Right",
		NULL, "Increase solar brightness", "Decrease solar brightness",
		"Screen mode", "Take screenshot", "Fast forward (held)",
		"Fast forward (toggle)", "Mute (toggle)",
	};
	size_t i;
	for (i = 0; i < ORACLE_GAME_KEYS; ++i) {
		o->gameKeyIds[i] = gameKeys[i];
		o->keyNames[i] = sourceKeys[i];
	}
	for (i = 0; i < ORACLE_GUI_KEYS; ++i) {
		o->guiKeyIds[i] = guiKeys[i];
	}
	o->gameInfo.platformName = "game";
	o->gameInfo.keyId = o->gameKeyIds;
	o->gameInfo.nKeys = ORACLE_GAME_KEYS;
	o->guiInfo.platformName = "gui";
	o->guiInfo.keyId = o->guiKeyIds;
	o->guiInfo.nKeys = ORACLE_GUI_KEYS;
	mInputMapInit(&o->game, &o->gameInfo);
	mInputMapInit(&o->gui, &o->guiInfo);
	o->params.keyMap = o->gui;
	o->keys.name = "Keyboard";
	o->keys.id = ORACLE_KEY_SOURCE_ID;
	o->keys.keyNames = o->keyNames;
	o->keys.nKeys = ORACLE_GAME_KEYS;
	_nSnapshots = 0;
	return o;
}

void oracle_remap_free(struct OracleRemap* o) {
	if (!o) {
		return;
	}
	mInputMapDeinit(&o->game);
	mInputMapDeinit(&o->gui);
	free(o);
}

void oracle_remap_bind(struct OracleRemap* o, int which, int key, int input) {
	if (which) {
		mInputBindKey(&o->gui, ORACLE_KEY_SOURCE_ID, key, input);
	} else {
		mInputBindKey(&o->game, ORACLE_KEY_SOURCE_ID, key, input);
	}
}

int oracle_remap_run(struct OracleRemap* o, const char* script) {
	_set_script(script);
	_nSnapshots = 0;
	o->params.keyMap = o->gui;
	mGUIRemapKeys(&o->params, &o->game, &o->keys);
	return _nSnapshots;
}

int oracle_remap_binding(struct OracleRemap* o, int which, int input) {
	if (which) {
		return mInputQueryBinding(&o->gui, ORACLE_KEY_SOURCE_ID, input);
	}
	return mInputQueryBinding(&o->game, ORACLE_KEY_SOURCE_ID, input);
}

/* ------------------------------------------------------------------------- */
/* Cheats                                                                    */
/* ------------------------------------------------------------------------- */

struct OracleCheats {
	struct mGUIRunner runner;
	struct mCore core;
	struct mCheatDevice* device;
	int snapshots;
};

static struct OracleCheats* _activeCheats;

static struct mCheatDevice* _oracle_cheat_device(struct mCore* core) {
	(void) core;
	return _activeCheats ? _activeCheats->device : NULL;
}

struct OracleCheats* oracle_cheats_new(void) {
	struct OracleCheats* o = calloc(1, sizeof(*o));
	if (!o) {
		return NULL;
	}
	o->device = GBACheatDeviceCreate();
	if (!o->device) {
		free(o);
		return NULL;
	}
	o->core.cheatDevice = _oracle_cheat_device;
	o->runner.core = &o->core;
	o->runner.params.getText = _oracle_get_text;
	_activeCheats = o;
	_nSnapshots = 0;
	return o;
}

void oracle_cheats_free(struct OracleCheats* o) {
	if (!o) {
		return;
	}
	if (_activeCheats == o) {
		_activeCheats = NULL;
	}
	if (o->device) {
		mCheatDeviceDestroy(o->device);
	}
	free(o);
}

int oracle_cheats_run(struct OracleCheats* o, const char* script, const char* keyboard) {
	_activeCheats = o;
	_nSnapshots = 0;
	_set_script(script);
	_set_keyboard_script(keyboard);
	mGUIShowCheats(&o->runner);
	o->snapshots = _nSnapshots;
	return _nSnapshots;
}

size_t oracle_cheats_set_count(struct OracleCheats* o) {
	return mCheatSetsSize(&o->device->cheats);
}

int oracle_cheats_set_name(struct OracleCheats* o, size_t index, char* out,
	size_t capacity) {
	if (index >= mCheatSetsSize(&o->device->cheats)) {
		return -1;
	}
	struct mCheatSet* set = *mCheatSetsGetPointer(&o->device->cheats, index);
	const char* name = set->name ? set->name : "";
	strlcpy(out, name, capacity);
	return (int) strlen(name);
}

int oracle_cheats_set_enabled(struct OracleCheats* o, size_t index) {
	if (index >= mCheatSetsSize(&o->device->cheats)) {
		return -1;
	}
	return (*mCheatSetsGetPointer(&o->device->cheats, index))->enabled ? 1 : 0;
}

size_t oracle_cheats_line_count(struct OracleCheats* o, size_t index) {
	if (index >= mCheatSetsSize(&o->device->cheats)) {
		return 0;
	}
	struct mCheatSet* set = *mCheatSetsGetPointer(&o->device->cheats, index);
	return StringListSize(&set->lines);
}

int oracle_cheats_line(struct OracleCheats* o, size_t index, size_t line, char* out,
	size_t capacity) {
	if (index >= mCheatSetsSize(&o->device->cheats)) {
		return -1;
	}
	struct mCheatSet* set = *mCheatSetsGetPointer(&o->device->cheats, index);
	if (line >= StringListSize(&set->lines)) {
		return -1;
	}
	const char* text = *StringListGetConstPointer(&set->lines, line);
	strlcpy(out, text, capacity);
	return (int) strlen(text);
}

/* ------------------------------------------------------------------------- */
/* Snapshot access                                                           */
/* ------------------------------------------------------------------------- */

int oracle_snapshot_count(void) {
	return _nSnapshots;
}

const char* oracle_snapshot_text(int index) {
	if (index < 0 || index >= _nSnapshots) {
		return "";
	}
	return _snapshots[index].text;
}
