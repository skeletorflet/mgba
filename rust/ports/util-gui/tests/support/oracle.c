/* Differential oracle for the portable GUI utilities.
 *
 * The C units are compiled unmodified, except that `menu.c` is included here after replacing the
 * clock with a fixed value. This translation unit provides the platform font primitives (which
 * record every draw), the `VDir` file system used by file-select, the mLOG stubs and a scripted
 * input source. Rust tests drive the same scripts through both implementations and compare the
 * serialized draw log and the resulting state.
 */

#include <mgba-util/common.h>
#include <mgba-util/gui.h>
#include <mgba-util/gui/file-select.h>
#include <mgba-util/gui/font.h>
#include <mgba-util/gui/font-metrics.h>
#include <mgba-util/gui/menu.h>
#include <mgba-util/string.h>
#include <mgba-util/vfs.h>
#include <mgba-util/formatting.h>

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

/* Fixed clock for `GUIDrawClock`. */
static time_t oracle_time(time_t* out) {
	if (out) {
		*out = 43200;
	}
	return 43200;
}

static struct tm* oracle_localtime_r(const time_t* timep, struct tm* result) {
	UNUSED(timep);
	memset(result, 0, sizeof(*result));
	result->tm_hour = 12;
	result->tm_min = 34;
	result->tm_sec = 56;
	return result;
}

#define time oracle_time
#define localtime_r oracle_localtime_r
#include "../../../../../src/util/gui/menu.c"
#undef time
#undef localtime_r

#include "../../../../../src/util/gui/file-select.c"

/* Recording painter. */

#define ORACLE_RECORD_MAX 8192
#define ORACLE_RECORD_LEN 160

static char oracleRecords[ORACLE_RECORD_MAX][ORACLE_RECORD_LEN];
static int oracleRecordCount;

void oracle_record_clear(void) {
	oracleRecordCount = 0;
}

int oracle_record_count(void) {
	return oracleRecordCount;
}

const char* oracle_record_at(int index) {
	if (index < 0 || index >= oracleRecordCount) {
		return "";
	}
	return oracleRecords[index];
}

static void oracle_record(const char* format, ...) {
	if (oracleRecordCount >= ORACLE_RECORD_MAX) {
		return;
	}
	va_list args;
	va_start(args, format);
	vsnprintf(oracleRecords[oracleRecordCount], ORACLE_RECORD_LEN, format, args);
	va_end(args);
	++oracleRecordCount;
}

/* Platform font primitives, mirroring the bitmap (Switch/Wii) backend. */

unsigned GUIFontHeight(const struct GUIFont* font) {
	UNUSED(font);
	return 24;
}

unsigned GUIFontGlyphWidth(const struct GUIFont* font, uint32_t glyph) {
	UNUSED(font);
	if (glyph > 0x7F) {
		glyph = '?';
	}
	return defaultFontMetrics[glyph].width * 2;
}

void GUIFontIconMetrics(const struct GUIFont* font, enum GUIIcon icon, unsigned* w, unsigned* h) {
	UNUSED(font);
	if (icon >= GUI_ICON_MAX) {
		if (w) {
			*w = 0;
		}
		if (h) {
			*h = 0;
		}
		return;
	}
	if (w) {
		*w = defaultIconMetrics[icon].width * 2;
	}
	if (h) {
		*h = defaultIconMetrics[icon].height * 2;
	}
}

void GUIFontDrawGlyph(struct GUIFont* font, int x, int y, uint32_t color, uint32_t glyph) {
	UNUSED(font);
	oracle_record("glyph %d %d %u %u", x, y, color, glyph);
}

void GUIFontDrawIcon(struct GUIFont* font, int x, int y, enum GUIAlignment align, enum GUIOrientation orient, uint32_t color, enum GUIIcon icon) {
	UNUSED(font);
	oracle_record("icon %d %d %d %d %u %d", x, y, align, orient, color, icon);
}

void GUIFontDrawIconSize(struct GUIFont* font, int x, int y, int w, int h, uint32_t color, enum GUIIcon icon) {
	UNUSED(font);
	oracle_record("iconSize %d %d %d %d %u %d", x, y, w, h, color, icon);
}

/* Font metric table accessors. */

int oracle_glyph_metric(unsigned index, unsigned field) {
	if (index >= 128) {
		return 0;
	}
	const struct GUIFontGlyphMetric* metric = &defaultFontMetrics[index];
	switch (field) {
	case 0:
		return metric->width;
	case 1:
		return metric->height;
	case 2:
		return metric->padding.top;
	case 3:
		return metric->padding.right;
	case 4:
		return metric->padding.bottom;
	case 5:
		return metric->padding.left;
	default:
		return 0;
	}
}

int oracle_icon_metric(unsigned index, unsigned field) {
	if (index >= GUI_ICON_MAX) {
		return 0;
	}
	const struct GUIIconMetric* metric = &defaultIconMetrics[index];
	switch (field) {
	case 0:
		return metric->x;
	case 1:
		return metric->y;
	case 2:
		return metric->width;
	case 3:
		return metric->height;
	default:
		return 0;
	}
}

unsigned oracle_font_height(void) {
	return GUIFontHeight(NULL);
}

unsigned oracle_glyph_width(uint32_t glyph) {
	return GUIFontGlyphWidth(NULL, glyph);
}

void oracle_icon_metrics(unsigned index, unsigned* w, unsigned* h) {
	GUIFontIconMetrics(NULL, (enum GUIIcon) index, w, h);
}

unsigned oracle_span_width(const char* text) {
	return GUIFontSpanWidth(NULL, text);
}

unsigned oracle_span_count_width(const char* text, size_t len) {
	return GUIFontSpanCountWidth(NULL, text, len);
}

/* Scripted input and cursor. */

static uint32_t oracleScriptedInput;
static int oracleCursorState;
static unsigned oracleCursorX;
static unsigned oracleCursorY;
static int oracleBatteryState = BATTERY_NOT_PRESENT;

static uint32_t oracle_poll_input_cb(const struct mInputMap* map) {
	UNUSED(map);
	return oracleScriptedInput;
}

static enum GUICursorState oracle_poll_cursor_cb(unsigned* x, unsigned* y) {
	*x = oracleCursorX;
	*y = oracleCursorY;
	return (enum GUICursorState) oracleCursorState;
}

static int oracle_battery_cb(void) {
	return oracleBatteryState;
}

static void oracle_draw_start_cb(void) {
	oracle_record("drawStart");
}

static void oracle_draw_end_cb(void) {
	oracle_record("drawEnd");
}

static void oracle_prepare_cb(void) {
	oracle_record("prepare");
}

static void oracle_finish_cb(void) {
	oracle_record("finish");
}

struct GUIParams* oracle_params_create(unsigned width, unsigned height, const char* basePath) {
	struct GUIParams* params = calloc(1, sizeof(*params));
	params->width = width;
	params->height = height;
	params->font = NULL;
	params->basePath = strdup(basePath);
	params->drawStart = oracle_draw_start_cb;
	params->drawEnd = oracle_draw_end_cb;
	params->pollInput = oracle_poll_input_cb;
	params->pollCursor = oracle_poll_cursor_cb;
	params->batteryState = oracle_battery_cb;
	params->guiPrepare = oracle_prepare_cb;
	params->guiFinish = oracle_finish_cb;
	GUIInit(params);
	return params;
}

void oracle_params_destroy(struct GUIParams* params) {
	if (!params) {
		return;
	}
	free((void*) params->basePath);
	free(params);
}

void oracle_params_set_input(uint32_t input) {
	oracleScriptedInput = input;
}

void oracle_params_set_cursor(int state, unsigned x, unsigned y) {
	oracleCursorState = state;
	oracleCursorX = x;
	oracleCursorY = y;
}

void oracle_params_set_battery(int state) {
	oracleBatteryState = state;
}

int oracle_params_cursor_state(const struct GUIParams* params) {
	return params->cursorState;
}

int oracle_params_cx(const struct GUIParams* params) {
	return params->cx;
}

int oracle_params_cy(const struct GUIParams* params) {
	return params->cy;
}

int oracle_input_history(const struct GUIParams* params, unsigned index) {
	if (index >= GUI_INPUT_MAX) {
		return 0;
	}
	return params->inputHistory[index];
}

void oracle_gui_init(struct GUIParams* params) {
	GUIInit(params);
}

void oracle_gui_invalidate_keys(struct GUIParams* params) {
	GUIInvalidateKeys(params);
}

void oracle_gui_poll_input(struct GUIParams* params, uint32_t input, uint32_t* newOut, uint32_t* heldOut) {
	oracleScriptedInput = input;
	GUIPollInput(params, newOut, heldOut);
}

int oracle_gui_poll_cursor(struct GUIParams* params, int state, unsigned x, unsigned y) {
	oracleCursorState = state;
	oracleCursorX = x;
	oracleCursorY = y;
	unsigned cx = x;
	unsigned cy = y;
	return GUIPollCursor(params, &cx, &cy);
}

const char* oracle_current_path(const struct GUIParams* params) {
	return params->currentPath;
}

size_t oracle_file_index(const struct GUIParams* params) {
	return params->fileIndex;
}

/* Menu harness. */

struct GUIMenu* oracle_menu_create(const char* title, const char* subtitle) {
	struct GUIMenu* menu = calloc(1, sizeof(*menu));
	menu->title = strdup(title);
	menu->subtitle = subtitle ? strdup(subtitle) : NULL;
	GUIMenuItemListInit(&menu->items, 0);
	return menu;
}

static void oracle_menu_item_clear(struct GUIMenuItem* item) {
	free((char*) item->title);
	if (item->submenu) {
		/* Not owned by the harness yet. */
	}
}

void oracle_menu_destroy(struct GUIMenu* menu) {
	if (!menu) {
		return;
	}
	size_t i;
	for (i = 0; i < GUIMenuItemListSize(&menu->items); ++i) {
		oracle_menu_item_clear(GUIMenuItemListGetPointer(&menu->items, i));
	}
	GUIMenuItemListDeinit(&menu->items);
	free((char*) menu->title);
	free((char*) menu->subtitle);
	free(menu);
}

size_t oracle_menu_add_item(struct GUIMenu* menu, const char* title) {
	struct GUIMenuItem* item = GUIMenuItemListAppend(&menu->items);
	memset(item, 0, sizeof(*item));
	item->title = strdup(title);
	return GUIMenuItemListSize(&menu->items) - 1;
}

void oracle_menu_item_set_states(struct GUIMenu* menu, size_t index, const char* const* states, unsigned count) {
	struct GUIMenuItem* item = GUIMenuItemListGetPointer(&menu->items, index);
	item->validStates = states;
	item->nStates = count;
}

void oracle_menu_item_set_readonly(struct GUIMenu* menu, size_t index, bool readonly) {
	GUIMenuItemListGetPointer(&menu->items, index)->readonly = readonly;
}

void oracle_menu_item_set_state(struct GUIMenu* menu, size_t index, unsigned state) {
	GUIMenuItemListGetPointer(&menu->items, index)->state = state;
}

size_t oracle_menu_size(const struct GUIMenu* menu) {
	return GUIMenuItemListSize(&menu->items);
}

size_t oracle_menu_index(const struct GUIMenu* menu) {
	return menu->index;
}

void oracle_menu_set_index(struct GUIMenu* menu, size_t index) {
	menu->index = index;
}

unsigned oracle_menu_item_state(const struct GUIMenu* menu, size_t index) {
	return GUIMenuItemListGetConstPointer(&menu->items, index)->state;
}

const char* oracle_menu_item_title(const struct GUIMenu* menu, size_t index) {
	return GUIMenuItemListGetConstPointer(&menu->items, index)->title;
}

struct GUIMenuState* oracle_menu_state_create(void) {
	struct GUIMenuState* state = calloc(1, sizeof(*state));
	GUIMenuStateInit(state);
	return state;
}

void oracle_menu_state_destroy(struct GUIMenuState* state) {
	GUIMenuStateDeinit(state);
	free(state);
}

int oracle_menu_run(struct GUIParams* params, struct GUIMenu* menu, struct GUIMenuState* state, uint32_t input, int cursorState, unsigned cx, unsigned cy) {
	oracleScriptedInput = input;
	oracleCursorState = cursorState;
	oracleCursorX = cx;
	oracleCursorY = cy;
	return GUIMenuRun(params, menu, state);
}

size_t oracle_menu_state_start(const struct GUIMenuState* state) {
	return state->start;
}

int oracle_menu_state_cursor_over(const struct GUIMenuState* state) {
	return state->cursorOverItem;
}

int oracle_menu_state_cursor(const struct GUIMenuState* state) {
	return state->cursor;
}

size_t oracle_menu_state_result(const struct GUIMenuState* state, const struct GUIMenu* menu) {
	if (!state->resultItem) {
		return SIZE_MAX;
	}
	return GUIMenuItemListIndex(&menu->items, state->resultItem);
}

/* Fake VFS. */

#define ORACLE_MAX_ENTRIES 256
#define ORACLE_CONTENT_MAX 64

struct OracleEntry {
	char dir[PATH_MAX];
	char name[256];
	int type;
	char content[ORACLE_CONTENT_MAX];
};

static struct OracleEntry oracleEntries[ORACLE_MAX_ENTRIES];
static int oracleEntryCount;

void oracle_fs_reset(void) {
	oracleEntryCount = 0;
}

void oracle_fs_add(const char* dir, const char* name, int type, const char* content) {
	if (oracleEntryCount >= ORACLE_MAX_ENTRIES) {
		return;
	}
	struct OracleEntry* entry = &oracleEntries[oracleEntryCount++];
	snprintf(entry->dir, sizeof(entry->dir), "%s", dir);
	snprintf(entry->name, sizeof(entry->name), "%s", name);
	entry->type = type;
	snprintf(entry->content, sizeof(entry->content), "%s", content ? content : "");
}

struct OracleFile {
	struct VFile d;
	const char* content;
	size_t length;
	size_t position;
};

static bool oracle_file_close(struct VFile* vf) {
	free(vf);
	return true;
}

static off_t oracle_file_seek(struct VFile* vf, off_t offset, int whence) {
	struct OracleFile* file = (struct OracleFile*) vf;
	off_t base = 0;
	switch (whence) {
	case SEEK_SET:
		base = 0;
		break;
	case SEEK_CUR:
		base = file->position;
		break;
	case SEEK_END:
		base = file->length;
		break;
	}
	off_t position = base + offset;
	if (position < 0) {
		position = 0;
	}
	if ((size_t) position > file->length) {
		position = file->length;
	}
	file->position = position;
	return position;
}

static ssize_t oracle_file_read(struct VFile* vf, void* buffer, size_t size) {
	struct OracleFile* file = (struct OracleFile*) vf;
	size_t remaining = file->length - file->position;
	if (size > remaining) {
		size = remaining;
	}
	memcpy(buffer, file->content + file->position, size);
	file->position += size;
	return size;
}

static ssize_t oracle_file_size(struct VFile* vf) {
	return ((struct OracleFile*) vf)->length;
}

static struct VFile* oracle_file_create(const char* content) {
	struct OracleFile* file = calloc(1, sizeof(*file));
	file->d.close = oracle_file_close;
	file->d.seek = oracle_file_seek;
	file->d.read = oracle_file_read;
	file->d.size = oracle_file_size;
	file->content = content;
	file->length = strlen(content);
	return &file->d;
}

struct OracleDirEntry {
	struct VDirEntry d;
	char name[256];
	int type;
	char content[ORACLE_CONTENT_MAX];
};

#define ORACLE_DIR_ENTRIES 256

struct OracleDir {
	struct VDir d;
	int count;
	int cursor;
	struct OracleDirEntry entries[ORACLE_DIR_ENTRIES];
};

static const char* oracle_dir_entry_name(struct VDirEntry* entry) {
	return ((struct OracleDirEntry*) entry)->name;
}

static enum VFSType oracle_dir_entry_type(struct VDirEntry* entry) {
	return (enum VFSType) ((struct OracleDirEntry*) entry)->type;
}

static bool oracle_dir_close(struct VDir* vd) {
	free(vd);
	return true;
}

static struct VDirEntry* oracle_dir_list_next(struct VDir* vd) {
	struct OracleDir* dir = (struct OracleDir*) vd;
	if (dir->cursor >= dir->count) {
		return NULL;
	}
	return &dir->entries[dir->cursor++].d;
}

static struct VFile* oracle_dir_open_file(struct VDir* vd, const char* name, int mode) {
	UNUSED(mode);
	struct OracleDir* dir = (struct OracleDir*) vd;
	int i;
	for (i = 0; i < dir->count; ++i) {
		if (strcmp(dir->entries[i].name, name) == 0) {
			return oracle_file_create(dir->entries[i].content);
		}
	}
	return NULL;
}

struct VDir* VDirOpen(const char* path) {
	bool found = false;
	int i;
	for (i = 0; i < oracleEntryCount; ++i) {
		if (strcmp(oracleEntries[i].dir, path) == 0) {
			found = true;
			break;
		}
	}
	if (!found) {
		return NULL;
	}
	struct OracleDir* dir = calloc(1, sizeof(*dir));
	dir->d.close = oracle_dir_close;
	dir->d.listNext = oracle_dir_list_next;
	dir->d.openFile = oracle_dir_open_file;
	for (i = 0; i < oracleEntryCount; ++i) {
		struct OracleEntry* entry = &oracleEntries[i];
		if (strcmp(entry->dir, path) != 0) {
			continue;
		}
		if (dir->count >= ORACLE_DIR_ENTRIES) {
			break;
		}
		struct OracleDirEntry* target = &dir->entries[dir->count++];
		target->d.name = oracle_dir_entry_name;
		target->d.type = oracle_dir_entry_type;
		snprintf(target->name, sizeof(target->name), "%s", entry->name);
		target->type = entry->type;
		snprintf(target->content, sizeof(target->content), "%s", entry->content);
	}
	return &dir->d;
}

/* Scripted frames for GUISelectFile. */

#define ORACLE_FRAME_MAX 512

static uint32_t oracleFrameInput[ORACLE_FRAME_MAX];
static int oracleFrameCursor[ORACLE_FRAME_MAX];
static unsigned oracleFrameX[ORACLE_FRAME_MAX];
static unsigned oracleFrameY[ORACLE_FRAME_MAX];
static int oracleFrameCount;
static int oracleFrameInputIndex;
static int oracleFrameCursorIndex;

void oracle_frames_reset(void) {
	oracleFrameCount = 0;
	oracleFrameInputIndex = 0;
	oracleFrameCursorIndex = 0;
}

void oracle_frames_add(uint32_t input, int cursor, unsigned x, unsigned y) {
	if (oracleFrameCount >= ORACLE_FRAME_MAX) {
		return;
	}
	int index = oracleFrameCount++;
	oracleFrameInput[index] = input;
	oracleFrameCursor[index] = cursor;
	oracleFrameX[index] = x;
	oracleFrameY[index] = y;
}

static uint32_t oracle_frame_input_cb(const struct mInputMap* map) {
	UNUSED(map);
	if (oracleFrameInputIndex < oracleFrameCount) {
		oracleScriptedInput = oracleFrameInput[oracleFrameInputIndex++];
	} else {
		oracleScriptedInput = 0;
	}
	return oracleScriptedInput;
}

static enum GUICursorState oracle_frame_cursor_cb(unsigned* x, unsigned* y) {
	if (oracleFrameCursorIndex < oracleFrameCount) {
		int index = oracleFrameCursorIndex++;
		oracleCursorState = oracleFrameCursor[index];
		oracleCursorX = oracleFrameX[index];
		oracleCursorY = oracleFrameY[index];
	} else {
		oracleCursorState = GUI_CURSOR_NOT_PRESENT;
	}
	*x = oracleCursorX;
	*y = oracleCursorY;
	return (enum GUICursorState) oracleCursorState;
}

void oracle_params_use_frames(struct GUIParams* params) {
	params->pollInput = oracle_frame_input_cb;
	params->pollCursor = oracle_frame_cursor_cb;
}

static bool oracle_filter_name(const char* name) {
	return endswith(name, ".gba");
}

static bool oracle_filter_contents(struct VFile* vf) {
	char c;
	ssize_t read = vf->read(vf, &c, 1);
	return read == 1 && c != 'X';
}

int oracle_select_file(struct GUIParams* params, char* out, size_t outLen, int filterNameMode, int filterContentsMode, const char* preselect) {
	bool (*filterName)(const char*) = filterNameMode ? oracle_filter_name : NULL;
	bool (*filterContents)(struct VFile*) = filterContentsMode ? oracle_filter_contents : NULL;
	oracle_params_use_frames(params);
	return GUISelectFile(params, out, outLen, filterName, filterContents, preselect);
}

/* mLOG stubs: file-select only logs the base-directory failure. */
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

/* Direct access to the static directory refresh used by GUISelectFile. */

static struct GUIMenuItemList oracleRefreshList;
static bool oracleRefreshInitialized;

int oracle_refresh_directory(struct GUIParams* params, const char* path, int filterNameMode, int filterContentsMode, const char* preselect) {
	if (!oracleRefreshInitialized) {
		GUIMenuItemListInit(&oracleRefreshList, 0);
		oracleRefreshInitialized = true;
	}
	bool (*filterName)(const char*) = filterNameMode ? oracle_filter_name : NULL;
	bool (*filterContents)(struct VFile*) = filterContentsMode ? oracle_filter_contents : NULL;
	return _refreshDirectory(params, path, &oracleRefreshList, filterName, filterContents, preselect);
}

size_t oracle_refresh_size(void) {
	return oracleRefreshInitialized ? GUIMenuItemListSize(&oracleRefreshList) : 0;
}

const char* oracle_refresh_title(size_t index) {
	return GUIMenuItemListGetConstPointer(&oracleRefreshList, index)->title;
}

int oracle_refresh_kind(size_t index) {
	const struct GUIMenuItem* item = GUIMenuItemListGetConstPointer(&oracleRefreshList, index);
	if (item->data.type == GUI_VARIANT_UNSIGNED) {
		return item->data.v.u;
	}
	return -1;
}

void oracle_refresh_reset(void) {
	if (oracleRefreshInitialized) {
		_cleanFiles(&oracleRefreshList);
	}
}

/* Direct draw and navigation helpers. */

void oracle_print_text(int x, int y, int align, uint32_t color, const char* text) {
	GUIFontPrint(NULL, x, y, (enum GUIAlignment) align, color, text);
}

void oracle_draw_battery(struct GUIParams* params) {
	GUIDrawBattery(params);
}

void oracle_draw_clock(struct GUIParams* params) {
	GUIDrawClock(params);
}

void oracle_up_directory(const char* input, char* out, size_t outLen) {
	snprintf(out, outLen, "%s", input);
	_upDirectory(out);
}

int oracle_show_message_box(struct GUIParams* params, int buttons, int frames, const char* message) {
	return GUIShowMessageBox(params, buttons, frames, "%s", message);
}

size_t oracle_keyboard_max_len(void) {
	struct GUIKeyboardParams keyboard;
	GUIKeyboardParamsInit(&keyboard);
	return keyboard.maxLen;
}

int oracle_keyboard_multiline(void) {
	struct GUIKeyboardParams keyboard;
	GUIKeyboardParamsInit(&keyboard);
	return keyboard.multiline;
}

size_t oracle_keyboard_title_length(void) {
	struct GUIKeyboardParams keyboard;
	GUIKeyboardParamsInit(&keyboard);
	return strlen(keyboard.title);
}

size_t oracle_keyboard_result_length(void) {
	struct GUIKeyboardParams keyboard;
	GUIKeyboardParamsInit(&keyboard);
	return strlen(keyboard.result);
}
