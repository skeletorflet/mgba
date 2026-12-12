//! Port of `src/util/gui/menu.c`.
//!
//! The menu is split into the item model ([`GuiMenuItem`]), the persistent navigation state
//! ([`GuiMenuState`]) and the per-frame steps ([`menu_poll_input`], [`draw_menu`],
//! [`menu_run`]). The C vector becomes a `Vec`, and the background callback receives the item's
//! [`GuiVariant`] instead of a raw context pointer.

use crate::GuiIcon;
use crate::gui::{
    CursorState, GUI_INPUT_BACK, GUI_INPUT_CANCEL, GUI_INPUT_DOWN, GUI_INPUT_LEFT, GUI_INPUT_RIGHT,
    GUI_INPUT_SELECT, GUI_INPUT_UP, GuiAlignment, GuiContext, GuiOrientation, GuiPainter, GuiView,
};

/// `GUI_MESSAGE_BOX_OK`.
pub const GUI_MESSAGE_BOX_OK: i32 = 1;
/// `GUI_MESSAGE_BOX_CANCEL`.
pub const GUI_MESSAGE_BOX_CANCEL: i32 = 2;

/// `enum GUIVariantType`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GuiVariantType {
    #[default]
    Void = 0,
    Unsigned = 1,
    Int = 2,
    Float = 3,
    String = 4,
    Pointer = 5,
}

/// `struct GUIVariant`.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum GuiVariant {
    #[default]
    Void,
    Unsigned(u32),
    Int(i32),
    Float(f32),
    String(String),
    Pointer(usize),
}

impl GuiVariant {
    /// The active union member.
    pub const fn kind(&self) -> GuiVariantType {
        match self {
            Self::Void => GuiVariantType::Void,
            Self::Unsigned(_) => GuiVariantType::Unsigned,
            Self::Int(_) => GuiVariantType::Int,
            Self::Float(_) => GuiVariantType::Float,
            Self::String(_) => GuiVariantType::String,
            Self::Pointer(_) => GuiVariantType::Pointer,
        }
    }

    /// `GUIVariantCompareUInt`.
    pub fn is_unsigned(&self, value: u32) -> bool {
        matches!(self, Self::Unsigned(stored) if *stored == value)
    }

    /// `GUIVariantCompareInt`.
    pub fn is_int(&self, value: i32) -> bool {
        matches!(self, Self::Int(stored) if *stored == value)
    }

    /// `GUIVariantCompareString`.
    pub fn is_string(&self, value: &str) -> bool {
        matches!(self, Self::String(stored) if stored == value)
    }
}

/// `struct GUIBackground`.
pub trait GuiBackground {
    /// `draw(background, item->data.v.p)`.
    fn draw(&self, painter: &mut dyn GuiPainter, context: &GuiVariant);
}

/// `struct GUIMenuItem`.
pub struct GuiMenuItem {
    pub title: String,
    pub data: GuiVariant,
    pub state: u32,
    /// `validStates`, with `None` for the C `NULL` entries.
    pub valid_states: Option<Vec<Option<String>>>,
    /// `stateMappings`; carried for consumers even though the menu itself does not read it.
    pub state_mappings: Vec<GuiVariant>,
    pub submenu: Option<Box<GuiMenu>>,
    pub readonly: bool,
}

impl GuiMenuItem {
    /// A plain, selectable item with no states or submenu.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            data: GuiVariant::Void,
            state: 0,
            valid_states: None,
            state_mappings: Vec::new(),
            submenu: None,
            readonly: false,
        }
    }

    /// `item->nStates`.
    pub fn n_states(&self) -> u32 {
        self.valid_states
            .as_ref()
            .map_or(0, |states| states.len() as u32)
    }

    /// The label of the current state, mirroring `validStates[state]`.
    pub fn state_label(&self) -> Option<&str> {
        let states = self.valid_states.as_ref()?;
        states.get(self.state as usize)?.as_deref()
    }
}

/// `struct GUIMenu`.
pub struct GuiMenu {
    pub title: String,
    pub subtitle: Option<String>,
    pub items: Vec<GuiMenuItem>,
    pub index: usize,
    pub background: Option<Box<dyn GuiBackground>>,
}

impl GuiMenu {
    /// A menu with no items, matching the zero-initialized C structures callers fill in.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            items: Vec::new(),
            index: 0,
            background: None,
        }
    }

    /// Appends an item and returns it for further configuration.
    pub fn add_item(&mut self, item: GuiMenuItem) -> &mut GuiMenuItem {
        self.items.push(item);
        self.items.last_mut().expect("just pushed")
    }
}

/// `struct GUIMenuSavedState`; the menu is implied by the recursive call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuiMenuSavedState {
    pub start: usize,
}

/// `struct GUIMenuState`.
#[derive(Clone, Debug, Default)]
pub struct GuiMenuState {
    pub start: usize,
    pub cursor_over_item: i32,
    pub cursor: CursorState,
    pub cx: i32,
    pub cy: i32,
    pub stack: Vec<GuiMenuSavedState>,
    /// Index of the item that triggered `ENTER`/`EXIT_ACCEPT`.
    pub result_item: Option<usize>,
}

impl GuiMenuState {
    /// `GUIMenuStateInit`.
    pub fn new() -> Self {
        Self::default()
    }

    /// `GUIMenuStateDeinit`.
    pub fn deinit(&mut self) {
        self.stack.clear();
        self.result_item = None;
    }
}

/// `enum GUIMenuExitReason`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MenuExitReason {
    Continue = 0,
    ExitAccept = 1,
    ExitBack = 2,
    ExitCancel = 3,
    Enter = 4,
}

/// Result of [`show_menu`].
///
/// `item` is the index stored in `state.result_item`, exactly like the C `*item` output. It is set
/// by `ENTER` and `EXIT_ACCEPT`; a `BACK`/`CANCEL` after entering a submenu leaves the parent
/// item's index in place, matching the C pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiShowResult {
    pub reason: MenuExitReason,
    pub item: Option<usize>,
}

/// Menu geometry used by paging and drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuLayout {
    pub line_height: u32,
    /// Rows skipped by `LEFT`/`RIGHT`, from `params->height / lineHeight` minus the four rows
    /// reserved for the title, subtitle and overlays.
    pub page_size: usize,
    /// Rows that fit between the title block and the bottom edge.
    pub items_per_screen: usize,
}

/// Computes the C menu geometry for a view.
pub fn menu_layout(view: &GuiView<'_>, painter: &dyn GuiPainter) -> MenuLayout {
    let line_height = painter.font_height().max(1);
    let mut page_size = view.height as usize / line_height as usize;
    if page_size > 4 {
        page_size -= 4;
    } else {
        page_size = 1;
    }
    let title_block = (3 * line_height) as usize;
    let items_per_screen =
        view.height.saturating_sub(title_block as u32) as usize / line_height as usize;
    MenuLayout {
        line_height,
        page_size,
        items_per_screen,
    }
}

/// `_itemNext`.
pub fn next_state(item: &mut GuiMenuItem, wrap: bool) {
    let Some(states) = item.valid_states.as_ref() else {
        return;
    };
    let count = states.len() as u32;
    if count == 0 {
        return;
    }
    if wrap || item.state < count - 1 {
        let old_state = item.state;
        loop {
            item.state += 1;
            if item.state >= count {
                item.state -= count;
            }
            if states[item.state as usize].is_some() || item.state >= count - 1 {
                break;
            }
        }
        if states[item.state as usize].is_none() {
            item.state = old_state;
        }
    }
}

/// `_itemPrev`.
pub fn prev_state(item: &mut GuiMenuItem, wrap: bool) {
    let Some(states) = item.valid_states.as_ref() else {
        return;
    };
    let count = states.len() as u32;
    if count == 0 {
        return;
    }
    if wrap || item.state > 0 {
        let old_state = item.state;
        loop {
            if item.state > 0 {
                item.state -= 1;
            } else {
                item.state = count - 1;
            }
            if states[item.state as usize].is_some() || item.state == 0 {
                break;
            }
        }
        if states[item.state as usize].is_none() {
            item.state = old_state;
        }
    }
}

/// One frame of `GUIMenuRun`: poll input and update the selection, or return an action.
pub fn menu_poll_input(
    menu: &mut GuiMenu,
    state: &mut GuiMenuState,
    ctx: &mut GuiContext<'_>,
) -> MenuExitReason {
    let layout = menu_layout(&ctx.view, &*ctx.painter);
    let line_height = layout.line_height as i64;
    let page_size = layout.page_size;

    let mut new_input = 0;
    ctx.state
        .poll_input_from(&mut *ctx.source, &mut new_input, None);
    state.cursor = ctx
        .state
        .poll_cursor(&mut *ctx.source, &mut state.cx, &mut state.cy);

    let item_count = menu.items.len();

    if new_input & (1 << GUI_INPUT_LEFT) != 0 {
        let index = menu.index;
        let item = &mut menu.items[index];
        if item.valid_states.is_some() && !item.readonly {
            prev_state(item, false);
        } else if menu.index >= page_size {
            menu.index -= page_size;
        } else {
            menu.index = 0;
        }
    }
    if new_input & (1 << GUI_INPUT_RIGHT) != 0 {
        let index = menu.index;
        let item = &mut menu.items[index];
        if item.valid_states.is_some() && !item.readonly {
            next_state(item, false);
        } else if menu.index + page_size < item_count {
            menu.index += page_size;
        } else {
            menu.index = item_count.saturating_sub(1);
        }
    }
    if new_input & (1 << GUI_INPUT_UP) != 0 {
        if menu.index > 0 {
            menu.index -= 1;
        } else {
            menu.index = item_count.saturating_sub(1);
        }
    }
    if new_input & (1 << GUI_INPUT_DOWN) != 0 {
        if menu.index < item_count.saturating_sub(1) {
            menu.index += 1;
        } else {
            menu.index = 0;
        }
    }

    if state.cursor != CursorState::NotPresent {
        let cx = state.cx as i64;
        let cy = state.cy as i64;
        let width = ctx.view.width as i64;
        let height = ctx.view.height as i64;
        if cx < width - 16 {
            let index = cy / line_height - 2;
            if index >= 0 && index + (state.start as i64) < item_count as i64 {
                let new_index = (index + state.start as i64) as usize;
                if menu.index != new_index || state.cursor_over_item == 0 {
                    state.cursor_over_item = 1;
                }
                menu.index = new_index;
            } else {
                state.cursor_over_item = 0;
            }
        } else if state.cursor == CursorState::Down || state.cursor == CursorState::Dragging {
            if cy <= 2 * line_height && cy > line_height && menu.index > 0 {
                menu.index -= 1;
            } else if cy <= height && cy > height - line_height && menu.index + 1 < item_count {
                menu.index += 1;
            } else if cy <= height - line_height && cy > 2 * line_height {
                let location = cy - 2 * line_height;
                let scaled = location * item_count.saturating_sub(1) as i64;
                let divisor = height - 3 * line_height;
                if divisor > 0 {
                    menu.index = (scaled / divisor) as usize;
                }
            }
        }
    }

    if menu.index < state.start {
        state.start = menu.index;
    }
    while (menu.index.saturating_sub(state.start) as i64 + 4) * line_height > ctx.view.height as i64
        && state.start < item_count
    {
        state.start += 1;
    }

    if new_input & (1 << GUI_INPUT_CANCEL) != 0 {
        return MenuExitReason::ExitCancel;
    }
    if new_input & (1 << GUI_INPUT_SELECT) != 0
        || (state.cursor_over_item == 2 && state.cursor == CursorState::Clicked)
    {
        let index = menu.index;
        let item = &mut menu.items[index];
        if !item.readonly {
            if item.submenu.is_some() {
                state.result_item = Some(index);
                return MenuExitReason::Enter;
            }
            if item.valid_states.is_some() && matches!(item.data, GuiVariant::String(_)) {
                next_state(item, true);
            } else {
                state.result_item = Some(index);
                return MenuExitReason::ExitAccept;
            }
        }
    }
    if state.cursor_over_item == 1
        && (state.cursor == CursorState::Up || state.cursor == CursorState::NotPresent)
    {
        state.cursor_over_item = 2;
    }
    if new_input & (1 << GUI_INPUT_BACK) != 0 {
        return MenuExitReason::ExitBack;
    }

    MenuExitReason::Continue
}

/// `GUIMenuDraw`.
pub fn draw_menu(menu: &GuiMenu, state: &GuiMenuState, ctx: &mut GuiContext<'_>) {
    let layout = menu_layout(&ctx.view, &*ctx.painter);
    let line_height = layout.line_height as i64;
    let white = 0xFFFF_FFFF;
    ctx.painter.draw_start();
    if let Some(background) = &menu.background {
        background.draw(&mut *ctx.painter, &menu.items[menu.index].data);
    }
    ctx.painter.gui_prepare();

    let mut y = line_height as u32;
    ctx.painter
        .draw_text(0, y as i32, GuiAlignment::LEFT, white, &menu.title);
    if let Some(subtitle) = &menu.subtitle {
        ctx.painter
            .draw_text(0, (y * 2) as i32, GuiAlignment::LEFT, white, subtitle);
    }
    y += 2 * line_height as u32;

    let mut right = ctx.painter.icon_metrics(GuiIcon::ScrollbarButton).width as u32;
    let items_per_screen = layout.items_per_screen;

    let mut index = state.start;
    while index < menu.items.len() {
        let item = &menu.items[index];
        let mut color = 0xE0A0_A0A0;
        if index == menu.index {
            color = if item.readonly {
                0xD090_9090
            } else {
                0xFFFF_FFFF
            };
            ctx.painter.draw_icon(
                (line_height as f32 * 0.8) as i32,
                y as i32,
                GuiAlignment::BOTTOM | GuiAlignment::RIGHT,
                GuiOrientation::Orient0,
                color,
                GuiIcon::Pointer,
            );
        }
        let text_x = if item.readonly {
            (line_height * 3 / 2) as i32
        } else {
            line_height as i32
        };
        ctx.painter
            .draw_text(text_x, y as i32, GuiAlignment::LEFT, color, &item.title);
        if let Some(label) = item.state_label() {
            ctx.painter.draw_text(
                ctx.view.width as i32 - right as i32 - 8,
                y as i32,
                GuiAlignment::RIGHT,
                color,
                &format!("{label} "),
            );
        }
        y += line_height as u32;
        if y + line_height as u32 > ctx.view.height {
            break;
        }
        index += 1;
    }

    if items_per_screen < menu.items.len() {
        let top = 2 * line_height as u32;
        let bottom = ctx.view.height.saturating_sub(8);
        let width = ctx.painter.icon_metrics(GuiIcon::ScrollbarTrack).width as u32;
        right = right.saturating_sub(width) / 2;
        ctx.painter.draw_icon_size(
            (ctx.view.width as i64 - right as i64 - 8) as i32,
            top as i32,
            0,
            bottom.saturating_sub(top) as i32,
            0xA0FF_FFFF,
            GuiIcon::ScrollbarTrack,
        );
        ctx.painter.draw_icon(
            ctx.view.width as i32 - 8,
            top as i32,
            GuiAlignment::HCENTER | GuiAlignment::BOTTOM,
            GuiOrientation::VMirror,
            white,
            GuiIcon::ScrollbarButton,
        );
        ctx.painter.draw_icon(
            ctx.view.width as i32 - 8,
            bottom as i32,
            GuiAlignment::HCENTER | GuiAlignment::TOP,
            GuiOrientation::Orient0,
            white,
            GuiIcon::ScrollbarButton,
        );

        let span = bottom.saturating_sub(top).saturating_sub(16);
        let thumb = (menu.index as u64 * span as u64 / menu.items.len() as u64) as u32;
        ctx.painter.draw_icon(
            ctx.view.width as i32 - 8,
            (top + thumb) as i32,
            GuiAlignment::HCENTER | GuiAlignment::TOP,
            GuiOrientation::Orient0,
            white,
            GuiIcon::ScrollbarThumb,
        );
    }

    crate::gui::draw_battery(&mut *ctx.painter, &ctx.view);
    crate::gui::draw_clock(&mut *ctx.painter, &ctx.view);

    if state.cursor != CursorState::NotPresent {
        ctx.painter.draw_icon(
            state.cx,
            state.cy,
            GuiAlignment::HCENTER | GuiAlignment::TOP,
            GuiOrientation::Orient0,
            white,
            GuiIcon::Cursor,
        );
    }

    ctx.painter.gui_finish();
    ctx.painter.draw_end();
}

/// `GUIMenuRun`.
pub fn menu_run(
    menu: &mut GuiMenu,
    state: &mut GuiMenuState,
    ctx: &mut GuiContext<'_>,
) -> MenuExitReason {
    let reason = menu_poll_input(menu, state, ctx);
    if reason != MenuExitReason::Continue {
        return reason;
    }
    draw_menu(menu, state, ctx);
    MenuExitReason::Continue
}

/// `GUIShowMenu`: runs frames until an accepting, cancelling or backing-out action.
///
/// Submenus are entered recursively; the saved view position is restored on `BACK`, matching the
/// C menu stack.
pub fn show_menu(
    menu: &mut GuiMenu,
    state: &mut GuiMenuState,
    ctx: &mut GuiContext<'_>,
) -> GuiShowResult {
    *state = GuiMenuState::new();
    ctx.state.invalidate_keys();
    show_menu_inner(menu, state, ctx)
}

fn show_menu_inner(
    menu: &mut GuiMenu,
    state: &mut GuiMenuState,
    ctx: &mut GuiContext<'_>,
) -> GuiShowResult {
    loop {
        match menu_run(menu, state, ctx) {
            MenuExitReason::Continue => {}
            reason @ (MenuExitReason::ExitAccept
            | MenuExitReason::ExitCancel
            | MenuExitReason::ExitBack) => {
                return GuiShowResult {
                    reason,
                    item: state.result_item,
                };
            }
            MenuExitReason::Enter => {
                let Some(index) = state.result_item else {
                    continue;
                };
                state.stack.push(GuiMenuSavedState { start: state.start });
                state.start = 0;
                let result = {
                    let submenu = menu.items[index]
                        .submenu
                        .as_mut()
                        .expect("ENTER requires a submenu");
                    show_menu_inner(submenu, state, ctx)
                };
                match result.reason {
                    MenuExitReason::ExitAccept | MenuExitReason::ExitCancel => {
                        return GuiShowResult {
                            reason: result.reason,
                            item: state.result_item,
                        };
                    }
                    MenuExitReason::ExitBack => {
                        if let Some(saved) = state.stack.pop() {
                            state.start = saved.start;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// `GUIShowMessageBox`.
pub fn show_message_box(
    ctx: &mut GuiContext<'_>,
    buttons: i32,
    mut frames: i32,
    message: &str,
) -> MenuExitReason {
    loop {
        if frames != 0 {
            frames -= 1;
            if frames == 0 {
                break;
            }
        }
        ctx.painter.draw_start();
        ctx.painter.gui_prepare();
        let font_height = ctx.painter.font_height() as i32;
        ctx.painter.draw_text(
            ctx.view.width as i32 / 2,
            (font_height + ctx.view.height as i32) / 2,
            GuiAlignment::HCENTER,
            0xFFFF_FFFF,
            message,
        );
        ctx.painter.gui_finish();
        ctx.painter.draw_end();

        let mut input = 0;
        ctx.state
            .poll_input_from(&mut *ctx.source, &mut input, None);
        if input != 0 {
            if input & (1 << GUI_INPUT_SELECT) != 0 {
                if buttons & GUI_MESSAGE_BOX_OK != 0 {
                    return MenuExitReason::ExitAccept;
                }
                if buttons & GUI_MESSAGE_BOX_CANCEL != 0 {
                    return MenuExitReason::ExitCancel;
                }
            }
            if input & (1 << GUI_INPUT_BACK) != 0 {
                if buttons & GUI_MESSAGE_BOX_CANCEL != 0 {
                    return MenuExitReason::ExitBack;
                }
                if buttons & GUI_MESSAGE_BOX_OK != 0 {
                    return MenuExitReason::ExitAccept;
                }
            }
            if input & (1 << GUI_INPUT_CANCEL) != 0 {
                if buttons & GUI_MESSAGE_BOX_CANCEL != 0 {
                    return MenuExitReason::ExitCancel;
                }
                if buttons & GUI_MESSAGE_BOX_OK != 0 {
                    return MenuExitReason::ExitAccept;
                }
            }
        }
    }
    MenuExitReason::ExitCancel
}
