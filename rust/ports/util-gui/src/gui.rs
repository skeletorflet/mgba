//! Port of `src/util/gui.c`: input polling, cursor tracking and the painter seam.
//!
//! The C code stores callbacks and mutable state in `struct GUIParams` and calls a platform's
//! `GUIFont*` functions directly. This port keeps the state (`GuiState`), describes the backend
//! with [`GuiPainter`], and reads input through [`GuiInputSource`]. Drawing helpers dispatch
//! through the painter exactly where the C code dispatches through `params->drawStart`,
//! `params->guiPrepare` and the `GUIFont*` entry points.

use util_image::Size;

use crate::{GuiIcon, font_metrics};

/// `KEY_DELAY`: frames a key is held before it repeats.
pub const KEY_DELAY: i32 = 45;
/// `KEY_REPEAT`: repeat period after [`KEY_DELAY`].
pub const KEY_REPEAT: i32 = 5;

/// `MAX_KEYBOARD_LEN`.
pub const MAX_KEYBOARD_LEN: usize = 256;
/// `MAX_KEYBOARD_TITLE_LEN`.
pub const MAX_KEYBOARD_TITLE_LEN: usize = 128;
/// `PATH_MAX` as used by the C sources on Windows (`MAX_PATH`).
pub const PATH_MAX: usize = 260;

/// `GUI_INPUT_MAX`.
pub const GUI_INPUT_MAX: usize = 0x20;
/// `GUI_INPUT_USER_START`.
pub const GUI_INPUT_USER_START: u32 = 0x8;

/// `GUI_INPUT_SELECT`.
pub const GUI_INPUT_SELECT: u32 = 0;
/// `GUI_INPUT_BACK`.
pub const GUI_INPUT_BACK: u32 = 1;
/// `GUI_INPUT_CANCEL`.
pub const GUI_INPUT_CANCEL: u32 = 2;
/// `GUI_INPUT_UP`.
pub const GUI_INPUT_UP: u32 = 3;
/// `GUI_INPUT_DOWN`.
pub const GUI_INPUT_DOWN: u32 = 4;
/// `GUI_INPUT_LEFT`.
pub const GUI_INPUT_LEFT: u32 = 5;
/// `GUI_INPUT_RIGHT`.
pub const GUI_INPUT_RIGHT: u32 = 6;

/// `enum GUICursorState`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorState {
    #[default]
    NotPresent = 0,
    Up = 1,
    Down = 2,
    Clicked = 3,
    Dragging = 4,
}

impl CursorState {
    /// Maps an `enum GUICursorState` value.
    pub const fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Up,
            2 => Self::Down,
            3 => Self::Clicked,
            4 => Self::Dragging,
            _ => Self::NotPresent,
        }
    }
}

/// `enum GUIKeyboardStatus`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardStatus {
    Done = 0,
    Cancel = 1,
}

/// `enum GUIAlignment`.
///
/// The C enum is a bit mask: the horizontal and vertical values are combined with `|`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GuiAlignment(pub u32);

impl GuiAlignment {
    pub const LEFT: Self = Self(1);
    pub const HCENTER: Self = Self(3);
    pub const RIGHT: Self = Self(2);
    pub const TOP: Self = Self(4);
    pub const VCENTER: Self = Self(12);
    pub const BOTTOM: Self = Self(8);

    pub const fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOr for GuiAlignment {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// `enum GUIOrientation`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GuiOrientation {
    #[default]
    Orient0 = 0,
    Orient90Ccw = 1,
    Orient180 = 2,
    Orient270Ccw = 3,
    VMirror = 4,
    HMirror = 5,
}

impl GuiOrientation {
    pub const ORIENT_90_CW: Self = Self::Orient270Ccw;
    pub const ORIENT_270_CW: Self = Self::Orient90Ccw;
}

/// `enum GUI9SliceStyle`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Gui9SliceStyle {
    #[default]
    Filled = 0,
    Empty = 1,
    EmptyCapped = 2,
    FillOnly = 3,
}

/// `BATTERY_EMPTY`.
pub const BATTERY_EMPTY: i32 = 0;
/// `BATTERY_LOW`.
pub const BATTERY_LOW: i32 = 25;
/// `BATTERY_HALF`.
pub const BATTERY_HALF: i32 = 50;
/// `BATTERY_HIGH`.
pub const BATTERY_HIGH: i32 = 75;
/// `BATTERY_FULL`.
pub const BATTERY_FULL: i32 = 100;
/// `BATTERY_VALUE`.
pub const BATTERY_VALUE: i32 = 0x7F;
/// `BATTERY_PERCENTAGE_VALID`.
pub const BATTERY_PERCENTAGE_VALID: i32 = 0x80;
/// `BATTERY_CHARGING`.
pub const BATTERY_CHARGING: i32 = 0x100;
/// `BATTERY_NOT_PRESENT`.
pub const BATTERY_NOT_PRESENT: i32 = 0x200;

/// `struct GUIKeyboardParams` after `GUIKeyboardParamsInit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiKeyboardParams {
    pub title: String,
    pub result: String,
    pub max_len: usize,
    pub multiline: bool,
}

impl GuiKeyboardParams {
    /// `GUIKeyboardParamsInit`: zeroed buffers, `maxLen = sizeof(result)`.
    pub fn new() -> Self {
        Self {
            title: String::new(),
            result: String::new(),
            max_len: MAX_KEYBOARD_LEN,
            multiline: false,
        }
    }
}

impl Default for GuiKeyboardParams {
    fn default() -> Self {
        Self::new()
    }
}

/// Drawing backend, replacing the platform `GUIFont*` and draw callbacks.
///
/// Text measurement has default implementations on top of [`glyph_width`](Self::glyph_width)
/// and [`icon_metrics`](Self::icon_metrics), mirroring `GUIFontSpanWidth` and
/// `GUIFontSpanCountWidth`. [`draw_text`](Self::draw_text) mirrors `GUIFontPrint`, including its
/// icon codepoint mapping, so a backend only needs the primitive font operations.
pub trait GuiPainter {
    /// `GUIFontHeight`.
    fn font_height(&self) -> u32;

    /// `GUIFontGlyphWidth`.
    fn glyph_width(&self, glyph: u32) -> u32;

    /// `GUIFontIconMetrics` for a valid icon.
    fn icon_metrics(&self, icon: GuiIcon) -> Size;

    /// `GUIFontDrawGlyph`.
    fn draw_glyph(&mut self, x: i32, y: i32, color: u32, glyph: u32);

    /// `GUIFontDrawIcon`.
    fn draw_icon(
        &mut self,
        x: i32,
        y: i32,
        align: GuiAlignment,
        orient: GuiOrientation,
        color: u32,
        icon: GuiIcon,
    );

    /// `GUIFontDrawIconSize`.
    fn draw_icon_size(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        color: u32,
        icon: GuiIcon,
    );

    /// `params->drawStart`.
    fn draw_start(&mut self) {}

    /// `params->drawEnd`.
    fn draw_end(&mut self) {}

    /// `params->guiPrepare`.
    fn gui_prepare(&mut self) {}

    /// `params->guiFinish`.
    fn gui_finish(&mut self) {}

    /// `GUIFontIconMetrics` for a raw index; invalid icons have zero size.
    fn icon_metrics_index(&self, index: u32) -> Size {
        GuiIcon::from_index(index).map_or(Size::default(), |icon| self.icon_metrics(icon))
    }

    /// `GUIFontSpanCountWidth`.
    fn span_count_width(&self, text: &str, len: usize) -> u32 {
        font_metrics::measure(text, len, &|glyph| self.glyph_width(glyph), &|icon| {
            self.icon_metrics_index(icon).width as u32
        })
    }

    /// `GUIFontSpanWidth`.
    fn span_width(&self, text: &str) -> u32 {
        self.span_count_width(text, text.len())
    }

    /// `GUIFontPrint`: aligns the span, then draws glyphs and icon codepoints.
    fn draw_text(&mut self, mut x: i32, y: i32, align: GuiAlignment, color: u32, text: &str) {
        match align.0 & GuiAlignment::HCENTER.0 {
            value if value == GuiAlignment::HCENTER.0 => {
                x -= (self.span_width(text) / 2) as i32;
            }
            value if value == GuiAlignment::RIGHT.0 => {
                x -= self.span_width(text) as i32;
            }
            _ => {}
        }

        let bytes = text.as_bytes();
        let mut position = 0;
        while position < bytes.len() {
            let mut character = font_metrics::decode_utf8(bytes, &mut position, bytes.len());
            let mut icon = None;
            match character {
                1 => {
                    character = font_metrics::decode_utf8(bytes, &mut position, bytes.len());
                    if character < GuiIcon::COUNT {
                        icon = Some(character);
                    }
                }
                0x2190..=0x2193 => {
                    icon = Some(GuiIcon::Left as u32 + character - 0x2190);
                }
                0x232B => icon = Some(GuiIcon::Backspace as u32),
                0x23E9 => icon = Some(GuiIcon::StatusFastForward as u32),
                0x21E7 => icon = Some(GuiIcon::KbdShift as u32),
                0x21EA => icon = Some(GuiIcon::Capslock as u32),
                0x1F507 => icon = Some(GuiIcon::StatusMute as u32),
                _ => {
                    self.draw_glyph(x, y, color, character);
                    x += self.glyph_width(character) as i32;
                }
            }

            if let Some(index) = icon {
                let Some(icon) = GuiIcon::from_index(index) else {
                    continue;
                };
                self.draw_icon(
                    x,
                    y,
                    GuiAlignment::BOTTOM,
                    GuiOrientation::Orient0,
                    color,
                    icon,
                );
                x += self.icon_metrics(icon).width;
            }
        }
    }

    /// `GUIFontDraw9Slice`, kept for painter completeness.
    fn draw_9slice(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        color: u32,
        style: Gui9SliceStyle,
    ) {
        const LEFT: GuiAlignment = GuiAlignment::LEFT;
        const RIGHT: GuiAlignment = GuiAlignment::RIGHT;
        const TOP: GuiAlignment = GuiAlignment::TOP;
        const BOTTOM: GuiAlignment = GuiAlignment::BOTTOM;
        use GuiIcon::{
            NineSliceCapNee, NineSliceCapNne, NineSliceCapNnw, NineSliceCapNww, NineSliceCapSee,
            NineSliceCapSse, NineSliceCapSsw, NineSliceCapSww, NineSliceEmptyE, NineSliceEmptyN,
            NineSliceEmptyNe, NineSliceEmptyNw, NineSliceEmptyS, NineSliceEmptySe,
            NineSliceEmptySw, NineSliceEmptyW, NineSliceFillOnlyC, NineSliceFillOnlyE,
            NineSliceFillOnlyN, NineSliceFillOnlyNe, NineSliceFillOnlyNw, NineSliceFillOnlyS,
            NineSliceFillOnlySe, NineSliceFillOnlySw, NineSliceFillOnlyW, NineSliceFilledC,
            NineSliceFilledE, NineSliceFilledN, NineSliceFilledNe, NineSliceFilledNw,
            NineSliceFilledS, NineSliceFilledSe, NineSliceFilledSw, NineSliceFilledW,
        };
        match style {
            Gui9SliceStyle::Empty | Gui9SliceStyle::EmptyCapped => {
                self.draw_icon(
                    x,
                    y,
                    LEFT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceEmptyNw,
                );
                self.draw_icon(
                    x + width,
                    y,
                    RIGHT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceEmptyNe,
                );
                self.draw_icon(
                    x,
                    y + height,
                    LEFT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceEmptySw,
                );
                self.draw_icon(
                    x + width,
                    y + height,
                    RIGHT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceEmptySe,
                );
            }
            Gui9SliceStyle::Filled => {
                self.draw_icon(
                    x,
                    y,
                    LEFT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceFilledNw,
                );
                self.draw_icon(
                    x + width,
                    y,
                    RIGHT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceFilledNe,
                );
                self.draw_icon(
                    x,
                    y + height,
                    LEFT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceFilledSw,
                );
                self.draw_icon(
                    x + width,
                    y + height,
                    RIGHT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceFilledSe,
                );
            }
            Gui9SliceStyle::FillOnly => {
                self.draw_icon(
                    x,
                    y,
                    LEFT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceFillOnlyNw,
                );
                self.draw_icon(
                    x + width,
                    y,
                    RIGHT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceFillOnlyNe,
                );
                self.draw_icon(
                    x,
                    y + height,
                    LEFT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceFillOnlySw,
                );
                self.draw_icon(
                    x + width,
                    y + height,
                    RIGHT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceFillOnlySe,
                );
            }
        }

        let offset = self.icon_metrics(GuiIcon::NineSliceEmptyNw);
        let end = self.icon_metrics(GuiIcon::NineSliceEmptySe);

        match style {
            Gui9SliceStyle::Empty => {
                self.draw_icon_size(
                    x + offset.width,
                    y,
                    width - offset.width - end.width,
                    offset.height,
                    color,
                    NineSliceEmptyN,
                );
                self.draw_icon_size(
                    x,
                    y + offset.height,
                    offset.width,
                    height - offset.height - end.height,
                    color,
                    NineSliceEmptyW,
                );
                self.draw_icon_size(
                    x + offset.width,
                    y + height - end.height,
                    width - offset.width - end.width,
                    offset.height,
                    color,
                    NineSliceEmptyS,
                );
                self.draw_icon_size(
                    x + width - end.width,
                    y + offset.height,
                    offset.width,
                    height - offset.height - end.height,
                    color,
                    NineSliceEmptyE,
                );
            }
            Gui9SliceStyle::Filled => {
                self.draw_icon_size(
                    x + offset.width,
                    y,
                    width - offset.width - end.width,
                    offset.height,
                    color,
                    NineSliceFilledN,
                );
                self.draw_icon_size(
                    x,
                    y + offset.height,
                    offset.width,
                    height - offset.height - end.height,
                    color,
                    NineSliceFilledW,
                );
                self.draw_icon_size(
                    x + offset.width,
                    y + height - end.height,
                    width - offset.width - end.width,
                    offset.height,
                    color,
                    NineSliceFilledS,
                );
                self.draw_icon_size(
                    x + width - end.width,
                    y + offset.height,
                    offset.width,
                    height - offset.height - end.height,
                    color,
                    NineSliceFilledE,
                );
                self.draw_icon_size(
                    x + offset.width,
                    y + offset.height,
                    width - offset.width - end.width,
                    height - offset.height - end.height,
                    color,
                    NineSliceFilledC,
                );
            }
            Gui9SliceStyle::FillOnly => {
                self.draw_icon_size(
                    x + offset.width,
                    y,
                    width - offset.width - end.width,
                    offset.height,
                    color,
                    NineSliceFillOnlyN,
                );
                self.draw_icon_size(
                    x,
                    y + offset.height,
                    offset.width,
                    height - offset.height - end.height,
                    color,
                    NineSliceFillOnlyW,
                );
                self.draw_icon_size(
                    x + offset.width,
                    y + height - end.height,
                    width - offset.width - end.width,
                    offset.height,
                    color,
                    NineSliceFillOnlyS,
                );
                self.draw_icon_size(
                    x + width - end.width,
                    y + offset.height,
                    offset.width,
                    height - offset.height - end.height,
                    color,
                    NineSliceFillOnlyE,
                );
                self.draw_icon_size(
                    x + offset.width,
                    y + offset.height,
                    width - offset.width - end.width,
                    height - offset.height - end.height,
                    color,
                    NineSliceFillOnlyC,
                );
            }
            Gui9SliceStyle::EmptyCapped => {
                self.draw_icon(
                    x + offset.width,
                    y,
                    LEFT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceCapNnw,
                );
                self.draw_icon(
                    x,
                    y + offset.height,
                    LEFT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceCapNww,
                );
                self.draw_icon(
                    x + width - end.width,
                    y,
                    RIGHT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceCapNne,
                );
                self.draw_icon(
                    x + width,
                    y + offset.height,
                    RIGHT.or(TOP),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceCapNee,
                );
                self.draw_icon(
                    x + offset.width,
                    y + height,
                    LEFT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceCapSsw,
                );
                self.draw_icon(
                    x,
                    y + height - end.height,
                    LEFT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceCapSww,
                );
                self.draw_icon(
                    x + width - end.width,
                    y + height,
                    RIGHT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceCapSse,
                );
                self.draw_icon(
                    x + width,
                    y + height - end.height,
                    RIGHT.or(BOTTOM),
                    GuiOrientation::Orient0,
                    color,
                    NineSliceCapSee,
                );
            }
        }
    }
}

/// Input and cursor source, replacing `params->pollInput` and `params->pollCursor`.
pub trait GuiInputSource {
    /// Raw input bits, as returned by `params->pollInput(&params->keyMap)`.
    fn poll_input(&mut self) -> u32;

    /// Cursor position and state, replacing `params->pollCursor(x, y)`.
    ///
    /// Sources without a cursor return [`CursorState::NotPresent`] and leave the coordinates
    /// alone.
    fn poll_cursor(&mut self, x: &mut i32, y: &mut i32) -> CursorState;
}

/// Ramps up the input history and cursor drag tracking, replacing `struct GUIParams` state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiState {
    /// `params->basePath`.
    pub base_path: String,
    /// `params->currentPath`.
    pub current_path: String,
    /// `params->fileIndex`.
    pub file_index: usize,
    /// `params->inputHistory`.
    pub input_history: [i32; GUI_INPUT_MAX],
    /// `params->cursorState`.
    pub cursor_state: CursorState,
    /// `params->cx`.
    pub cx: i32,
    /// `params->cy`.
    pub cy: i32,
}

impl GuiState {
    /// Allocates the state and runs `GUIInit`.
    pub fn new(base_path: impl Into<String>) -> Self {
        let base_path = base_path.into();
        let mut state = Self {
            current_path: truncate_path(&base_path),
            base_path,
            file_index: 0,
            input_history: [0; GUI_INPUT_MAX],
            cursor_state: CursorState::NotPresent,
            cx: 0,
            cy: 0,
        };
        state.init();
        state
    }

    /// `GUIInit`: clear the key history and copy `basePath` into `currentPath`.
    pub fn init(&mut self) {
        self.input_history.fill(0);
        self.current_path = truncate_path(&self.base_path);
    }

    /// Rust-side counterpart of `GUIMenuStateDeinit`: release the copied state.
    ///
    /// The C program has no deinitializer for `GUIParams` because its buffers are inline; this
    /// clears the owned strings so a pooled `GuiState` does not retain them.
    pub fn deinit(&mut self) {
        self.current_path.clear();
        self.file_index = 0;
        self.invalidate_keys();
        self.cursor_state = CursorState::NotPresent;
        self.cx = 0;
        self.cy = 0;
    }

    /// `GUIPollInput`: updates the key history and reports newly-pressed and held inputs.
    pub fn poll_input(&mut self, input: u32, new_input: &mut u32, held_input: Option<&mut u32>) {
        let mut newly_pressed = 0;
        for (index, history) in self.input_history.iter_mut().enumerate() {
            let bit = 1u32 << index;
            if input & bit != 0 {
                *history = history.saturating_add(1);
            } else {
                *history = -1;
            }
            if *history == 0 || (*history >= KEY_DELAY && *history % KEY_REPEAT == 0) {
                newly_pressed |= bit;
            }
        }
        *new_input = newly_pressed;
        if let Some(held_input) = held_input {
            *held_input = input;
        }
    }

    /// `GUIPollInput` driven by an [`GuiInputSource`].
    pub fn poll_input_from(
        &mut self,
        source: &mut dyn GuiInputSource,
        new_input: &mut u32,
        held_input: Option<&mut u32>,
    ) {
        let input = source.poll_input();
        self.poll_input(input, new_input, held_input);
    }

    /// `GUIPollCursor`: turns the raw cursor state into clicks and drags.
    pub fn poll_cursor(
        &mut self,
        source: &mut dyn GuiInputSource,
        x: &mut i32,
        y: &mut i32,
    ) -> CursorState {
        let state = source.poll_cursor(x, y);
        if self.cursor_state == CursorState::Down {
            let drag_x = *x - self.cx;
            let drag_y = *y - self.cy;
            if drag_x * drag_x + drag_y * drag_y > 25 {
                self.cursor_state = CursorState::Dragging;
                return CursorState::Dragging;
            }
            if state == CursorState::Up || state == CursorState::NotPresent {
                self.cursor_state = CursorState::Up;
                return CursorState::Clicked;
            }
        } else {
            self.cx = *x;
            self.cy = *y;
        }
        if self.cursor_state == CursorState::Dragging {
            if state == CursorState::Up || state == CursorState::NotPresent {
                self.cursor_state = CursorState::Up;
                return CursorState::Up;
            }
            return CursorState::Dragging;
        }
        self.cursor_state = state;
        self.cursor_state
    }

    /// `GUIInvalidateKeys`.
    pub fn invalidate_keys(&mut self) {
        self.input_history.fill(0);
    }
}

/// Size and overlays for a frame, replacing the geometry fields of `struct GUIParams`.
#[derive(Clone, Copy, Debug, Default)]
pub struct GuiView<'a> {
    pub width: u32,
    pub height: u32,
    /// `params->batteryState()`; `None` behaves like `BATTERY_NOT_PRESENT`.
    pub battery_state: Option<i32>,
    /// Text shown by `GUIDrawClock`, e.g. `"12:34:56"`.
    ///
    /// The C code reads the host clock directly. The Rust API takes the formatted local time as
    /// a platform seam; `None` omits the clock.
    pub clock: Option<&'a str>,
}

/// The mutable half of a frame, passed to menu and file-select code.
pub struct GuiContext<'a> {
    pub view: GuiView<'a>,
    pub painter: &'a mut dyn GuiPainter,
    pub source: &'a mut dyn GuiInputSource,
    pub state: &'a mut GuiState,
}

impl<'a> GuiContext<'a> {
    pub fn new(
        view: GuiView<'a>,
        painter: &'a mut dyn GuiPainter,
        source: &'a mut dyn GuiInputSource,
        state: &'a mut GuiState,
    ) -> Self {
        Self {
            view,
            painter,
            source,
            state,
        }
    }
}

/// `GUIDrawBattery`.
pub fn draw_battery(painter: &mut dyn GuiPainter, view: &GuiView<'_>) {
    let Some(state) = view.battery_state else {
        return;
    };
    if state == BATTERY_NOT_PRESENT {
        return;
    }

    let mut color = 0xFF00_0000u32;
    if state & (BATTERY_CHARGING | BATTERY_FULL) == (BATTERY_CHARGING | BATTERY_FULL) {
        color |= 0x00FF_C060;
    } else if state & BATTERY_CHARGING != 0 {
        color |= 0x0060_FF60;
    } else if state & BATTERY_VALUE >= BATTERY_HALF {
        color |= 0x00FF_FFFF;
    } else if state & BATTERY_VALUE >= BATTERY_LOW {
        color |= 0x0030_FFFF;
    } else {
        color |= 0x0030_30FF;
    }

    let value = state & BATTERY_VALUE;
    let icon = match value - value % 25 {
        BATTERY_LOW => GuiIcon::BatteryLow,
        BATTERY_HALF => GuiIcon::BatteryHalf,
        BATTERY_HIGH => GuiIcon::BatteryHigh,
        BATTERY_FULL => GuiIcon::BatteryFull,
        _ => GuiIcon::BatteryEmpty,
    };

    let font_height = painter.font_height();
    painter.draw_icon(
        view.width as i32,
        font_height as i32 + 2,
        GuiAlignment::RIGHT | GuiAlignment::BOTTOM,
        GuiOrientation::Orient0,
        color,
        icon,
    );
    if state & BATTERY_PERCENTAGE_VALID != 0 {
        let width = painter.icon_metrics(icon).width;
        painter.draw_text(
            view.width as i32 - width,
            font_height as i32,
            GuiAlignment::RIGHT,
            color,
            &format!("{value}%"),
        );
    }
}

/// `GUIDrawClock`.
pub fn draw_clock(painter: &mut dyn GuiPainter, view: &GuiView<'_>) {
    let Some(clock) = view.clock else {
        return;
    };
    painter.draw_text(
        view.width as i32 / 2,
        painter.font_height() as i32,
        GuiAlignment::HCENTER,
        0xFFFF_FFFF,
        clock,
    );
}

/// Truncates a path to `PATH_MAX` bytes without splitting UTF-8, mirroring `strncpy`'s bound.
pub fn truncate_path(path: &str) -> String {
    path_prefix(path, PATH_MAX)
}

/// Truncates a path for a `strlcpy(dst, src, size)` copy, which reserves the terminator.
pub(crate) fn strlcpy_path(path: &str, size: usize) -> String {
    path_prefix(path, size.saturating_sub(1))
}

fn path_prefix(path: &str, max: usize) -> String {
    if path.len() <= max {
        return path.to_string();
    }
    let mut end = max;
    while !path.is_char_boundary(end) {
        end -= 1;
    }
    path[..end].to_string()
}
