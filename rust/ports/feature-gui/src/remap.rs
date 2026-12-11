//! Port of `src/feature/gui/remap.c`.
//!
//! The menu layout and the save rule follow the C function: each row's `data` identifies an
//! input slot, its `state` is the selected key plus one (`0` is "Unmapped"), and saving binds
//! the slot to the selected key.

use core_config::CoreConfig;
use core_input::InputMap;

/// The label used for `state == 0`.
pub const UNMAPPED: &str = "Unmapped";

/// A `struct GUIInputKeys` source of mappable names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiInputKeys {
    /// Source name.
    pub name: String,
    /// Input map type id.
    pub id: u32,
    /// Key names; `None` entries mirror null C entries.
    pub key_names: Vec<Option<String>>,
}

impl GuiInputKeys {
    /// `nKeys`.
    #[must_use]
    pub fn n_keys(&self) -> usize {
        self.key_names.len()
    }

    fn valid_states(&self) -> Vec<Option<String>> {
        let mut states = Vec::with_capacity(self.key_names.len() + 1);
        states.push(Some(UNMAPPED.to_owned()));
        states.extend(self.key_names.iter().cloned());
        states
    }
}

/// Payload of a remap menu row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemapData {
    /// A read-only header or no payload.
    None,
    /// A game input slot.
    GameKey(usize),
    /// An interface input slot.
    InterfaceKey(usize),
    /// The "Save" row.
    Save,
    /// The "Cancel" row.
    Cancel,
}

/// A `struct GUIMenuItem` in the remap menu.
#[derive(Clone, Debug, PartialEq)]
pub struct RemapItem {
    /// Menu label.
    pub title: String,
    /// Input slot or command.
    pub data: RemapData,
    /// Selected key plus one, or zero for unmapped.
    pub state: u32,
    /// Key labels.
    pub valid_states: Option<Vec<Option<String>>>,
    /// Read-only header row.
    pub readonly: bool,
}

impl RemapItem {
    /// Whether this row binds a key when saved.
    #[must_use]
    pub fn is_binding(&self) -> bool {
        matches!(
            self.data,
            RemapData::GameKey(_) | RemapData::InterfaceKey(_)
        )
    }

    /// The selected key, with `-1` for unmapped.
    #[must_use]
    pub fn selected_key(&self) -> i32 {
        self.state as i64 as i32 - 1
    }
}

/// The remap menu.
#[derive(Clone, Debug, PartialEq)]
pub struct RemapMenu {
    /// Menu rows, in C order.
    pub items: Vec<RemapItem>,
    /// Input type id saved into both maps.
    pub type_id: u32,
}

impl RemapMenu {
    /// Builds the menu from the game map, the interface map and the key source.
    ///
    /// A null `keyId` is represented by an empty string; the interface loop skips those, as
    /// the C loop skips null ids.
    #[must_use]
    pub fn new(game_map: &InputMap, interface_map: &InputMap, keys: &GuiInputKeys) -> Self {
        let valid_states = keys.valid_states();
        let mut items = Vec::new();
        items.push(RemapItem {
            title: "Game keys:".to_owned(),
            data: RemapData::None,
            state: 0,
            valid_states: None,
            readonly: true,
        });
        for (index, title) in game_map.info().key_ids.iter().enumerate() {
            items.push(RemapItem {
                title: title.clone(),
                data: RemapData::GameKey(index),
                state: (game_map.query_binding(keys.id, index as i32) + 1) as u32,
                valid_states: Some(valid_states.clone()),
                readonly: false,
            });
        }
        items.push(RemapItem {
            title: "Interface keys:".to_owned(),
            data: RemapData::None,
            state: 0,
            valid_states: None,
            readonly: true,
        });
        for (index, title) in interface_map.info().key_ids.iter().enumerate() {
            if title.is_empty() {
                continue;
            }
            items.push(RemapItem {
                title: title.clone(),
                data: RemapData::InterfaceKey(index),
                state: (interface_map.query_binding(keys.id, index as i32) + 1) as u32,
                valid_states: Some(valid_states.clone()),
                readonly: false,
            });
        }
        items.push(RemapItem {
            title: "Save".to_owned(),
            data: RemapData::Save,
            state: 0,
            valid_states: None,
            readonly: false,
        });
        items.push(RemapItem {
            title: "Cancel".to_owned(),
            data: RemapData::Cancel,
            state: 0,
            valid_states: None,
            readonly: false,
        });
        Self {
            items,
            type_id: keys.id,
        }
    }

    /// Finds a row by title.
    #[must_use]
    pub fn index_of(&self, title: &str) -> Option<usize> {
        self.items.iter().position(|item| item.title == title)
    }

    /// Applies every binding row to both maps, returning the bindings that changed.
    pub fn apply(&mut self, game_map: &mut InputMap, interface_map: &mut InputMap) -> RemapReport {
        let mut report = RemapReport::default();
        let mut game_slots = Vec::new();
        let mut interface_slots = Vec::new();
        for item in &self.items {
            let key = item.selected_key();
            match item.data {
                RemapData::GameKey(slot) => {
                    let old = game_map.query_binding(self.type_id, slot as i32);
                    game_map.bind_key(self.type_id, key, slot as i32);
                    game_slots.push(slot);
                    if old != key {
                        report.game_changes.push((slot, key));
                    }
                }
                RemapData::InterfaceKey(slot) => {
                    let old = interface_map.query_binding(self.type_id, slot as i32);
                    interface_map.bind_key(self.type_id, key, slot as i32);
                    interface_slots.push(slot);
                    if old != key {
                        report.interface_changes.push((slot, key));
                    }
                }
                RemapData::None | RemapData::Save | RemapData::Cancel => {}
            }
        }
        report.game_conflicts = find_conflicts(game_map, self.type_id, &game_slots);
        report.interface_conflicts = find_conflicts(interface_map, self.type_id, &interface_slots);
        report.cross_conflicts = find_cross_conflicts(
            game_map,
            interface_map,
            self.type_id,
            &game_slots,
            &interface_slots,
        );
        report
    }
}

/// The outcome of saving the remap menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemapReport {
    /// Changed `(slot, key)` bindings in the game map.
    pub game_changes: Vec<(usize, i32)>,
    /// Changed `(slot, key)` bindings in the interface map.
    pub interface_changes: Vec<(usize, i32)>,
    /// Slots sharing one key in the game map.
    pub game_conflicts: Vec<Conflict>,
    /// Slots sharing one key in the interface map.
    pub interface_conflicts: Vec<Conflict>,
    /// Keys bound in both maps.
    pub cross_conflicts: Vec<CrossConflict>,
}

/// Several slots bound to the same key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// Shared key.
    pub key: i32,
    /// Slots bound to it.
    pub slots: Vec<usize>,
}

/// One key used by a game slot and an interface slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossConflict {
    /// Shared key.
    pub key: i32,
    /// Game slot.
    pub game_slot: usize,
    /// Interface slot.
    pub interface_slot: usize,
}

/// Finds slots that share a key. Unmapped (`-1`) slots never conflict.
#[must_use]
pub fn find_conflicts(map: &InputMap, type_id: u32, slots: &[usize]) -> Vec<Conflict> {
    let mut keys: Vec<(i32, Vec<usize>)> = Vec::new();
    for &slot in slots {
        let key = map.query_binding(type_id, slot as i32);
        if key == -1 {
            continue;
        }
        match keys.iter_mut().find(|(entry, _)| *entry == key) {
            Some((_, list)) => list.push(slot),
            None => keys.push((key, vec![slot])),
        }
    }
    keys.into_iter()
        .filter(|(_, slots)| slots.len() > 1)
        .map(|(key, slots)| Conflict { key, slots })
        .collect()
}

/// Finds keys that appear both in the game map and in the interface map.
#[must_use]
pub fn find_cross_conflicts(
    game_map: &InputMap,
    interface_map: &InputMap,
    type_id: u32,
    game_slots: &[usize],
    interface_slots: &[usize],
) -> Vec<CrossConflict> {
    let mut conflicts = Vec::new();
    for game_slot in game_slots {
        let key = game_map.query_binding(type_id, *game_slot as i32);
        if key == -1 {
            continue;
        }
        for interface_slot in interface_slots {
            if interface_map.query_binding(type_id, *interface_slot as i32) == key {
                conflicts.push(CrossConflict {
                    key,
                    game_slot: *game_slot,
                    interface_slot: *interface_slot,
                });
            }
        }
    }
    conflicts
}

/// `mInputMapSave(map, id, mCoreConfigGetInput(config))` for every id in both maps.
pub fn save_input_maps(
    config: &mut CoreConfig,
    game_input: &InputMap,
    gui_input: &InputMap,
    ids: impl IntoIterator<Item = u32>,
) {
    for id in ids {
        game_input.save(id, config.input());
        gui_input.save(id, config.input());
    }
}
