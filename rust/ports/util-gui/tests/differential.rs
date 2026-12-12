//! Differential tests against the C GUI units compiled into the oracle.

mod common;

use common::*;
use util_gui::{
    BATTERY_CHARGING, BATTERY_FULL, BATTERY_NOT_PRESENT, BATTERY_PERCENTAGE_VALID, CursorState,
    GUI_INPUT_BACK, GUI_INPUT_CANCEL, GUI_INPUT_DOWN, GUI_INPUT_LEFT, GUI_INPUT_MAX,
    GUI_INPUT_RIGHT, GUI_INPUT_SELECT, GUI_INPUT_UP, GUI_MESSAGE_BOX_CANCEL, GUI_MESSAGE_BOX_OK,
    GuiAlignment, GuiContext, GuiFilters, GuiIcon, GuiMenu, GuiMenuItem, GuiMenuState, GuiPainter,
    GuiState, GuiVariant, GuiView, MenuExitReason, VfsType, draw_battery, draw_clock,
    refresh_directory, select_file, show_message_box, span_count_width, span_width, up_directory,
};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 240;
const CLOCK: &str = "12:34:56";

fn view() -> GuiView<'static> {
    GuiView {
        width: WIDTH,
        height: HEIGHT,
        battery_state: None,
        clock: Some(CLOCK),
    }
}

#[test]
fn font_metric_tables_match_c() {
    let _lock = oracle_lock();
    for index in 0..128u32 {
        let metric = util_gui::DEFAULT_GLYPH_METRICS[index as usize];
        assert_eq!(
            metric.width,
            unsafe { oracle_glyph_metric(index, 0) },
            "glyph {index} width"
        );
        assert_eq!(
            metric.height,
            unsafe { oracle_glyph_metric(index, 1) },
            "glyph {index} height"
        );
        assert_eq!(
            metric.padding.top,
            unsafe { oracle_glyph_metric(index, 2) },
            "glyph {index} padding top"
        );
        assert_eq!(
            metric.padding.right,
            unsafe { oracle_glyph_metric(index, 3) },
            "glyph {index} padding right"
        );
        assert_eq!(
            metric.padding.bottom,
            unsafe { oracle_glyph_metric(index, 4) },
            "glyph {index} padding bottom"
        );
        assert_eq!(
            metric.padding.left,
            unsafe { oracle_glyph_metric(index, 5) },
            "glyph {index} padding left"
        );
    }

    for index in 0..util_gui::GUI_ICON_MAX {
        let metric = util_gui::DEFAULT_ICON_METRICS[index as usize];
        assert_eq!(metric.x, unsafe { oracle_icon_metric(index, 0) });
        assert_eq!(metric.y, unsafe { oracle_icon_metric(index, 1) });
        assert_eq!(metric.width, unsafe { oracle_icon_metric(index, 2) });
        assert_eq!(metric.height, unsafe { oracle_icon_metric(index, 3) });
    }

    assert_eq!(util_gui::font_height(), unsafe { oracle_font_height() });
    for glyph in [0u32, 0x20, 0x41, 0x7F, 0x80, 0x2190, 0x1F600] {
        assert_eq!(util_gui::glyph_width(glyph), unsafe {
            oracle_glyph_width(glyph)
        });
    }
    for index in 0..=util_gui::GUI_ICON_MAX {
        let mut width = 0;
        let mut height = 0;
        unsafe { oracle_icon_metrics(index, &mut width, &mut height) };
        let rust = util_gui::icon_metrics_index(index);
        assert_eq!(rust.width as u32, width, "icon {index} width");
        assert_eq!(rust.height as u32, height, "icon {index} height");
    }
}

#[test]
fn text_measurement_matches_c() {
    let _lock = oracle_lock();
    let samples = [
        "",
        "Hello, world!",
        "\u{00e1}\u{00e9}\u{00ed}\u{00f3}\u{00fa}",
        "\u{65e5}\u{672c}\u{8a9e}",
        "\u{2190}\u{2191}\u{2192}\u{2193}",
        "\u{1}\u{8}",
        "\u{1}\u{9}",
        "\u{1}",
        "ABC\u{1}\u{8}DEF",
        "\u{232b}\u{23e9}\u{21e7}\u{21ea}\u{1f507}",
    ];
    for sample in samples {
        let c_sample = cstring(sample);
        assert_eq!(
            span_width(sample),
            unsafe { oracle_span_width(c_sample.as_ptr()) },
            "span {sample:?}"
        );
        for len in 0..=sample.len() {
            assert_eq!(
                span_count_width(sample, len),
                unsafe { oracle_span_count_width(c_sample.as_ptr(), len) },
                "span {sample:?} len {len}"
            );
        }
    }
}

#[test]
fn input_history_matches_c() {
    let _lock = oracle_lock();
    let base = cstring("");
    let params = unsafe { oracle_params_create(WIDTH, HEIGHT, base.as_ptr()) };
    let mut state = GuiState::new("");

    let mut script = Vec::new();
    for frame in 0..120 {
        script.push(match frame % 17 {
            0 => (1 << GUI_INPUT_SELECT) | (1 << GUI_INPUT_DOWN),
            1 => 0,
            2 => (1 << GUI_INPUT_UP) | (1 << GUI_INPUT_LEFT),
            3 => 1u32 << (GUI_INPUT_MAX as u32 - 1),
            _ => 1 << GUI_INPUT_RIGHT,
        });
    }
    script.extend([0u32; 60]);

    for (frame, input) in script.into_iter().enumerate() {
        let mut c_new = 0;
        let mut c_held = 0;
        unsafe { oracle_gui_poll_input(params, input, &mut c_new, &mut c_held) };
        let mut r_new = 0;
        let mut r_held = 0;
        state.poll_input(input, &mut r_new, Some(&mut r_held));
        assert_eq!(c_new, r_new, "new input at frame {frame}");
        assert_eq!(c_held, r_held, "held input at frame {frame}");
        for (index, history) in state.input_history.iter().enumerate() {
            assert_eq!(
                unsafe { oracle_input_history(params, index as u32) },
                *history,
                "history {index} at frame {frame}"
            );
        }
    }

    unsafe { oracle_gui_invalidate_keys(params) };
    state.invalidate_keys();
    for (index, history) in state.input_history.iter().enumerate() {
        assert_eq!(
            unsafe { oracle_input_history(params, index as u32) },
            *history
        );
    }
    unsafe { oracle_params_destroy(params) };
}

#[test]
fn cursor_tracking_matches_c() {
    let _lock = oracle_lock();
    let base = cstring("");
    let params = unsafe { oracle_params_create(WIDTH, HEIGHT, base.as_ptr()) };
    let mut state = GuiState::new("");
    let steps = [
        (CursorState::NotPresent, 10, 10),
        (CursorState::Down, 10, 10),
        (CursorState::Down, 12, 13),
        (CursorState::Down, 20, 20),
        (CursorState::Down, 20, 20),
        (CursorState::Up, 20, 20),
        (CursorState::NotPresent, 0, 0),
        (CursorState::Down, 50, 60),
        (CursorState::Dragging, 51, 61),
        (CursorState::Up, 51, 61),
        (CursorState::Clicked, 100, 200),
    ];
    for (cursor, x, y) in steps {
        let c_state = unsafe { oracle_gui_poll_cursor(params, cursor as i32, x, y) };
        let mut source = ScriptedSource {
            state: cursor,
            x: x as i32,
            y: y as i32,
            ..Default::default()
        };
        let mut rx = x as i32;
        let mut ry = y as i32;
        let r_state = state.poll_cursor(&mut source, &mut rx, &mut ry);
        assert_eq!(c_state, r_state as i32, "cursor state");
        assert_eq!(
            unsafe { oracle_params_cursor_state(params) },
            state.cursor_state as i32
        );
        assert_eq!(unsafe { oracle_params_cx(params) }, state.cx);
        assert_eq!(unsafe { oracle_params_cy(params) }, state.cy);
    }
    unsafe { oracle_params_destroy(params) };
}

struct OwnedStates {
    _strings: Vec<Option<std::ffi::CString>>,
    pointers: Vec<*const std::os::raw::c_char>,
}

fn states(labels: &[Option<&str>]) -> OwnedStates {
    let strings: Vec<Option<std::ffi::CString>> =
        labels.iter().map(|label| label.map(cstring)).collect();
    let pointers = strings
        .iter()
        .map(|string| {
            string
                .as_ref()
                .map_or(std::ptr::null(), |string| string.as_ptr())
        })
        .collect();
    OwnedStates {
        _strings: strings,
        pointers,
    }
}

struct MenuPair {
    c: *mut CMenu,
    rust: GuiMenu,
    c_state: *mut CMenuState,
    rust_state: GuiMenuState,
    owned_states: Vec<OwnedStates>,
}

impl MenuPair {
    fn new() -> Self {
        let title = cstring("Menu");
        let subtitle = cstring("Subtitle");
        let c = unsafe { oracle_menu_create(title.as_ptr(), subtitle.as_ptr()) };
        let mut rust = GuiMenu::new("Menu");
        rust.subtitle = Some("Subtitle".into());
        Self {
            c,
            rust,
            c_state: unsafe { oracle_menu_state_create() },
            rust_state: GuiMenuState::new(),
            owned_states: Vec::new(),
        }
    }

    fn add(&mut self, title: &str, labels: Option<&[Option<&str>]>, state: u32, readonly: bool) {
        let c_title = cstring(title);
        let index = unsafe { oracle_menu_add_item(self.c, c_title.as_ptr()) };
        assert_eq!(index, self.rust.items.len());
        unsafe {
            oracle_menu_item_set_state(self.c, index, state);
            oracle_menu_item_set_readonly(self.c, index, readonly);
        }

        let mut item = GuiMenuItem::new(title);
        item.state = state;
        item.readonly = readonly;
        if let Some(labels) = labels {
            let owned = states(labels);
            unsafe {
                oracle_menu_item_set_states(
                    self.c,
                    index,
                    owned.pointers.as_ptr(),
                    owned.pointers.len() as u32,
                );
            }
            item.valid_states = Some(
                labels
                    .iter()
                    .map(|label| label.map(str::to_string))
                    .collect(),
            );
            // The C menu keeps the pointers, so the CString storage must outlive the menu.
            self.owned_states.push(owned);
        }
        self.rust.items.push(item);
    }

    fn set_index(&mut self, index: usize) {
        unsafe { oracle_menu_set_index(self.c, index) };
        self.rust.index = index;
    }

    fn compare(&self, frame: usize) {
        assert_eq!(
            unsafe { oracle_menu_index(self.c) },
            self.rust.index,
            "index frame {frame}"
        );
        assert_eq!(
            unsafe { oracle_menu_state_start(self.c_state) },
            self.rust_state.start,
            "start frame {frame}"
        );
        assert_eq!(
            unsafe { oracle_menu_state_cursor_over(self.c_state) },
            self.rust_state.cursor_over_item,
            "cursor over frame {frame}"
        );
        assert_eq!(
            unsafe { oracle_menu_state_cursor(self.c_state) },
            self.rust_state.cursor as i32,
            "cursor frame {frame}"
        );
        let c_result = unsafe { oracle_menu_state_result(self.c_state, self.c) };
        assert_eq!(
            c_result,
            self.rust_state.result_item.unwrap_or(usize::MAX),
            "result item frame {frame}"
        );
        for index in 0..self.rust.items.len() {
            assert_eq!(
                unsafe { oracle_menu_item_state(self.c, index) },
                self.rust.items[index].state,
                "item {index} state frame {frame}"
            );
        }
    }
}

impl Drop for MenuPair {
    fn drop(&mut self) {
        unsafe {
            oracle_menu_state_destroy(self.c_state);
            oracle_menu_destroy(self.c);
        }
    }
}

fn run_menu_script(pair: &mut MenuPair, frames: &[(u32, CursorState, i32, i32)]) -> i32 {
    let base = cstring("");
    let params = unsafe { oracle_params_create(WIDTH, HEIGHT, base.as_ptr()) };
    let mut painter = RecordingPainter::new();
    let mut source = ScriptedSource::default();
    let mut gui_state = GuiState::new("");

    let mut last_reason = MenuExitReason::Continue as i32;
    for (frame, &(input, cursor, x, y)) in frames.iter().enumerate() {
        unsafe { oracle_record_clear() };
        let c_reason = unsafe {
            oracle_menu_run(
                params,
                pair.c,
                pair.c_state,
                input,
                cursor as i32,
                x.max(0) as u32,
                y.max(0) as u32,
            )
        };

        source.input = input;
        source.state = cursor;
        source.x = x;
        source.y = y;
        let r_reason = {
            let mut ctx = GuiContext::new(view(), &mut painter, &mut source, &mut gui_state);
            util_gui::menu_run(&mut pair.rust, &mut pair.rust_state, &mut ctx)
        };

        assert_eq!(
            c_reason, r_reason as i32,
            "reason frame {frame} script {input}"
        );
        let c_log = record_log();
        let r_log = painter.take_log();
        if c_log != r_log {
            let count = c_log.len().max(r_log.len());
            for index in 0..count {
                if c_log.get(index) != r_log.get(index) {
                    panic!(
                        "draw log frame {frame} index {index} (c len {}, rust len {}): c={:?} rust={:?}",
                        c_log.len(),
                        r_log.len(),
                        c_log.get(index),
                        r_log.get(index)
                    );
                }
            }
        }
        pair.compare(frame);
        last_reason = c_reason;
    }
    unsafe { oracle_params_destroy(params) };
    last_reason
}

#[test]
fn menu_navigation_and_drawing_match_c() {
    let _lock = oracle_lock();
    let mut pair = MenuPair::new();
    pair.add("Alpha", None, 0, false);
    pair.add("Volume", Some(&[Some("0"), Some("1"), Some("2")]), 1, false);
    pair.add("Read only", None, 0, true);
    pair.add("Sparse", Some(&[Some("A"), None, Some("C")]), 0, false);
    pair.add("Mode", Some(&[Some("On"), None]), 0, false);
    for index in 5..12 {
        pair.add(&format!("Item {index}"), None, 0, false);
    }
    pair.set_index(1);

    let mut frames = Vec::new();
    let actions = [
        1 << GUI_INPUT_RIGHT,
        1 << GUI_INPUT_RIGHT,
        1 << GUI_INPUT_RIGHT,
        1 << GUI_INPUT_LEFT,
        1 << GUI_INPUT_LEFT,
        1 << GUI_INPUT_LEFT,
        1 << GUI_INPUT_DOWN,
        1 << GUI_INPUT_DOWN,
        1 << GUI_INPUT_DOWN,
        1 << GUI_INPUT_UP,
        1 << GUI_INPUT_UP,
        1 << GUI_INPUT_LEFT,
        1 << GUI_INPUT_RIGHT,
        1 << GUI_INPUT_UP,
        1 << GUI_INPUT_UP,
    ];
    frames.push((0, CursorState::NotPresent, 0, 0));
    for action in actions {
        frames.push((action, CursorState::NotPresent, 0, 0));
        frames.push((0, CursorState::NotPresent, 0, 0));
    }
    // Hover item 2, release the cursor over it, then click it.
    let hover_y = 4 * 24 + 1;
    frames.push((0, CursorState::Down, 100, hover_y));
    frames.push((0, CursorState::Up, 100, hover_y));
    frames.push((0, CursorState::Clicked, 100, hover_y));
    run_menu_script(&mut pair, &frames);
}

#[test]
fn menu_exit_reasons_match_c() {
    let _lock = oracle_lock();
    for (name, input, expected) in [
        ("accept", 1 << GUI_INPUT_SELECT, MenuExitReason::ExitAccept),
        ("back", 1 << GUI_INPUT_BACK, MenuExitReason::ExitBack),
        ("cancel", 1 << GUI_INPUT_CANCEL, MenuExitReason::ExitCancel),
    ] {
        let mut pair = MenuPair::new();
        pair.add("Alpha", None, 0, false);
        pair.add("Beta", None, 0, false);
        pair.set_index(0);
        let frames = [
            (0, CursorState::NotPresent, 0, 0),
            (input, CursorState::NotPresent, 0, 0),
        ];
        let reason = run_menu_script(&mut pair, &frames);
        assert_eq!(reason, expected as i32, "{name}");
    }
}

#[test]
fn menu_variant_comparisons_match_c() {
    let _lock = oracle_lock();
    assert!(GuiVariant::Unsigned(3).is_unsigned(3));
    assert!(!GuiVariant::Unsigned(3).is_unsigned(4));
    assert!(GuiVariant::Int(-2).is_int(-2));
    assert!(GuiVariant::String("x".into()).is_string("x"));
    assert!(!GuiVariant::Pointer(0).is_unsigned(0));
    assert_eq!(
        GuiVariant::Float(1.0).kind(),
        util_gui::GuiVariantType::Float
    );
    assert_eq!(GuiIcon::Cursor.index(), 8);
    assert_eq!(GuiIcon::from_index(8), Some(GuiIcon::Cursor));
    assert_eq!(GuiIcon::from_index(util_gui::GUI_ICON_MAX), None);
}

fn populate_fs(fs: &mut FakeFs) {
    fs.add_file("root", ".hidden", "H");
    fs.add_file("root", "game2.GBA", "A");
    fs.add_file("root", "game1.gba", "A");
    fs.add_file("root", "notes.txt", "A");
    fs.add_directory("root", "sub");
    fs.add_file("root", "X.gba", "X");
    fs.add_file("root/sub/", "inner.gba", "A");
    fs.add_file("root/sub/", "other.txt", "A");
    // `_upDirectory` leaves a trailing separator, so the parent is also reachable as "root/".
    for (name, content) in [
        (".hidden", "H"),
        ("game2.GBA", "A"),
        ("game1.gba", "A"),
        ("notes.txt", "A"),
        ("X.gba", "X"),
    ] {
        fs.add_file("root/", name, content);
    }
    fs.add_directory("root/", "sub");
}

fn populate_c_fs() {
    unsafe {
        oracle_fs_reset();
        oracle_fs_add(
            cstring("root").as_ptr(),
            cstring(".hidden").as_ptr(),
            VfsType::File as i32,
            cstring("H").as_ptr(),
        );
        oracle_fs_add(
            cstring("root").as_ptr(),
            cstring("game2.GBA").as_ptr(),
            VfsType::File as i32,
            cstring("A").as_ptr(),
        );
        oracle_fs_add(
            cstring("root").as_ptr(),
            cstring("game1.gba").as_ptr(),
            VfsType::File as i32,
            cstring("A").as_ptr(),
        );
        oracle_fs_add(
            cstring("root").as_ptr(),
            cstring("notes.txt").as_ptr(),
            VfsType::File as i32,
            cstring("A").as_ptr(),
        );
        oracle_fs_add(
            cstring("root").as_ptr(),
            cstring("sub").as_ptr(),
            VfsType::Directory as i32,
            cstring("").as_ptr(),
        );
        oracle_fs_add(
            cstring("root").as_ptr(),
            cstring("X.gba").as_ptr(),
            VfsType::File as i32,
            cstring("X").as_ptr(),
        );
        oracle_fs_add(
            cstring("root/sub/").as_ptr(),
            cstring("inner.gba").as_ptr(),
            VfsType::File as i32,
            cstring("A").as_ptr(),
        );
        oracle_fs_add(
            cstring("root/sub/").as_ptr(),
            cstring("other.txt").as_ptr(),
            VfsType::File as i32,
            cstring("A").as_ptr(),
        );
        oracle_fs_add(
            cstring("root/").as_ptr(),
            cstring(".hidden").as_ptr(),
            VfsType::File as i32,
            cstring("H").as_ptr(),
        );
        oracle_fs_add(
            cstring("root/").as_ptr(),
            cstring("game2.GBA").as_ptr(),
            VfsType::File as i32,
            cstring("A").as_ptr(),
        );
        oracle_fs_add(
            cstring("root/").as_ptr(),
            cstring("game1.gba").as_ptr(),
            VfsType::File as i32,
            cstring("A").as_ptr(),
        );
        oracle_fs_add(
            cstring("root/").as_ptr(),
            cstring("notes.txt").as_ptr(),
            VfsType::File as i32,
            cstring("A").as_ptr(),
        );
        oracle_fs_add(
            cstring("root/").as_ptr(),
            cstring("sub").as_ptr(),
            VfsType::Directory as i32,
            cstring("").as_ptr(),
        );
        oracle_fs_add(
            cstring("root/").as_ptr(),
            cstring("X.gba").as_ptr(),
            VfsType::File as i32,
            cstring("X").as_ptr(),
        );
    }
}

fn no_cursor_frames(inputs: &[u32]) -> Vec<(CursorState, i32, i32)> {
    inputs
        .iter()
        .map(|_| (CursorState::NotPresent, 0, 0))
        .collect()
}

fn compare_refresh(case: &str, name: bool, contents: bool, preselect: Option<&str>) {
    let _lock = oracle_lock();
    let base = cstring("root");
    let params = unsafe { oracle_params_create(WIDTH, HEIGHT, base.as_ptr()) };
    populate_c_fs();
    let mut fs = FakeFs::new();
    populate_fs(&mut fs);

    let mut name_filter = |entry: &str| entry.ends_with(".gba");
    let mut content_filter = |file: &mut dyn std::io::Read| {
        let mut byte = [0u8; 1];
        std::io::Read::read(file, &mut byte).unwrap_or(0) == 1 && byte[0] != b'X'
    };
    let mut filters = GuiFilters {
        name: if name { Some(&mut name_filter) } else { None },
        contents: if contents {
            Some(&mut content_filter)
        } else {
            None
        },
    };

    let path = cstring("root");
    let preselect_c = preselect.map(cstring);
    let c_ok = unsafe {
        oracle_refresh_directory(
            params,
            path.as_ptr(),
            name as i32,
            contents as i32,
            preselect_c
                .as_ref()
                .map_or(std::ptr::null(), |value| value.as_ptr()),
        )
    };

    let mut files = Vec::new();
    let mut source = ScriptedSource::default();
    let mut painter = RecordingPainter::new();
    let mut state = GuiState::new("root");
    let ok = {
        let mut ctx = GuiContext::new(view(), &mut painter, &mut source, &mut state);
        refresh_directory(
            &mut fs,
            "root",
            &mut files,
            &mut filters,
            preselect,
            &mut ctx,
        )
    };
    assert_eq!(c_ok != 0, ok, "{case}: refresh result");
    let c_size = unsafe { oracle_refresh_size() };
    assert_eq!(c_size, files.len(), "{case}: item count");
    for (index, file) in files.iter().enumerate() {
        let c_title = cstr(unsafe { oracle_refresh_title(index) });
        assert_eq!(c_title, file.title, "{case}: title {index}");
        let c_kind = unsafe { oracle_refresh_kind(index) };
        let rust_kind = match file.data {
            GuiVariant::Unsigned(value) => value as i32,
            GuiVariant::Void => -1,
            _ => i32::MIN,
        };
        assert_eq!(c_kind, rust_kind, "{case}: kind {index}");
    }
    assert_eq!(
        unsafe { oracle_file_index(params) },
        state.file_index,
        "{case}: preselected index"
    );
    unsafe {
        oracle_refresh_reset();
        oracle_params_destroy(params);
    }
}

#[test]
fn file_select_refresh_matches_c() {
    compare_refresh("no filters", false, false, None);
    compare_refresh("name filter", true, false, None);
    compare_refresh("content filter", false, true, None);
    compare_refresh("both filters", true, true, None);
    compare_refresh("preselect", true, true, Some("game2.GBA"));
    compare_refresh("preselect missing", true, true, Some("missing.gba"));
    compare_refresh("preselect without filters", false, false, Some("game1.gba"));
}

fn compare_select(case: &str, frames: &[u32], name: bool, contents: bool, preselect: Option<&str>) {
    let _lock = oracle_lock();
    let base = cstring("root");
    let params = unsafe { oracle_params_create(WIDTH, HEIGHT, base.as_ptr()) };
    populate_c_fs();
    unsafe {
        oracle_frames_reset();
        for (index, input) in frames.iter().enumerate() {
            let cursor = no_cursor_frames(frames)[index];
            oracle_frames_add(
                input.to_owned(),
                cursor.0 as i32,
                cursor.1 as u32,
                cursor.2 as u32,
            );
        }
        oracle_record_clear();
    }

    let preselect_c = preselect.map(cstring);
    let mut c_out = vec![0i8; util_gui::PATH_MAX];
    let c_ok = unsafe {
        oracle_select_file(
            params,
            c_out.as_mut_ptr(),
            c_out.len(),
            name as i32,
            contents as i32,
            preselect_c
                .as_ref()
                .map_or(std::ptr::null(), |value| value.as_ptr()),
        )
    };
    let c_log = record_log();
    let c_out = cstr(c_out.as_ptr());
    let c_path = cstr(unsafe { oracle_current_path(params) });
    let c_index = unsafe { oracle_file_index(params) };

    let mut fs = FakeFs::new();
    populate_fs(&mut fs);
    let mut name_filter = |entry: &str| entry.ends_with(".gba");
    let mut content_filter = |file: &mut dyn std::io::Read| {
        let mut byte = [0u8; 1];
        std::io::Read::read(file, &mut byte).unwrap_or(0) == 1 && byte[0] != b'X'
    };
    let filters = GuiFilters {
        name: if name { Some(&mut name_filter) } else { None },
        contents: if contents {
            Some(&mut content_filter)
        } else {
            None
        },
    };
    let mut source = FrameSource::new(frames.to_vec(), no_cursor_frames(frames));
    let mut painter = RecordingPainter::new();
    let mut state = GuiState::new("root");
    let mut out = String::new();
    let ok = {
        let mut ctx = GuiContext::new(view(), &mut painter, &mut source, &mut state);
        select_file(
            &mut fs,
            filters,
            &mut out,
            util_gui::PATH_MAX,
            preselect,
            &mut ctx,
        )
    };

    assert_eq!(c_ok != 0, ok, "{case}: result");
    assert_eq!(c_out, out, "{case}: out path");
    assert_eq!(c_path, state.current_path, "{case}: current path");
    assert_eq!(c_index, state.file_index, "{case}: file index");
    let rust_log = painter.take_log();
    if c_log != rust_log {
        let count = c_log.len().max(rust_log.len());
        for index in 0..count {
            if c_log.get(index) != rust_log.get(index) {
                panic!(
                    "{case}: log index {index} (c {}, rust {}): c={:?} rust={:?}",
                    c_log.len(),
                    rust_log.len(),
                    c_log.get(index),
                    rust_log.get(index)
                );
            }
        }
    }
    unsafe { oracle_params_destroy(params) };
}

#[test]
fn file_select_navigation_matches_c() {
    compare_select(
        "preselected file",
        &[0, 1 << GUI_INPUT_SELECT],
        true,
        true,
        Some("game1.gba"),
    );
    compare_select("cancel", &[0, 1 << GUI_INPUT_CANCEL], false, false, None);
    compare_select(
        "directory then file",
        &[
            0,
            1 << GUI_INPUT_DOWN,
            0,
            1 << GUI_INPUT_DOWN,
            0,
            1 << GUI_INPUT_DOWN,
            0,
            1 << GUI_INPUT_DOWN,
            0,
            1 << GUI_INPUT_SELECT,
            0,
            1 << GUI_INPUT_DOWN,
            0,
            1 << GUI_INPUT_SELECT,
        ],
        false,
        false,
        None,
    );
    compare_select(
        "back to parent",
        &[
            0,
            1 << GUI_INPUT_DOWN,
            0,
            1 << GUI_INPUT_DOWN,
            0,
            1 << GUI_INPUT_DOWN,
            0,
            1 << GUI_INPUT_DOWN,
            0,
            1 << GUI_INPUT_SELECT,
            0,
            1 << GUI_INPUT_BACK,
            0,
            1 << GUI_INPUT_CANCEL,
        ],
        false,
        false,
        None,
    );
}

#[test]
fn draw_text_matches_c() {
    let _lock = oracle_lock();
    let samples = [
        "",
        "Hello, world!",
        "\u{2190}\u{2191}\u{2192}\u{2193}",
        "left \u{2190} right \u{2192}",
        "\u{1}\u{8}icon",
        "\u{1}\u{9}\u{1}\u{10}",
        "\u{1}\u{ff}invalid icon",
        "\u{232b}\u{23e9}\u{21e7}\u{21ea}\u{1f507}",
        "\u{65e5}\u{672c}\u{8a9e}",
        "a\u{1}",
    ];
    let aligns = [
        GuiAlignment::LEFT,
        GuiAlignment::HCENTER,
        GuiAlignment::RIGHT,
        GuiAlignment::LEFT | GuiAlignment::BOTTOM,
        GuiAlignment::HCENTER | GuiAlignment::TOP,
    ];
    for text in samples {
        let c_text = cstring(text);
        for align in aligns {
            for (x, y) in [(0i32, 24i32), (400, 48), (-10, -7)] {
                unsafe {
                    oracle_record_clear();
                    oracle_print_text(x, y, align.0 as i32, 0x80FF_8040, c_text.as_ptr());
                }
                let mut painter = RecordingPainter::new();
                painter.draw_text(x, y, align, 0x80FF_8040, text);
                assert_eq!(
                    record_log(),
                    painter.log,
                    "text {text:?} align {} at {x},{y}",
                    align.0
                );
            }
        }
    }
}

#[test]
fn battery_and_clock_match_c() {
    let _lock = oracle_lock();
    let base = cstring("");
    let params = unsafe { oracle_params_create(WIDTH, HEIGHT, base.as_ptr()) };
    let states = [
        0,
        10,
        24,
        25,
        49,
        50,
        74,
        75,
        99,
        100,
        100 | BATTERY_PERCENTAGE_VALID,
        55 | BATTERY_CHARGING,
        30 | BATTERY_CHARGING | BATTERY_FULL,
        BATTERY_CHARGING,
        BATTERY_NOT_PRESENT,
        0x7F,
    ];
    for state in states {
        unsafe {
            oracle_params_set_battery(state);
            oracle_record_clear();
            oracle_draw_battery(params);
        }
        let mut painter = RecordingPainter::new();
        draw_battery(
            &mut painter,
            &GuiView {
                width: WIDTH,
                height: HEIGHT,
                battery_state: Some(state),
                clock: None,
            },
        );
        assert_eq!(record_log(), painter.log, "battery state {state}");
    }

    unsafe {
        oracle_params_set_battery(BATTERY_NOT_PRESENT);
        oracle_record_clear();
        oracle_draw_battery(params);
    }
    let mut painter = RecordingPainter::new();
    draw_battery(
        &mut painter,
        &GuiView {
            width: WIDTH,
            height: HEIGHT,
            battery_state: None,
            clock: None,
        },
    );
    assert_eq!(record_log(), painter.log, "battery absent");

    unsafe {
        oracle_record_clear();
        oracle_draw_clock(params);
    }
    let mut painter = RecordingPainter::new();
    draw_clock(
        &mut painter,
        &GuiView {
            width: WIDTH,
            height: HEIGHT,
            battery_state: None,
            clock: Some(CLOCK),
        },
    );
    assert_eq!(record_log(), painter.log, "clock");
    unsafe { oracle_params_destroy(params) };
}

#[test]
fn up_directory_matches_c() {
    let _lock = oracle_lock();
    for path in [
        "",
        "/",
        "a",
        "a/",
        "a/b",
        "a/b/",
        "/a/b",
        "a//",
        "a//b",
        "root/sub/",
        "root/sub/file",
    ] {
        let c_path = cstring(path);
        let mut output = vec![0i8; 300];
        unsafe { oracle_up_directory(c_path.as_ptr(), output.as_mut_ptr(), output.len()) };
        let mut rust = path.to_string();
        up_directory(&mut rust);
        assert_eq!(cstr(output.as_ptr()), rust, "up from {path:?}");
    }
}

fn compare_message_box(buttons: i32, frames: i32, inputs: &[u32], message: &str) -> i32 {
    let _lock = oracle_lock();
    let base = cstring("");
    let params = unsafe { oracle_params_create(WIDTH, HEIGHT, base.as_ptr()) };
    unsafe {
        oracle_frames_reset();
        for input in inputs {
            oracle_frames_add(*input, CursorState::NotPresent as i32, 0, 0);
        }
        oracle_params_use_frames(params);
        oracle_record_clear();
    }
    let c_message = cstring(message);
    let c_reason = unsafe { oracle_show_message_box(params, buttons, frames, c_message.as_ptr()) };
    let c_log = record_log();

    let mut source = FrameSource::new(
        inputs.to_vec(),
        inputs
            .iter()
            .map(|_| (CursorState::NotPresent, 0, 0))
            .collect(),
    );
    let mut painter = RecordingPainter::new();
    let mut state = GuiState::new("");
    let r_reason = {
        let mut ctx = GuiContext::new(view(), &mut painter, &mut source, &mut state);
        show_message_box(&mut ctx, buttons, frames, message)
    };
    let rust_log = painter.take_log();
    assert_eq!(c_reason, r_reason as i32, "message box reason");
    if c_log != rust_log {
        let count = c_log.len().max(rust_log.len());
        for index in 0..count {
            if c_log.get(index) != rust_log.get(index) {
                panic!(
                    "message box log index {index} (c {}, rust {}): c={:?} rust={:?}",
                    c_log.len(),
                    rust_log.len(),
                    c_log.get(index),
                    rust_log.get(index)
                );
            }
        }
    }
    unsafe { oracle_params_destroy(params) };
    c_reason
}

#[test]
fn message_box_matches_c() {
    assert_eq!(
        compare_message_box(GUI_MESSAGE_BOX_OK, 1, &[], "Instant"),
        MenuExitReason::ExitCancel as i32
    );
    assert_eq!(
        compare_message_box(GUI_MESSAGE_BOX_OK, 0, &[0, 1 << GUI_INPUT_SELECT], "Accept"),
        MenuExitReason::ExitAccept as i32
    );
    assert_eq!(
        compare_message_box(GUI_MESSAGE_BOX_CANCEL, 0, &[0, 1 << GUI_INPUT_BACK], "Back"),
        MenuExitReason::ExitBack as i32
    );
    assert_eq!(
        compare_message_box(
            GUI_MESSAGE_BOX_OK | GUI_MESSAGE_BOX_CANCEL,
            0,
            &[0, 1 << GUI_INPUT_CANCEL],
            "Cancel"
        ),
        MenuExitReason::ExitCancel as i32
    );
    assert_eq!(
        compare_message_box(
            GUI_MESSAGE_BOX_OK,
            0,
            &[0, 1 << GUI_INPUT_BACK],
            "Back accept"
        ),
        MenuExitReason::ExitAccept as i32
    );
    assert_eq!(
        compare_message_box(
            GUI_MESSAGE_BOX_CANCEL,
            0,
            &[0, 1 << GUI_INPUT_SELECT],
            "Select cancel"
        ),
        MenuExitReason::ExitCancel as i32
    );
}

#[test]
fn keyboard_params_match_c() {
    let _lock = oracle_lock();
    let keyboard = util_gui::GuiKeyboardParams::new();
    assert_eq!(keyboard.title.len(), unsafe {
        oracle_keyboard_title_length()
    });
    assert_eq!(keyboard.result.len(), unsafe {
        oracle_keyboard_result_length()
    });
    assert_eq!(keyboard.max_len, unsafe { oracle_keyboard_max_len() });
    assert_eq!(
        keyboard.multiline,
        unsafe { oracle_keyboard_multiline() } != 0
    );
    assert_eq!(keyboard.title, "");
    assert_eq!(keyboard.result, "");
    assert_eq!(keyboard, util_gui::GuiKeyboardParams::default());
    assert_eq!(keyboard.max_len, util_gui::MAX_KEYBOARD_LEN);
}
