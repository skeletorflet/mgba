//! Port of `src/util/gui/file-select.c`.
//!
//! The C file system is reached through `struct VDir`/`struct VFile`; this port uses the
//! [`GuiFileSystem`]/[`GuiDirectory`] traits so the listing, filtering and navigation state can
//! be driven by any backend (and by a recording test double). Rendering still goes through
//! [`GuiPainter`].

use std::cmp::Ordering;
use std::io::Read;

use crate::gui::{GUI_INPUT_CANCEL, GuiAlignment, GuiContext, PATH_MAX};
use crate::menu::{
    GuiMenu, GuiMenuItem, GuiMenuState, GuiShowResult, GuiVariant, MenuExitReason, show_menu,
};

/// `SCANNING_THRESHOLD_1`.
pub const SCANNING_THRESHOLD_1: usize = 50;
/// `SCANNING_THRESHOLD_2`.
pub const SCANNING_THRESHOLD_2: usize = 50;

/// `enum VFSType`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VfsType {
    #[default]
    Unknown = 0,
    File = 1,
    Directory = 2,
}

/// One `struct VDirEntry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiDirEntry {
    pub name: String,
    pub kind: VfsType,
}

/// `struct VDir`: lists a directory and opens files in it.
pub trait GuiDirectory {
    /// `dir->listNext(dir)`.
    fn next_entry(&mut self) -> Option<GuiDirEntry>;

    /// `dir->openFile(dir, name, O_RDONLY)`; `None` mirrors a failed open.
    fn open_file(&mut self, name: &str) -> Option<Box<dyn Read>>;
}

/// `VDirOpen`: opens a directory path.
pub trait GuiFileSystem {
    fn open_dir(&mut self, path: &str) -> Option<Box<dyn GuiDirectory>>;
}

/// `filterName` callback.
pub type NameFilter<'a> = &'a mut dyn FnMut(&str) -> bool;
/// `filterContents` callback.
pub type ContentsFilter<'a> = &'a mut dyn FnMut(&mut dyn Read) -> bool;

/// `filterName` and `filterContents` callbacks.
#[derive(Default)]
pub struct GuiFilters<'a> {
    pub name: Option<NameFilter<'a>>,
    pub contents: Option<ContentsFilter<'a>>,
}

impl GuiFilters<'_> {
    fn accepts_name(&mut self, name: &str) -> bool {
        match self.name.as_mut() {
            Some(filter) => (**filter)(name),
            None => true,
        }
    }

    fn accepts_contents(&mut self, file: &mut dyn Read) -> bool {
        match self.contents.as_mut() {
            Some(filter) => (**filter)(file),
            None => true,
        }
    }
}

/// `_upDirectory`: removes the last path component, preserving a trailing separator.
pub fn up_directory(path: &mut String) {
    match path.rfind('/') {
        None => path.clear(),
        Some(index) => {
            if index + 1 == path.len() {
                path.truncate(index);
                up_directory(path);
            } else {
                path.truncate(index + 1);
            }
        }
    }
}

/// `strcasecmp` over titles, used by the C `qsort` comparator.
fn compare_titles(left: &str, right: &str) -> Ordering {
    let mut left = left.bytes().map(|byte| byte.to_ascii_lowercase());
    let mut right = right.bytes().map(|byte| byte.to_ascii_lowercase());
    loop {
        match (left.next(), right.next()) {
            (Some(a), Some(b)) => match a.cmp(&b) {
                Ordering::Equal => {}
                other => return other,
            },
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn draw_scanning(ctx: &mut GuiContext<'_>, path: &str, line: &str) {
    let height = ctx.painter.font_height() as i32;
    ctx.painter.draw_start();
    ctx.painter.gui_prepare();
    ctx.painter
        .draw_text(0, height, GuiAlignment::LEFT, 0xFFFF_FFFF, line);
    ctx.painter
        .draw_text(0, height * 2, GuiAlignment::LEFT, 0xFFFF_FFFF, path);
    ctx.painter.gui_finish();
    ctx.painter.draw_end();
}

/// `_refreshDirectory`: fills `current_files` from `current_path`.
///
/// Returns `false` when the directory cannot be opened or the scan is cancelled.
pub fn refresh_directory(
    fs: &mut dyn GuiFileSystem,
    current_path: &str,
    current_files: &mut Vec<GuiMenuItem>,
    filters: &mut GuiFilters<'_>,
    preselect: Option<&str>,
    ctx: &mut GuiContext<'_>,
) -> bool {
    current_files.clear();

    let Some(mut directory) = fs.open_dir(current_path) else {
        return false;
    };
    current_files.push(GuiMenuItem::new("(Up)"));

    let mut scanned = 0;
    let mut items = 0;
    while let Some(entry) = directory.next_entry() {
        scanned += 1;
        if scanned % SCANNING_THRESHOLD_1 == 0 {
            let mut input = 0;
            ctx.state
                .poll_input_from(&mut *ctx.source, &mut input, None);
            if input & (1 << GUI_INPUT_CANCEL) != 0 {
                return false;
            }
            draw_scanning(
                ctx,
                current_path,
                &format!("(scanning for items: {scanned})"),
            );
        }

        if entry.name.starts_with('.') {
            continue;
        }
        let title = if entry.kind == VfsType::Directory {
            format!("{}/", entry.name)
        } else {
            if !filters.accepts_name(&entry.name) {
                continue;
            }
            entry.name
        };
        let mut item = GuiMenuItem::new(title);
        item.data = GuiVariant::Unsigned(entry.kind as u32);
        current_files.push(item);
        items += 1;
    }

    if current_files.len() > 1 {
        current_files[1..].sort_by(|left, right| compare_titles(&left.title, &right.title));
    }

    if preselect.is_some() || filters.contents.is_some() {
        let mut scanned = 0;
        let mut item = 0;
        while item < current_files.len() {
            scanned += 1;
            if filters.contents.is_some() && scanned % SCANNING_THRESHOLD_2 == 0 {
                let mut input = 0;
                ctx.state
                    .poll_input_from(&mut *ctx.source, &mut input, None);
                if input & (1 << GUI_INPUT_CANCEL) != 0 {
                    return false;
                }
                draw_scanning(
                    ctx,
                    current_path,
                    &format!("(scanning item {scanned} of {items})"),
                );
            }

            if !current_files[item].data.is_unsigned(VfsType::File as u32) {
                item += 1;
                continue;
            }

            let mut failed = false;
            if filters.contents.is_some() {
                let title = current_files[item].title.clone();
                match directory.open_file(&title) {
                    None => failed = true,
                    Some(mut file) => {
                        if !filters.accepts_contents(&mut *file) {
                            failed = true;
                        }
                    }
                }
            }

            if failed {
                current_files.remove(item);
            } else {
                if let Some(preselect) = preselect
                    && current_files[item].title.starts_with(preselect)
                {
                    ctx.state.file_index = item;
                }
                item += 1;
            }
        }
    }

    true
}

fn write_out(out_path: &mut String, out_len: usize, value: &str) {
    if out_len == 0 {
        return;
    }
    out_path.clear();
    let max = out_len - 1;
    if value.len() <= max {
        out_path.push_str(value);
        return;
    }
    let mut end = max;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    out_path.push_str(&value[..end]);
}

/// `GUISelectFile`.
///
/// Returns `true` when a file was selected; `out_path` then holds the path (truncated to
/// `out_len - 1` bytes, like `snprintf`).
pub fn select_file(
    fs: &mut dyn GuiFileSystem,
    mut filters: GuiFilters<'_>,
    out_path: &mut String,
    out_len: usize,
    preselect: Option<&str>,
    ctx: &mut GuiContext<'_>,
) -> bool {
    let mut menu = GuiMenu::new("Select file");
    menu.subtitle = Some(ctx.state.current_path.clone());

    loop {
        let path = ctx.state.current_path.clone();
        if refresh_directory(fs, &path, &mut menu.items, &mut filters, preselect, ctx) {
            break;
        }
        if ctx.state.current_path == ctx.state.base_path || ctx.state.current_path.is_empty() {
            return false;
        }
        up_directory(&mut ctx.state.current_path);
    }
    menu.index = ctx.state.file_index;

    loop {
        let mut show_state = GuiMenuState::new();
        let show: GuiShowResult = show_menu(&mut menu, &mut show_state, ctx);
        ctx.state.file_index = menu.index;
        match show.reason {
            MenuExitReason::ExitCancel => break,
            MenuExitReason::ExitAccept => {
                if ctx.state.file_index == 0 {
                    if ctx.state.current_path == ctx.state.base_path {
                        continue;
                    }
                    up_directory(&mut ctx.state.current_path);
                    menu.subtitle = Some(ctx.state.current_path.clone());
                    let path = ctx.state.current_path.clone();
                    if !refresh_directory(fs, &path, &mut menu.items, &mut filters, None, ctx) {
                        break;
                    }
                } else {
                    let title = menu.items[ctx.state.file_index].title.clone();
                    let separator = if ctx.state.current_path.is_empty()
                        || ctx.state.current_path.ends_with('/')
                    {
                        ""
                    } else {
                        "/"
                    };
                    let selected = format!("{}{}{}", ctx.state.current_path, separator, title);
                    write_out(out_path, out_len, &selected);

                    let mut new_files = Vec::new();
                    if !refresh_directory(fs, &selected, &mut new_files, &mut filters, None, ctx) {
                        return true;
                    }
                    menu.items = new_files;
                    ctx.state.current_path = crate::gui::strlcpy_path(&selected, PATH_MAX);
                    menu.subtitle = Some(ctx.state.current_path.clone());
                }
                ctx.state.file_index = 0;
                menu.index = 0;
            }
            MenuExitReason::ExitBack => {
                if ctx.state.current_path == ctx.state.base_path {
                    break;
                }
                up_directory(&mut ctx.state.current_path);
                menu.subtitle = Some(ctx.state.current_path.clone());
                let path = ctx.state.current_path.clone();
                if !refresh_directory(fs, &path, &mut menu.items, &mut filters, None, ctx) {
                    break;
                }
                ctx.state.file_index = 0;
                menu.index = 0;
            }
            _ => {}
        }
    }

    menu.items.clear();
    false
}

/// `PATH_MAX` re-export used by callers sizing their own buffers.
pub const FILE_PATH_MAX: usize = PATH_MAX;
