//! Rust port of mGBA's portable GUI helpers.
//!
//! This crate replaces four C units:
//!
//! - `src/util/gui.c`: key history, cursor drag/click tracking and `GUIKeyboardParamsInit`
//!   ([`gui`]).
//! - `src/util/gui/menu.c`: the menu item model, navigation state, layout, drawing and message
//!   box ([`menu`]).
//! - `src/util/gui/font-metrics.c` plus the measurement half of `src/util/gui/font.c`: the
//!   bitmap glyph and icon tables and span measurement ([`font_metrics`]).
//! - `src/util/gui/file-select.c`: directory listing, name/content filtering, sorting and the
//!   interactive selector ([`file_select`]).
//!
//! Platform functions become a [`gui::GuiPainter`] implemented by the host. The bitmap metrics
//! in [`font_metrics`] reuse [`util_image::Size`] for icon boxes and mirror the Switch/Wii
//! backend's 2x scale and 24-pixel line height, so menu geometry is deterministic without a
//! platform. [`gui::GuiView::clock`] is the only host-supplied piece of a frame's content.
//!
//! # Differential oracle
//!
//! `build.rs` compiles the C units, `string.c` and `tests/support/oracle.c`. The oracle supplies
//! the platform font primitives, a fixed clock, a fake `VDir` file system and a recording painter
//! that serializes every draw call. Tests drive the same scripts through the C and Rust APIs and
//! compare the call logs, menu state, font tables and selector outcomes.

#![forbid(unsafe_code)]

pub mod file_select;
pub mod font_metrics;
pub mod gui;
pub mod menu;

mod icons {
    include!(concat!(env!("OUT_DIR"), "/gui_icons.rs"));
}

pub use file_select::{
    GuiDirEntry, GuiDirectory, GuiFileSystem, GuiFilters, VfsType, refresh_directory, select_file,
    up_directory,
};
pub use font_metrics::{
    DEFAULT_GLYPH_METRICS, DEFAULT_ICON_METRICS, GLYPH_HEIGHT, GLYPH_SCALE, GlyphMetric,
    IconMetric, Padding, font_height, glyph_width, icon_metrics, icon_metrics_index,
    span_count_width, span_width,
};
pub use gui::{
    BATTERY_CHARGING, BATTERY_EMPTY, BATTERY_FULL, BATTERY_HALF, BATTERY_HIGH, BATTERY_LOW,
    BATTERY_NOT_PRESENT, BATTERY_PERCENTAGE_VALID, BATTERY_VALUE, CursorState, GUI_INPUT_BACK,
    GUI_INPUT_CANCEL, GUI_INPUT_DOWN, GUI_INPUT_LEFT, GUI_INPUT_MAX, GUI_INPUT_RIGHT,
    GUI_INPUT_SELECT, GUI_INPUT_UP, GUI_INPUT_USER_START, Gui9SliceStyle, GuiAlignment, GuiContext,
    GuiInputSource, GuiKeyboardParams, GuiOrientation, GuiPainter, GuiState, GuiView, KEY_DELAY,
    KEY_REPEAT, KeyboardStatus, MAX_KEYBOARD_LEN, MAX_KEYBOARD_TITLE_LEN, PATH_MAX, draw_battery,
    draw_clock, truncate_path,
};
pub use icons::GuiIcon;
pub use menu::{
    GUI_MESSAGE_BOX_CANCEL, GUI_MESSAGE_BOX_OK, GuiBackground, GuiMenu, GuiMenuItem,
    GuiMenuSavedState, GuiMenuState, GuiShowResult, GuiVariant, GuiVariantType, MenuExitReason,
    MenuLayout, draw_menu, menu_layout, menu_poll_input, menu_run, next_state, prev_state,
    show_menu, show_message_box,
};

/// `GUI_ICON_MAX`.
pub const GUI_ICON_MAX: u32 = GuiIcon::COUNT;
