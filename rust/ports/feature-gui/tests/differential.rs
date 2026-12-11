//! Differential tests: the C GUI helpers run through scripted menus, the Rust port through
//! the equivalent data model.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;
use std::sync::Mutex;

use cheats::CheatDevice;
use core_config::CoreConfig;
use core_input::{InputMap, PlatformInfo};
use feature_gui::cheats::{
    CheatData, CheatMenuItem, apply_editor, editor_menu, set_list_menu, set_name, sync_set_enabled,
    view_menu,
};
use feature_gui::config::{
    ConfigItem, ConfigMenu, ConfigOutcome, Variant, bios_named, runner_config,
};
use feature_gui::remap::{GuiInputKeys, RemapData, RemapItem, RemapMenu, UNMAPPED};

#[repr(C)]
struct OracleConfig {
    _private: [u8; 0],
}

#[repr(C)]
struct OracleRemap {
    _private: [u8; 0],
}

#[repr(C)]
struct OracleCheats {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn oracle_config_new(port: *const c_char, ini: *const c_void, size: usize)
    -> *mut OracleConfig;
    fn oracle_config_free(config: *mut OracleConfig);
    fn oracle_config_run(config: *mut OracleConfig, script: *const c_char) -> c_int;
    fn oracle_config_select_path(path: *const c_char);
    fn oracle_config_bios_results() -> *const c_char;
    fn oracle_config_saved_size(config: *mut OracleConfig) -> usize;
    fn oracle_config_saved_copy(
        config: *mut OracleConfig,
        out: *mut c_void,
        capacity: usize,
    ) -> usize;
    fn oracle_config_save_count(config: *mut OracleConfig) -> c_int;

    fn oracle_remap_new() -> *mut OracleRemap;
    fn oracle_remap_free(remap: *mut OracleRemap);
    fn oracle_remap_bind(remap: *mut OracleRemap, which: c_int, key: c_int, input: c_int);
    fn oracle_remap_run(remap: *mut OracleRemap, script: *const c_char) -> c_int;
    fn oracle_remap_binding(remap: *mut OracleRemap, which: c_int, input: c_int) -> c_int;

    fn oracle_cheats_new() -> *mut OracleCheats;
    fn oracle_cheats_free(cheats: *mut OracleCheats);
    fn oracle_cheats_run(
        cheats: *mut OracleCheats,
        script: *const c_char,
        keyboard: *const c_char,
    ) -> c_int;
    fn oracle_cheats_set_count(cheats: *mut OracleCheats) -> usize;
    fn oracle_cheats_set_name(
        cheats: *mut OracleCheats,
        index: usize,
        out: *mut c_char,
        capacity: usize,
    ) -> c_int;
    fn oracle_cheats_set_enabled(cheats: *mut OracleCheats, index: usize) -> c_int;
    fn oracle_cheats_line_count(cheats: *mut OracleCheats, index: usize) -> usize;
    fn oracle_cheats_line(
        cheats: *mut OracleCheats,
        index: usize,
        line: usize,
        out: *mut c_char,
        capacity: usize,
    ) -> c_int;

    fn oracle_snapshot_text(index: c_int) -> *const c_char;
}

/// The C oracle keeps its script and snapshot state in globals, so tests take turns.
static ORACLE_LOCK: Mutex<()> = Mutex::new(());

fn assert_snapshots(actual: &[Snapshot], expected: &[Snapshot]) {
    if actual == expected {
        return;
    }
    let mut message = format!("snapshot count {} != {}\n", actual.len(), expected.len());
    for (index, (want, got)) in actual.iter().zip(expected.iter()).enumerate() {
        if want != got {
            message.push_str(&format!(
                "snapshot {index}: title {:?} != {:?}, subtitle {:?} != {:?}\n",
                want.title, got.title, want.subtitle, got.subtitle
            ));
            for (item, (a, b)) in want.items.iter().zip(got.items.iter()).enumerate() {
                if a != b {
                    message.push_str(&format!(
                        "  item {item} {:?}: state {} != {}, nStates {} != {}, type {} != {}, u {} != {}, i {} != {}, s {:?} != {:?}, valid {:?} != {:?}\n",
                        a.title, a.state, b.state, a.n_states, b.n_states, a.data_type, b.data_type,
                        a.data_u, b.data_u, a.data_i, b.data_i, a.data_s, b.data_s, a.valid, b.valid
                    ));
                }
            }
            if want.items.len() != got.items.len() {
                message.push_str(&format!(
                    "  item count {} != {}\n",
                    want.items.len(),
                    got.items.len()
                ));
            }
        }
    }
    panic!("{message}");
}

fn c_string(text: &str) -> CString {
    CString::new(text).expect("no interior NUL")
}

fn snapshot_text(index: usize) -> String {
    unsafe {
        CStr::from_ptr(oracle_snapshot_text(index as c_int))
            .to_string_lossy()
            .into_owned()
    }
}

fn snapshots(count: usize) -> Vec<Snapshot> {
    (0..count)
        .map(|index| parse_snapshot(&snapshot_text(index)))
        .collect()
}

const DATA_VOID: i32 = 0;
const DATA_UNSIGNED: i32 = 1;
const DATA_INT: i32 = 2;
const DATA_STRING: i32 = 4;
const DATA_POINTER: i32 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SnapItem {
    title: String,
    state: u32,
    n_states: u32,
    data_type: i32,
    data_u: u32,
    data_i: i32,
    data_s: String,
    valid: Vec<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    title: String,
    subtitle: String,
    items: Vec<SnapItem>,
}

fn parse_snapshot(text: &str) -> Snapshot {
    let mut snapshot = Snapshot {
        title: String::new(),
        subtitle: String::new(),
        items: Vec::new(),
    };
    for line in text.lines().filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split('\x1f').collect();
        match fields[0] {
            "MENU" => {
                snapshot.title = fields[1].to_owned();
                snapshot.subtitle = fields[2].to_owned();
            }
            "ITEM" => {
                let mut item = SnapItem {
                    title: fields[1].to_owned(),
                    state: fields[2].parse().unwrap(),
                    n_states: fields[3].parse().unwrap(),
                    data_type: fields[4].parse().unwrap(),
                    data_u: fields[5].parse().unwrap(),
                    data_i: fields[6].parse().unwrap(),
                    data_s: fields[7].to_owned(),
                    valid: if fields[8].is_empty() {
                        Vec::new()
                    } else {
                        fields[8]
                            .split('\x1e')
                            .map(|label| (label != "~").then(|| label.to_owned()))
                            .collect()
                    },
                };
                match item.data_type {
                    DATA_UNSIGNED => item.data_i = 0,
                    DATA_INT => item.data_u = 0,
                    _ => {
                        item.data_u = 0;
                        item.data_i = 0;
                    }
                }
                snapshot.items.push(item);
            }
            _ => panic!("bad snapshot line: {line:?}"),
        }
    }
    snapshot
}

fn expected_item(
    title: String,
    data_type: i32,
    data_u: u32,
    data_i: i32,
    data_s: String,
    state: u32,
    valid: Vec<Option<String>>,
) -> SnapItem {
    SnapItem {
        title,
        state,
        n_states: valid.len() as u32,
        data_type,
        data_u,
        data_i,
        data_s,
        valid,
    }
}

fn variant_fields(variant: &Variant) -> (i32, u32, i32, String) {
    match variant {
        Variant::Void => (DATA_VOID, 0, 0, String::new()),
        Variant::UInt(value) => (DATA_UNSIGNED, *value, 0, String::new()),
        Variant::Int(value) => (DATA_INT, 0, *value, String::new()),
        Variant::Float(_) => (3, 0, 0, String::new()),
        Variant::Str(value) => (DATA_STRING, 0, 0, value.clone()),
        Variant::Pointer(_) => (DATA_POINTER, 0, 0, String::new()),
    }
}

fn config_snapshot(menu: &ConfigMenu) -> Snapshot {
    Snapshot {
        title: "Configure".to_owned(),
        subtitle: String::new(),
        items: menu
            .items
            .iter()
            .map(|item| {
                let (data_type, data_u, data_i, data_s) = variant_fields(&item.data);
                expected_item(
                    item.title.clone(),
                    data_type,
                    data_u,
                    data_i,
                    data_s,
                    item.state,
                    item.valid_states.clone().unwrap_or_default(),
                )
            })
            .collect(),
    }
}

fn parse_step(step: &str) -> (String, Option<u32>) {
    match step.split_once('=') {
        Some((title, state)) => (title.to_owned(), Some(state.parse().unwrap())),
        None => (step.to_owned(), None),
    }
}

fn run_rust_config(
    menu: &mut ConfigMenu,
    config: &mut CoreConfig,
    steps: &[&str],
    selected_path: Option<&str>,
) -> Vec<Snapshot> {
    let mut out = Vec::new();
    for step in steps {
        out.push(config_snapshot(menu));
        let (title, state) = parse_step(step);
        let index = menu
            .items
            .iter()
            .position(|item| item.title == title)
            .unwrap_or_else(|| panic!("missing config item {title}"));
        if let Some(state) = state {
            menu.items[index].state = state;
        }
        match menu.select(index, config) {
            ConfigOutcome::Closed | ConfigOutcome::Save => break,
            ConfigOutcome::Bios(kind) => {
                if let Some(path) = selected_path {
                    menu.set_bios_path(kind, Some(path.to_owned()));
                }
            }
            ConfigOutcome::Continue | ConfigOutcome::Remap(_) => {}
        }
    }
    out
}

fn run_c_config(
    port: Option<&str>,
    ini: &[u8],
    steps: &[&str],
    selected_path: Option<&str>,
) -> (Vec<Snapshot>, Vec<u8>, i32) {
    let port = port.map(c_string);
    let script = c_string(&steps.join(";"));
    unsafe {
        oracle_config_select_path(ptr::null());
        if let Some(path) = selected_path {
            let path = c_string(path);
            oracle_config_select_path(path.as_ptr());
        }
        let config = oracle_config_new(
            port.as_ref().map_or(ptr::null(), |port| port.as_ptr()),
            ini.as_ptr().cast(),
            ini.len(),
        );
        assert!(!config.is_null());
        let count = oracle_config_run(config, script.as_ptr());
        let snapshots = snapshots(count as usize);
        let size = oracle_config_saved_size(config);
        let mut bytes = vec![0u8; size];
        if size != 0 {
            oracle_config_saved_copy(config, bytes.as_mut_ptr().cast(), size);
        }
        let save_count = oracle_config_save_count(config);
        oracle_config_free(config);
        (snapshots, bytes, save_count)
    }
}

fn ini(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut text = String::new();
    for (key, value) in entries {
        text.push_str(key);
        text.push('=');
        text.push_str(value);
        text.push('\n');
    }
    text.into_bytes()
}

#[test]
fn config_menu_states_match_c() {
    let _oracle = ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    type ConfigCase = (
        &'static [(&'static str, &'static str)],
        &'static [&'static str],
    );
    let cases: &[ConfigCase] = &[
        (&[], &["Cancel"]),
        (
            &[
                ("frameskip", "2"),
                ("fpsCounter", "1"),
                ("showOSD", "0"),
                ("autosave", "0"),
                ("autoload", "0"),
                ("mute", "1"),
                ("fastForwardMute", "1"),
                ("useBios", "0"),
                ("interframeBlending", "1"),
                ("sgb.model", "SGB"),
                ("sgb.borders", "0"),
                ("sgb.borderCrop", "1"),
                ("gb.pal", "17"),
                ("gba.bios", "old.gba"),
                ("custom", "7"),
            ],
            &["Cancel"],
        ),
        (
            &[("frameskip", "9"), ("gb.pal", "53")],
            &["Frameskip", "Frameskip", "GB palette", "Mute", "Cancel"],
        ),
    ];
    for (entries, steps) in cases {
        let data = ini(entries);
        let (c_snapshots, _, save_count) = run_c_config(None, &data, steps, None);
        assert_eq!(save_count, 0);
        let mut config = runner_config(None, true);
        assert!(config.load_bytes(&data));
        let mut menu = ConfigMenu::new(None, &[]);
        menu.load_states(&config);
        let rust_snapshots = run_rust_config(&mut menu, &mut config, steps, None);
        assert_snapshots(&rust_snapshots, &c_snapshots);
    }
}

#[test]
fn config_save_bytes_match_c() {
    let _oracle = ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    type ConfigCase = (
        &'static [(&'static str, &'static str)],
        &'static [&'static str],
    );
    let cases: &[ConfigCase] = &[
        (
            &[],
            &[
                "Frameskip",
                "Frameskip",
                "Show framerate",
                "Mute",
                "Use BIOS if found",
                "Save",
            ],
        ),
        (
            &[("frameskip", "2"), ("gb.pal", "5"), ("sgb.model", "DMG")],
            &["Frameskip", "GB palette", "Enable SGB features", "Save"],
        ),
    ];
    for (entries, steps) in cases {
        let data = ini(entries);
        let (c_snapshots, c_bytes, save_count) = run_c_config(None, &data, steps, None);
        assert_eq!(save_count, 1);
        let mut config = runner_config(None, true);
        assert!(config.load_bytes(&data));
        let mut menu = ConfigMenu::new(None, &[]);
        menu.load_states(&config);
        let rust_snapshots = run_rust_config(&mut menu, &mut config, steps, None);
        assert_snapshots(&rust_snapshots, &c_snapshots);
        assert_eq!(config.save_bytes(), c_bytes);
    }
}

#[test]
fn config_save_with_port_matches_c() {
    let _oracle = ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let data = ini(&[("frameskip", "3"), ("mute", "1")]);
    let steps = &["Frameskip", "Save"];
    let (c_snapshots, c_bytes, save_count) = run_c_config(Some("gui-test"), &data, steps, None);
    assert_eq!(save_count, 1);
    let mut config = runner_config(Some("gui-test"), true);
    assert!(config.load_bytes(&data));
    let mut menu = ConfigMenu::new(None, &[]);
    menu.load_states(&config);
    let rust_snapshots = run_rust_config(&mut menu, &mut config, steps, None);
    assert_snapshots(&rust_snapshots, &c_snapshots);
    assert_eq!(config.save_bytes(), c_bytes);
}

#[test]
fn config_bios_path_and_filter_match_c() {
    let _oracle = ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let data = ini(&[]);
    let steps = &["Select GBA BIOS path", "Save"];
    let selected = Some("C:/bios/gba.bios");
    let (c_snapshots, c_bytes, save_count) = run_c_config(None, &data, steps, selected);
    assert_eq!(save_count, 1);
    let filter_results = unsafe {
        CStr::from_ptr(oracle_config_bios_results())
            .to_string_lossy()
            .into_owned()
    };
    let probes = [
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
    ];
    let expected: String = probes
        .iter()
        .map(|probe| format!("{probe}={};\n", i32::from(bios_named(probe))))
        .collect::<String>()
        .replace('\n', "");
    assert_eq!(filter_results, expected);

    let mut config = runner_config(None, true);
    assert!(config.load_bytes(&data));
    let mut menu = ConfigMenu::new(None, &[]);
    menu.load_states(&config);
    let rust_snapshots = run_rust_config(&mut menu, &mut config, steps, selected);
    assert_snapshots(&rust_snapshots, &c_snapshots);
    assert_eq!(config.save_bytes(), c_bytes);
    assert_eq!(config.get_value("gba.bios"), selected);
}

#[test]
fn config_bios_filter_without_selection_matches_c() {
    let _oracle = ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let data = ini(&[]);
    let steps = &["Select GB BIOS path", "Cancel"];
    let (c_snapshots, c_bytes, save_count) = run_c_config(None, &data, steps, None);
    assert_eq!(save_count, 0);
    assert!(c_bytes.is_empty());
    let mut config = runner_config(None, true);
    assert!(config.load_bytes(&data));
    let mut menu = ConfigMenu::new(None, &[]);
    menu.load_states(&config);
    let rust_snapshots = run_rust_config(&mut menu, &mut config, steps, None);
    assert_snapshots(&rust_snapshots, &c_snapshots);
}

#[test]
fn config_extra_and_key_sources_follow_c_layout() {
    let sources = [
        GuiInputKeys {
            name: "Pad".to_owned(),
            id: 1,
            key_names: vec![Some("A".to_owned())],
        },
        GuiInputKeys {
            name: "Keyboard".to_owned(),
            id: 2,
            key_names: vec![Some("B".to_owned())],
        },
    ];
    let extra = [ConfigItem {
        title: "Extra".to_owned(),
        data: Variant::Str("extra".to_owned()),
        state: 1,
        valid_states: Some(vec![Some("Off".to_owned()), Some("On".to_owned())]),
        state_mappings: None,
    }];
    let menu = ConfigMenu::new(Some(&sources), &extra);
    assert_eq!(menu.key_source_ids, vec![1, 2]);
    let remap = menu
        .items
        .iter()
        .find(|item| item.title == "Remap controls")
        .unwrap();
    assert_eq!(
        remap.valid_states,
        Some(vec![Some("Pad".to_owned()), Some("Keyboard".to_owned()),])
    );
    assert_eq!(menu.items[menu.items.len() - 3].title, "Extra");
    assert_eq!(menu.items[menu.items.len() - 2].title, "Save");
    assert_eq!(menu.items[menu.items.len() - 1].title, "Cancel");
}

fn remap_fixture() -> (InputMap, InputMap, GuiInputKeys) {
    let game_info = PlatformInfo::new(
        "game",
        ["A", "B", "Select", "Start", "Right", "Left", "Up", "Down"],
    );
    let gui_ids: Vec<String> = vec![
        "Select",
        "Back",
        "Cancel",
        "Up",
        "Down",
        "Left",
        "Right",
        "",
        "Increase solar brightness",
        "Decrease solar brightness",
        "Screen mode",
        "Take screenshot",
        "Fast forward (held)",
        "Fast forward (toggle)",
        "Mute (toggle)",
    ]
    .into_iter()
    .chain(std::iter::repeat_n("", 17))
    .map(str::to_owned)
    .collect();
    let gui_info = PlatformInfo::new("gui", gui_ids);
    let keys = GuiInputKeys {
        name: "Keyboard".to_owned(),
        id: 1,
        key_names: [
            "Key A",
            "Key B",
            "Key Select",
            "Key Start",
            "Key Right",
            "Key Left",
            "Key Up",
            "Key Down",
        ]
        .into_iter()
        .map(|name| Some(name.to_owned()))
        .collect(),
    };
    let mut game = InputMap::new(game_info);
    let mut gui = InputMap::new(gui_info);
    for index in 0..8 {
        game.bind_key(1, index, index);
        gui.bind_key(1, 100 + index, index);
    }
    (game, gui, keys)
}

fn remap_fields(data: RemapData) -> (i32, u32, i32) {
    match data {
        RemapData::None => (DATA_VOID, 0, 0),
        RemapData::GameKey(index) => (DATA_UNSIGNED, 0x20 + index as u32 + 1, 0),
        RemapData::InterfaceKey(index) => (DATA_UNSIGNED, index as u32 + 1, 0),
        RemapData::Save => (DATA_INT, 0, -2),
        RemapData::Cancel => (DATA_INT, 0, -1),
    }
}

fn remap_snapshot(menu: &RemapMenu) -> Snapshot {
    Snapshot {
        title: "Remap keys".to_owned(),
        subtitle: String::new(),
        items: menu
            .items
            .iter()
            .map(|item| {
                let (data_type, data_u, data_i) = remap_fields(item.data);
                expected_item(
                    item.title.clone(),
                    data_type,
                    data_u,
                    data_i,
                    String::new(),
                    item.state,
                    item.valid_states.clone().unwrap_or_default(),
                )
            })
            .collect(),
    }
}

fn run_rust_remap(
    menu: &mut RemapMenu,
    game: &mut InputMap,
    gui: &mut InputMap,
    steps: &[&str],
) -> (Vec<Snapshot>, feature_gui::remap::RemapReport) {
    let mut out = Vec::new();
    let mut report = feature_gui::remap::RemapReport::default();
    for step in steps {
        out.push(remap_snapshot(menu));
        let (title, state) = parse_step(step);
        let index = if let Some(index) = title.strip_prefix('#') {
            index.parse::<usize>().unwrap()
        } else {
            menu.items
                .iter()
                .position(|item| item.title == title)
                .unwrap_or_else(|| panic!("missing remap item {title}"))
        };
        if let Some(state) = state {
            menu.items[index].state = state;
        }
        match menu.items[index].data {
            RemapData::Cancel => break,
            RemapData::Save => {
                report = menu.apply(game, gui);
                break;
            }
            _ => {}
        }
    }
    (out, report)
}

fn run_c_remap(
    game: &InputMap,
    gui: &InputMap,
    steps: &[&str],
) -> (Vec<Snapshot>, Vec<i32>, Vec<i32>) {
    let script = c_string(&steps.join(";"));
    unsafe {
        let remap = oracle_remap_new();
        assert!(!remap.is_null());
        for index in 0..game.info().n_keys() {
            oracle_remap_bind(
                remap,
                0,
                game.query_binding(1, index as i32),
                index as c_int,
            );
        }
        for index in 0..gui.info().n_keys() {
            oracle_remap_bind(remap, 1, gui.query_binding(1, index as i32), index as c_int);
        }
        let count = oracle_remap_run(remap, script.as_ptr());
        let snapshots = snapshots(count as usize);
        let game_bindings = (0..game.info().n_keys())
            .map(|index| oracle_remap_binding(remap, 0, index as c_int))
            .collect();
        let gui_bindings = (0..gui.info().n_keys())
            .map(|index| oracle_remap_binding(remap, 1, index as c_int))
            .collect();
        oracle_remap_free(remap);
        (snapshots, game_bindings, gui_bindings)
    }
}

#[test]
fn remap_menu_matches_c() {
    let _oracle = ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let (game, gui, keys) = remap_fixture();
    let steps = &["#25"];
    let (c_snapshots, c_game, c_gui) = run_c_remap(&game, &gui, steps);
    let mut rust_game = game;
    let mut rust_gui = gui;
    let mut menu = RemapMenu::new(&rust_game, &rust_gui, &keys);
    let (rust_snapshots, report) = run_rust_remap(&mut menu, &mut rust_game, &mut rust_gui, steps);
    assert_snapshots(&rust_snapshots, &c_snapshots);
    assert_eq!(
        (0..rust_game.info().n_keys())
            .map(|index| rust_game.query_binding(1, index as i32))
            .collect::<Vec<_>>(),
        c_game
    );
    assert_eq!(
        (0..rust_gui.info().n_keys())
            .map(|index| rust_gui.query_binding(1, index as i32))
            .collect::<Vec<_>>(),
        c_gui
    );
    assert!(report.game_changes.is_empty());
}

#[test]
fn remap_save_matches_c() {
    let _oracle = ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let (game, gui, keys) = remap_fixture();
    let steps = &["A=3", "B=0", "Select=5", "Back=8", "Screen mode=2", "#24"];
    let (c_snapshots, c_game, c_gui) = run_c_remap(&game, &gui, steps);
    let mut rust_game = game;
    let mut rust_gui = gui;
    let mut menu = RemapMenu::new(&rust_game, &rust_gui, &keys);
    let (rust_snapshots, report) = run_rust_remap(&mut menu, &mut rust_game, &mut rust_gui, steps);
    assert_snapshots(&rust_snapshots, &c_snapshots);
    assert_eq!(
        (0..rust_game.info().n_keys())
            .map(|index| rust_game.query_binding(1, index as i32))
            .collect::<Vec<_>>(),
        c_game
    );
    assert_eq!(
        (0..rust_gui.info().n_keys())
            .map(|index| rust_gui.query_binding(1, index as i32))
            .collect::<Vec<_>>(),
        c_gui
    );
    assert_eq!(report.game_changes, vec![(0, 2), (1, -1), (2, 4)]);
    assert_eq!(report.interface_changes, vec![(1, 7), (10, 1)]);
    assert_eq!(
        report.game_conflicts,
        vec![feature_gui::remap::Conflict {
            key: 4,
            slots: vec![2, 4],
        }]
    );
    assert!(report.interface_conflicts.is_empty());
    assert_eq!(
        report.cross_conflicts,
        vec![feature_gui::remap::CrossConflict {
            key: 7,
            game_slot: 7,
            interface_slot: 1,
        }]
    );
}

fn cheat_item_snapshot(item: &CheatMenuItem) -> SnapItem {
    let (data_type, data_u, data_i) = match &item.data {
        CheatData::None => (DATA_VOID, 0, 0),
        CheatData::Action(action) => (DATA_UNSIGNED, action.value(), 0),
        CheatData::Set(_) => (DATA_POINTER, 0, 0),
        CheatData::Back => (DATA_INT, 0, -1),
    };
    expected_item(
        item.title.clone(),
        data_type,
        data_u,
        data_i,
        String::new(),
        item.state,
        item.valid_states
            .map(|states| {
                states
                    .iter()
                    .map(|state| Some((*state).to_owned()))
                    .collect()
            })
            .unwrap_or_default(),
    )
}

fn cheat_snapshot(title: &str, subtitle: &str, items: &[CheatMenuItem]) -> Snapshot {
    Snapshot {
        title: title.to_owned(),
        subtitle: subtitle.to_owned(),
        items: items.iter().map(cheat_item_snapshot).collect(),
    }
}

fn cheat_main_snapshot(device: &CheatDevice) -> Snapshot {
    cheat_snapshot("Cheats", "", &set_list_menu(device))
}

fn cheat_editor_snapshot(device: &CheatDevice, index: usize) -> Snapshot {
    let set = &device.sets[index];
    cheat_snapshot("Edit cheat", set_name(set), &editor_menu(set))
}

fn cheat_view_snapshot(device: &CheatDevice, index: usize) -> Snapshot {
    let set = &device.sets[index];
    cheat_snapshot("View cheat", set_name(set), &view_menu(set))
}

fn c_cheat_sets(cheats: *mut OracleCheats) -> Vec<(String, bool, Vec<String>)> {
    let mut sets = Vec::new();
    unsafe {
        let count = oracle_cheats_set_count(cheats);
        for index in 0..count {
            let mut name = vec![0u8; 256];
            oracle_cheats_set_name(cheats, index, name.as_mut_ptr().cast(), name.len());
            let name = CStr::from_ptr(name.as_ptr().cast())
                .to_string_lossy()
                .into_owned();
            let enabled = oracle_cheats_set_enabled(cheats, index) != 0;
            let line_count = oracle_cheats_line_count(cheats, index);
            let mut lines = Vec::new();
            for line in 0..line_count {
                let mut text = vec![0u8; 256];
                oracle_cheats_line(cheats, index, line, text.as_mut_ptr().cast(), text.len());
                lines.push(
                    CStr::from_ptr(text.as_ptr().cast())
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            sets.push((name, enabled, lines));
        }
    }
    sets
}

fn rust_cheat_sets(device: &CheatDevice) -> Vec<(String, bool, Vec<String>)> {
    device
        .sets
        .iter()
        .map(|set| {
            (
                set_name(set).to_owned(),
                set.data.enabled,
                set.data.lines.clone(),
            )
        })
        .collect()
}

#[test]
fn cheat_editor_add_rename_view_delete_matches_c() {
    let _oracle = ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let steps = [
        "Add new cheat set",
        "Add line",
        ">View lines",
        "Rename",
        "Back",
        "Renamed",
        "Delete",
        "Back",
    ];
    let keyboard = ["Test Set", "01234567:01", "Renamed"];
    let script = c_string(&steps.join(";"));
    let keyboard = c_string(&keyboard.join(";"));
    let (c_snapshots, c_sets) = unsafe {
        let cheats = oracle_cheats_new();
        assert!(!cheats.is_null());
        let count = oracle_cheats_run(cheats, script.as_ptr(), keyboard.as_ptr());
        let snapshots = snapshots(count as usize);
        let sets = c_cheat_sets(cheats);
        oracle_cheats_free(cheats);
        (snapshots, sets)
    };

    let mut device = CheatDevice::gba();
    let mut expected = Vec::new();
    expected.push(cheat_main_snapshot(&device));
    let index = feature_gui::cheats::add_set_from_text(&mut device, "Test Set");
    expected.push(cheat_editor_snapshot(&device, index));
    let outcome = apply_editor(
        &mut device,
        index,
        feature_gui::cheats::CheatAction::AddLine,
        Some("01234567:01"),
    );
    assert_eq!(outcome, feature_gui::cheats::EditorOutcome::Continue);
    expected.push(cheat_editor_snapshot(&device, index));
    expected.push(cheat_view_snapshot(&device, index));
    apply_editor(
        &mut device,
        index,
        feature_gui::cheats::CheatAction::Rename,
        Some("Renamed"),
    );
    expected.push(cheat_editor_snapshot(&device, index));
    let main = set_list_menu(&device);
    expected.push(cheat_snapshot("Cheats", "", &main));
    sync_set_enabled(&mut device, &main);
    expected.push(cheat_editor_snapshot(&device, index));
    apply_editor(
        &mut device,
        index,
        feature_gui::cheats::CheatAction::Delete,
        None,
    );
    expected.push(cheat_main_snapshot(&device));

    assert_snapshots(&expected, &c_snapshots);
    assert_eq!(rust_cheat_sets(&device), c_sets);
    assert!(device.sets.is_empty());
    assert_eq!(c_sets, Vec::<(String, bool, Vec<String>)>::new());
}

#[test]
fn cheat_enable_toggle_matches_c() {
    let _oracle = ORACLE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let steps = [
        "Add new cheat set",
        "Back",
        "Toggle=0",
        "Back",
        "Toggle=1",
        "Back",
        "Back",
    ];
    let keyboard = ["Toggle"];
    let script = c_string(&steps.join(";"));
    let keyboard = c_string(&keyboard.join(";"));
    let (c_snapshots, c_sets) = unsafe {
        let cheats = oracle_cheats_new();
        assert!(!cheats.is_null());
        let count = oracle_cheats_run(cheats, script.as_ptr(), keyboard.as_ptr());
        let snapshots = snapshots(count as usize);
        let sets = c_cheat_sets(cheats);
        oracle_cheats_free(cheats);
        (snapshots, sets)
    };

    let mut device = CheatDevice::gba();
    let mut expected = Vec::new();
    expected.push(cheat_main_snapshot(&device));
    let index = feature_gui::cheats::add_set_from_text(&mut device, "Toggle");
    expected.push(cheat_editor_snapshot(&device, index));
    let mut main = set_list_menu(&device);
    expected.push(cheat_snapshot("Cheats", "", &main));
    main[index].state = 0;
    sync_set_enabled(&mut device, &main);
    expected.push(cheat_editor_snapshot(&device, index));
    let mut main = set_list_menu(&device);
    expected.push(cheat_snapshot("Cheats", "", &main));
    main[index].state = 1;
    sync_set_enabled(&mut device, &main);
    expected.push(cheat_editor_snapshot(&device, index));
    let main = set_list_menu(&device);
    expected.push(cheat_snapshot("Cheats", "", &main));

    assert_snapshots(&expected, &c_snapshots);
    assert_eq!(rust_cheat_sets(&device), c_sets);
    assert_eq!(c_sets, vec![("Toggle".to_owned(), true, Vec::new())]);
}

#[test]
fn remap_unmapped_is_the_first_state_label() {
    let (game, gui, keys) = remap_fixture();
    let menu = RemapMenu::new(&game, &gui, &keys);
    let item = menu.items.iter().find(|item| item.title == "A").unwrap();
    let states = item.valid_states.as_ref().unwrap();
    assert_eq!(states[0].as_deref(), Some(UNMAPPED));
    assert_eq!(states.len(), keys.n_keys() + 1);
    assert!(
        menu.items
            .iter()
            .any(|item: &RemapItem| item.data == RemapData::Cancel)
    );
}
