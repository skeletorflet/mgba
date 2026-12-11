//! Port of `src/feature/gui/cheats.c`.
//!
//! The cheat parsing itself lives in the [`cheats`] crate; this module only builds the menu
//! rows and applies the editor actions the C GUI performs.

use cheats::{CheatDevice, CheatSet};

/// `offOn`.
pub const OFF_ON: [&str; 2] = ["Off", "On"];

/// Index of [`CheatAction::Back`].
pub const CHEAT_BACK: u32 = 0;
/// Index of [`CheatAction::AddLine`].
pub const CHEAT_ADD_LINE: u32 = 1;
/// Index of [`CheatAction::Rename`].
pub const CHEAT_RENAME: u32 = 2;
/// Index of [`CheatAction::Delete`].
pub const CHEAT_DELETE: u32 = 3;

/// `keyboard.maxLen` for a new line.
pub const ADD_LINE_MAX_LEN: usize = 17;
/// `keyboard.maxLen` for renaming a set.
pub const RENAME_MAX_LEN: usize = 50;
/// `keyboard.maxLen` for a new set name.
pub const NEW_SET_MAX_LEN: usize = 50;
/// The initial text of the new-set keyboard.
pub const NEW_SET_DEFAULT_NAME: &str = "New cheat";

/// `enum mGUICheatAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheatAction {
    /// Return to the main menu.
    Back,
    /// Prompt for a new line.
    AddLine,
    /// Prompt for a new name.
    Rename,
    /// Remove the set.
    Delete,
}

impl CheatAction {
    /// The numeric value stored in the menu payload.
    #[must_use]
    pub fn value(self) -> u32 {
        match self {
            Self::Back => CHEAT_BACK,
            Self::AddLine => CHEAT_ADD_LINE,
            Self::Rename => CHEAT_RENAME,
            Self::Delete => CHEAT_DELETE,
        }
    }

    /// Decodes a menu payload.
    #[must_use]
    pub fn from_value(value: u32) -> Option<Self> {
        match value {
            CHEAT_BACK => Some(Self::Back),
            CHEAT_ADD_LINE => Some(Self::AddLine),
            CHEAT_RENAME => Some(Self::Rename),
            CHEAT_DELETE => Some(Self::Delete),
            _ => None,
        }
    }
}

/// Payload of a cheat menu row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheatData {
    /// Void data.
    None,
    /// An editor action.
    Action(CheatAction),
    /// A set, by index.
    Set(usize),
    /// The `-1` back command of the main menu.
    Back,
}

/// A `struct GUIMenuItem` in the cheat menus.
#[derive(Clone, Debug, PartialEq)]
pub struct CheatMenuItem {
    /// Menu label.
    pub title: String,
    /// Row payload.
    pub data: CheatData,
    /// Selected state for toggle rows.
    pub state: u32,
    /// Toggle labels.
    pub valid_states: Option<&'static [&'static str]>,
    /// `View lines` submenu rows.
    pub submenu: Option<Vec<CheatMenuItem>>,
}

impl CheatMenuItem {
    fn readonly(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            data: CheatData::None,
            state: 0,
            valid_states: None,
            submenu: None,
        }
    }

    fn action(title: impl Into<String>, action: CheatAction) -> Self {
        Self {
            title: title.into(),
            data: CheatData::Action(action),
            state: 0,
            valid_states: None,
            submenu: None,
        }
    }

    fn toggle(title: impl Into<String>, state: bool) -> Self {
        Self {
            title: title.into(),
            data: CheatData::None,
            state: u32::from(state),
            valid_states: Some(&OFF_ON),
            submenu: None,
        }
    }
}

/// The set name as the menu shows it.
#[must_use]
pub fn set_name(set: &CheatSet) -> &str {
    set.data.name.as_deref().unwrap_or("")
}

/// Builds the main "Cheats" list (`mGUIShowCheats`).
#[must_use]
pub fn set_list_menu(device: &CheatDevice) -> Vec<CheatMenuItem> {
    let mut items = Vec::with_capacity(device.sets.len() + 2);
    for (index, set) in device.sets.iter().enumerate() {
        items.push(CheatMenuItem {
            title: set_name(set).to_owned(),
            data: CheatData::Set(index),
            state: u32::from(set.data.enabled),
            valid_states: Some(&OFF_ON),
            submenu: None,
        });
    }
    items.push(CheatMenuItem::readonly("Add new cheat set"));
    items.push(CheatMenuItem {
        title: "Back".to_owned(),
        data: CheatData::Back,
        state: 0,
        valid_states: None,
        submenu: None,
    });
    items
}

/// Copies each row's toggle state back into the device (`set->enabled = item->state`).
pub fn sync_set_enabled(device: &mut CheatDevice, items: &[CheatMenuItem]) {
    for (index, set) in device.sets.iter_mut().enumerate() {
        if let Some(item) = items.get(index) {
            set.data.enabled = item.state != 0;
        }
    }
}

/// Builds the "Edit cheat" menu (`mGUIShowCheatSet`).
#[must_use]
pub fn editor_menu(set: &CheatSet) -> Vec<CheatMenuItem> {
    vec![
        CheatMenuItem::toggle("Enable", set.data.enabled),
        CheatMenuItem::action("Add line", CheatAction::AddLine),
        CheatMenuItem {
            title: "View lines".to_owned(),
            data: CheatData::None,
            state: 0,
            valid_states: None,
            submenu: Some(view_menu(set)),
        },
        CheatMenuItem::action("Rename", CheatAction::Rename),
        CheatMenuItem::action("Delete", CheatAction::Delete),
        CheatMenuItem::readonly("Back"),
    ]
}

/// Builds the read-only line list (`_rebuildCheatView`).
#[must_use]
pub fn view_menu(set: &CheatSet) -> Vec<CheatMenuItem> {
    let mut items = Vec::with_capacity(set.data.lines.len() + 1);
    for line in &set.data.lines {
        items.push(CheatMenuItem::readonly(line.clone()));
    }
    items.push(CheatMenuItem::action("Back", CheatAction::Back));
    items
}

/// Applies the "Enable" row to the set.
pub fn sync_editor_enabled(device: &mut CheatDevice, set_index: usize, items: &[CheatMenuItem]) {
    if let (Some(set), Some(item)) = (device.sets.get_mut(set_index), items.first()) {
        set.data.enabled = item.state != 0;
    }
}

/// Creates a set from the keyboard text and appends it to the device.
pub fn add_set_from_text(device: &mut CheatDevice, name: &str) -> usize {
    let set = device.create_set(Some(name));
    device.add_set(set);
    device.sets.len() - 1
}

/// Removes a set, as `CHEAT_DELETE` does.
pub fn delete_set(device: &mut CheatDevice, set_index: usize) -> bool {
    device.remove_set(set_index).is_some()
}

/// Outcome of an editor action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorOutcome {
    /// The editor should be shown again.
    Continue,
    /// The set was deleted.
    Deleted,
    /// The editor returned to the main menu.
    Closed,
}

/// Applies one editor action. `text` is the keyboard result for `AddLine` and `Rename`.
pub fn apply_editor(
    device: &mut CheatDevice,
    set_index: usize,
    action: CheatAction,
    text: Option<&str>,
) -> EditorOutcome {
    match action {
        CheatAction::AddLine => {
            if let (Some(set), Some(line)) = (device.sets.get_mut(set_index), text) {
                set.add_line(line, 0);
            }
            EditorOutcome::Continue
        }
        CheatAction::Rename => {
            if let (Some(set), Some(name)) = (device.sets.get_mut(set_index), text) {
                set.rename(Some(name));
            }
            EditorOutcome::Continue
        }
        CheatAction::Delete => {
            delete_set(device, set_index);
            EditorOutcome::Deleted
        }
        CheatAction::Back => EditorOutcome::Closed,
    }
}

/// Applies every enabled cheat set to `memory`, like the runner's cheat step.
pub fn apply_cheats(device: &mut CheatDevice, memory: &mut dyn cheats::Memory) {
    for index in 0..device.sets.len() {
        device.refresh(index, memory);
    }
}
