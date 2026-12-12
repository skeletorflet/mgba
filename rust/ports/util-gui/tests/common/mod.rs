//! Shared FFI declarations, the recording painter and a scripted file system.

#![allow(dead_code)]

use std::ffi::{CStr, CString};
use std::io::Cursor;
use std::os::raw::{c_char, c_int, c_uint};

use std::sync::{Mutex, MutexGuard};

use util_gui::{
    CursorState, GuiDirEntry, GuiDirectory, GuiFileSystem, GuiIcon, GuiInputSource, GuiPainter,
    VfsType,
};
use util_image::Size;

/// The C oracle keeps the recording buffer and scripted input in globals, so tests that touch it
/// must not run concurrently.
static ORACLE_LOCK: Mutex<()> = Mutex::new(());

pub fn oracle_lock() -> MutexGuard<'static, ()> {
    ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

#[repr(C)]
pub struct CGuiParams {
    _private: [u8; 0],
}

#[repr(C)]
pub struct CMenu {
    _private: [u8; 0],
}

#[repr(C)]
pub struct CMenuState {
    _private: [u8; 0],
}

unsafe extern "C" {
    pub fn oracle_record_clear();
    pub fn oracle_record_count() -> c_int;
    pub fn oracle_record_at(index: c_int) -> *const c_char;

    pub fn oracle_glyph_metric(index: c_uint, field: c_uint) -> c_int;
    pub fn oracle_icon_metric(index: c_uint, field: c_uint) -> c_int;
    pub fn oracle_font_height() -> c_uint;
    pub fn oracle_glyph_width(glyph: c_uint) -> c_uint;
    pub fn oracle_icon_metrics(index: c_uint, w: *mut c_uint, h: *mut c_uint);
    pub fn oracle_span_width(text: *const c_char) -> c_uint;
    pub fn oracle_span_count_width(text: *const c_char, len: usize) -> c_uint;

    pub fn oracle_params_create(
        width: c_uint,
        height: c_uint,
        base_path: *const c_char,
    ) -> *mut CGuiParams;
    pub fn oracle_params_destroy(params: *mut CGuiParams);
    pub fn oracle_params_set_input(input: u32);
    pub fn oracle_params_set_cursor(state: c_int, x: c_uint, y: c_uint);
    pub fn oracle_params_set_battery(state: c_int);
    pub fn oracle_params_cursor_state(params: *const CGuiParams) -> c_int;
    pub fn oracle_params_cx(params: *const CGuiParams) -> c_int;
    pub fn oracle_params_cy(params: *const CGuiParams) -> c_int;
    pub fn oracle_input_history(params: *const CGuiParams, index: c_uint) -> c_int;
    pub fn oracle_gui_init(params: *mut CGuiParams);
    pub fn oracle_gui_invalidate_keys(params: *mut CGuiParams);
    pub fn oracle_gui_poll_input(
        params: *mut CGuiParams,
        input: u32,
        new_output: *mut u32,
        held_output: *mut u32,
    );
    pub fn oracle_gui_poll_cursor(
        params: *mut CGuiParams,
        state: c_int,
        x: c_uint,
        y: c_uint,
    ) -> c_int;
    pub fn oracle_current_path(params: *const CGuiParams) -> *const c_char;
    pub fn oracle_file_index(params: *const CGuiParams) -> usize;

    pub fn oracle_menu_create(title: *const c_char, subtitle: *const c_char) -> *mut CMenu;
    pub fn oracle_menu_destroy(menu: *mut CMenu);
    pub fn oracle_menu_add_item(menu: *mut CMenu, title: *const c_char) -> usize;
    pub fn oracle_menu_item_set_states(
        menu: *mut CMenu,
        index: usize,
        states: *const *const c_char,
        count: c_uint,
    );
    pub fn oracle_menu_item_set_readonly(menu: *mut CMenu, index: usize, readonly: bool);
    pub fn oracle_menu_item_set_state(menu: *mut CMenu, index: usize, state: c_uint);
    pub fn oracle_menu_size(menu: *const CMenu) -> usize;
    pub fn oracle_menu_index(menu: *const CMenu) -> usize;
    pub fn oracle_menu_set_index(menu: *mut CMenu, index: usize);
    pub fn oracle_menu_item_state(menu: *const CMenu, index: usize) -> c_uint;
    pub fn oracle_menu_item_title(menu: *const CMenu, index: usize) -> *const c_char;

    pub fn oracle_menu_state_create() -> *mut CMenuState;
    pub fn oracle_menu_state_destroy(state: *mut CMenuState);
    pub fn oracle_menu_run(
        params: *mut CGuiParams,
        menu: *mut CMenu,
        state: *mut CMenuState,
        input: u32,
        cursor_state: c_int,
        cx: c_uint,
        cy: c_uint,
    ) -> c_int;
    pub fn oracle_menu_state_start(state: *const CMenuState) -> usize;
    pub fn oracle_menu_state_cursor_over(state: *const CMenuState) -> c_int;
    pub fn oracle_menu_state_cursor(state: *const CMenuState) -> c_int;
    pub fn oracle_menu_state_result(state: *const CMenuState, menu: *const CMenu) -> usize;

    pub fn oracle_fs_reset();
    pub fn oracle_fs_add(
        dir: *const c_char,
        name: *const c_char,
        kind: c_int,
        content: *const c_char,
    );
    pub fn oracle_frames_reset();
    pub fn oracle_frames_add(input: u32, cursor: c_int, x: c_uint, y: c_uint);
    pub fn oracle_params_use_frames(params: *mut CGuiParams);
    pub fn oracle_select_file(
        params: *mut CGuiParams,
        out: *mut c_char,
        out_len: usize,
        filter_name: c_int,
        filter_contents: c_int,
        preselect: *const c_char,
    ) -> c_int;

    pub fn oracle_refresh_directory(
        params: *mut CGuiParams,
        path: *const c_char,
        filter_name: c_int,
        filter_contents: c_int,
        preselect: *const c_char,
    ) -> c_int;
    pub fn oracle_refresh_size() -> usize;
    pub fn oracle_refresh_title(index: usize) -> *const c_char;
    pub fn oracle_refresh_kind(index: usize) -> c_int;
    pub fn oracle_refresh_reset();

    pub fn oracle_print_text(x: c_int, y: c_int, align: c_int, color: u32, text: *const c_char);
    pub fn oracle_draw_battery(params: *mut CGuiParams);
    pub fn oracle_draw_clock(params: *mut CGuiParams);
    pub fn oracle_up_directory(input: *const c_char, out: *mut c_char, out_len: usize);
    pub fn oracle_show_message_box(
        params: *mut CGuiParams,
        buttons: c_int,
        frames: c_int,
        message: *const c_char,
    ) -> c_int;

    pub fn oracle_keyboard_max_len() -> usize;
    pub fn oracle_keyboard_multiline() -> c_int;
    pub fn oracle_keyboard_title_length() -> usize;
    pub fn oracle_keyboard_result_length() -> usize;
}

pub fn cstring(value: &str) -> CString {
    CString::new(value).expect("no interior NUL")
}

pub fn cstr(pointer: *const c_char) -> String {
    if pointer.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned()
}

pub fn record_log() -> Vec<String> {
    let count = unsafe { oracle_record_count() };
    (0..count)
        .map(|index| cstr(unsafe { oracle_record_at(index) }))
        .collect()
}

/// A painter that serializes every C-visible draw call.
#[derive(Default)]
pub struct RecordingPainter {
    pub log: Vec<String>,
}

impl RecordingPainter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }
}

impl GuiPainter for RecordingPainter {
    fn font_height(&self) -> u32 {
        util_gui::font_height()
    }

    fn glyph_width(&self, glyph: u32) -> u32 {
        util_gui::glyph_width(glyph)
    }

    fn icon_metrics(&self, icon: GuiIcon) -> Size {
        util_gui::icon_metrics(icon)
    }

    fn draw_glyph(&mut self, x: i32, y: i32, color: u32, glyph: u32) {
        self.log.push(format!("glyph {x} {y} {color} {glyph}"));
    }

    fn draw_icon(
        &mut self,
        x: i32,
        y: i32,
        align: util_gui::GuiAlignment,
        orient: util_gui::GuiOrientation,
        color: u32,
        icon: GuiIcon,
    ) {
        self.log.push(format!(
            "icon {x} {y} {} {} {color} {}",
            align.0,
            orient as i32,
            icon.index()
        ));
    }

    fn draw_icon_size(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        color: u32,
        icon: GuiIcon,
    ) {
        self.log.push(format!(
            "iconSize {x} {y} {width} {height} {color} {}",
            icon.index()
        ));
    }

    fn draw_start(&mut self) {
        self.log.push("drawStart".into());
    }

    fn draw_end(&mut self) {
        self.log.push("drawEnd".into());
    }

    fn gui_prepare(&mut self) {
        self.log.push("prepare".into());
    }

    fn gui_finish(&mut self) {
        self.log.push("finish".into());
    }
}

/// Input/cursor source updated by the test frame by frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScriptedSource {
    pub input: u32,
    pub state: CursorState,
    pub x: i32,
    pub y: i32,
}

impl GuiInputSource for ScriptedSource {
    fn poll_input(&mut self) -> u32 {
        self.input
    }

    fn poll_cursor(&mut self, x: &mut i32, y: &mut i32) -> CursorState {
        *x = self.x;
        *y = self.y;
        self.state
    }
}

/// A directory entry for [`FakeFs`].
#[derive(Clone)]
pub struct FakeEntry {
    pub name: String,
    pub kind: VfsType,
    pub content: String,
}

#[derive(Clone, Default)]
pub struct FakeDir {
    pub path: String,
    pub entries: Vec<FakeEntry>,
}

/// In-memory [`GuiFileSystem`] mirroring the oracle's fake VDir.
#[derive(Clone, Default)]
pub struct FakeFs {
    pub dirs: Vec<FakeDir>,
}

impl FakeFs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_file(&mut self, dir: &str, name: &str, content: &str) {
        self.dir_mut(dir).entries.push(FakeEntry {
            name: name.to_string(),
            kind: VfsType::File,
            content: content.to_string(),
        });
    }

    pub fn add_directory(&mut self, dir: &str, name: &str) {
        self.dir_mut(dir).entries.push(FakeEntry {
            name: name.to_string(),
            kind: VfsType::Directory,
            content: String::new(),
        });
    }

    fn dir_mut(&mut self, path: &str) -> &mut FakeDir {
        if let Some(index) = self.dirs.iter().position(|dir| dir.path == path) {
            return &mut self.dirs[index];
        }
        self.dirs.push(FakeDir {
            path: path.to_string(),
            entries: Vec::new(),
        });
        self.dirs.last_mut().expect("just pushed")
    }
}

struct FakeDirHandle {
    entries: Vec<FakeEntry>,
    cursor: usize,
}

impl GuiDirectory for FakeDirHandle {
    fn next_entry(&mut self) -> Option<GuiDirEntry> {
        let entry = self.entries.get(self.cursor)?;
        self.cursor += 1;
        Some(GuiDirEntry {
            name: entry.name.clone(),
            kind: entry.kind,
        })
    }

    fn open_file(&mut self, name: &str) -> Option<Box<dyn std::io::Read>> {
        self.entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| {
                Box::new(Cursor::new(entry.content.as_bytes().to_vec())) as Box<dyn std::io::Read>
            })
    }
}

impl GuiFileSystem for FakeFs {
    fn open_dir(&mut self, path: &str) -> Option<Box<dyn GuiDirectory>> {
        let dir = self.dirs.iter().find(|dir| dir.path == path)?;
        Some(Box::new(FakeDirHandle {
            entries: dir.entries.clone(),
            cursor: 0,
        }))
    }
}

/// Input/cursor source that consumes one script per `GUIPollInput`/`GUIPollCursor` call.
#[derive(Default)]
pub struct FrameSource {
    pub inputs: Vec<u32>,
    pub cursors: Vec<(CursorState, i32, i32)>,
    input_index: usize,
    cursor_index: usize,
}

impl FrameSource {
    pub fn new(inputs: Vec<u32>, cursors: Vec<(CursorState, i32, i32)>) -> Self {
        Self {
            inputs,
            cursors,
            input_index: 0,
            cursor_index: 0,
        }
    }
}

impl GuiInputSource for FrameSource {
    fn poll_input(&mut self) -> u32 {
        let input = self.inputs.get(self.input_index).copied().unwrap_or(0);
        self.input_index += 1;
        input
    }

    fn poll_cursor(&mut self, x: &mut i32, y: &mut i32) -> CursorState {
        let frame =
            self.cursors
                .get(self.cursor_index)
                .copied()
                .unwrap_or((CursorState::NotPresent, 0, 0));
        self.cursor_index += 1;
        *x = frame.1;
        *y = frame.2;
        frame.0
    }
}
