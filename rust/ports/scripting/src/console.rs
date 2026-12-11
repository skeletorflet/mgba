//! The `console` global and its text buffers.
//!
//! `scripting.c` installs a `console` singleton with `log`, `warn`, `error` and
//! `createBuffer`. Output goes through a logger, matching `mLogExplicit` with
//! the `SCRIPT` category. Text buffers mirror the `mScriptTextBuffer` methods
//! as implemented by the Qt frontend (`ScriptingTextBuffer.cpp`).

use std::cell::RefCell;
use std::rc::Rc;

use mlua::{UserData, UserDataMethods};

/// `enum mLogLevel`, limited to the levels the script console uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    /// `mLOG_INFO`.
    Info,
    /// `mLOG_WARN`.
    Warn,
    /// `mLOG_ERROR`.
    Error,
}

/// Receives `console:log`, `console:warn` and `console:error` output.
pub trait Logger: 'static {
    /// Writes one message.
    fn log(&self, level: LogLevel, message: &str);
}

/// The default logger: prints `Scripting: <message>` to stderr, like `mLog`
/// does when no logger is installed.
#[derive(Clone, Copy, Debug, Default)]
pub struct StderrLogger;

impl Logger for StderrLogger {
    fn log(&self, _level: LogLevel, message: &str) {
        eprintln!("Scripting: {message}");
    }
}

/// One captured log line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRecord {
    /// Severity of the message.
    pub level: LogLevel,
    /// Message text.
    pub message: String,
}

/// A logger that keeps every message, useful for embedding and tests.
#[derive(Debug, Default)]
pub struct MemoryLogger {
    records: RefCell<Vec<LogRecord>>,
}

impl MemoryLogger {
    /// Creates an empty logger.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a copy of the captured records.
    #[must_use]
    pub fn records(&self) -> Vec<LogRecord> {
        self.records.borrow().clone()
    }

    /// Drops every captured record.
    pub fn clear(&self) {
        self.records.borrow_mut().clear();
    }
}

impl Logger for MemoryLogger {
    fn log(&self, level: LogLevel, message: &str) {
        self.records.borrow_mut().push(LogRecord {
            level,
            message: message.to_owned(),
        });
    }
}

/// `struct mScriptTextBuffer`, as a fixed-size character grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextBuffer {
    name: String,
    cols: u32,
    rows: u32,
    cursor_x: u32,
    cursor_y: u32,
    lines: Vec<Vec<char>>,
}

impl TextBuffer {
    /// The tab stop used by `ScriptingTextBuffer`.
    const TAB_STOP: u32 = 4;
    /// Default size. The Qt frontend starts at zero and the console UI resizes
    /// it; zero would make the Lua methods useless on their own, so scripts get
    /// a conventional terminal size.
    pub const DEFAULT_COLS: u32 = 80;
    /// Default row count.
    pub const DEFAULT_ROWS: u32 = 24;

    /// Creates a cleared buffer called `name`.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        let mut buffer = Self {
            name: name.into(),
            cols: Self::DEFAULT_COLS,
            rows: Self::DEFAULT_ROWS,
            cursor_x: 0,
            cursor_y: 0,
            lines: Vec::new(),
        };
        buffer.reset_lines();
        buffer
    }

    /// The user-visible name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Number of columns.
    #[must_use]
    pub const fn cols(&self) -> u32 {
        self.cols
    }

    /// Number of rows.
    #[must_use]
    pub const fn rows(&self) -> u32 {
        self.rows
    }

    /// Cursor column.
    #[must_use]
    pub const fn x(&self) -> u32 {
        self.cursor_x
    }

    /// Cursor row.
    #[must_use]
    pub const fn y(&self) -> u32 {
        self.cursor_y
    }

    /// Returns one line with trailing spaces removed.
    #[must_use]
    pub fn line(&self, row: u32) -> String {
        let Some(line) = self.lines.get(row as usize) else {
            return String::new();
        };
        line.iter()
            .collect::<String>()
            .trim_end_matches(' ')
            .to_owned()
    }

    /// Returns every line joined by newlines, trailing blank lines removed.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = String::new();
        let mut last = self
            .lines
            .iter()
            .rposition(|line| line.iter().any(|ch| *ch != ' '))
            .map_or(0, |row| row + 1);
        if last < self.cursor_y as usize {
            last = self.cursor_y as usize + 1;
        }
        for row in 0..last {
            if row != 0 {
                text.push('\n');
            }
            if let Some(line) = self.lines.get(row) {
                text.extend(line.iter());
            }
        }
        text
    }

    /// Sets the name.
    pub fn set_name(&mut self, name: impl Into<String>) {
        self.name = name.into();
    }

    /// Clears the grid and homes the cursor.
    pub fn clear(&mut self) {
        self.cursor_x = 0;
        self.cursor_y = 0;
        self.reset_lines();
    }

    /// Resizes the grid, preserving content that still fits.
    pub fn set_size(&mut self, cols: u32, rows: u32) {
        self.cols = cols;
        self.rows = rows;
        self.resize_lines();
        if self.cursor_x >= self.cols && self.cols != 0 {
            self.cursor_x = self.cols - 1;
        }
        if self.cursor_y >= self.rows && self.rows != 0 {
            self.cursor_y = self.rows - 1;
        }
    }

    /// Moves the cursor, padding the target line with spaces when needed.
    pub fn move_cursor(&mut self, x: u32, y: u32) {
        let y = if self.rows == 0 {
            0
        } else {
            y.min(self.rows - 1)
        };
        let x = if self.cols == 0 {
            0
        } else {
            x.min(self.cols - 1)
        };
        self.ensure_row(y);
        let line = &mut self.lines[y as usize];
        if line.len() <= x as usize {
            line.resize(x as usize + 1, ' ');
        }
        self.cursor_x = x;
        self.cursor_y = y;
    }

    /// Advances the cursor, wrapping across rows.
    pub fn advance(&mut self, amount: i32) {
        if self.cols == 0 || self.rows == 0 {
            return;
        }
        let x = i64::from(self.cursor_x) + i64::from(amount);
        let (mut row, mut col) = (i64::from(self.cursor_y), x);
        if col >= 0 {
            row += col / i64::from(self.cols);
            col %= i64::from(self.cols);
        } else {
            row += (col - i64::from(self.cols) + 1) / i64::from(self.cols);
            col %= i64::from(self.cols);
            if col != 0 {
                col += i64::from(self.cols);
            }
        }
        let row = row.clamp(0, i64::from(self.rows - 1)) as u32;
        self.move_cursor(col as u32, row);
    }

    /// Prints text, handling `\n`, `\r` and `\t` and wrapping at the right edge.
    pub fn print(&mut self, text: &str) {
        if self.cols == 0 || self.rows == 0 {
            return;
        }
        for ch in text.chars() {
            match ch {
                '\n' => self.line_break(),
                '\r' => self.cursor_x = 0,
                '\t' => self.tab(),
                _ => self.put_char(ch),
            }
        }
    }

    fn reset_lines(&mut self) {
        self.lines = vec![Vec::new(); self.rows as usize];
    }

    fn resize_lines(&mut self) {
        self.lines.resize(self.rows as usize, Vec::new());
        for line in &mut self.lines {
            line.truncate(self.cols as usize);
        }
    }

    fn ensure_row(&mut self, row: u32) {
        while self.lines.len() <= row as usize {
            self.lines.push(Vec::new());
        }
    }

    fn put_char(&mut self, ch: char) {
        if self.cursor_x >= self.cols {
            self.line_break();
        }
        self.ensure_row(self.cursor_y);
        let line = &mut self.lines[self.cursor_y as usize];
        if line.len() > self.cursor_x as usize {
            line[self.cursor_x as usize] = ch;
        } else {
            line.resize(self.cursor_x as usize, ' ');
            line.push(ch);
        }
        self.cursor_x += 1;
    }

    fn line_break(&mut self) {
        if self.cursor_y + 1 < self.rows {
            self.cursor_y += 1;
        } else if self.rows != 0 {
            self.lines.remove(0);
            self.lines.push(Vec::new());
            self.cursor_y = self.rows - 1;
        }
        self.cursor_x = 0;
    }

    fn tab(&mut self) {
        let next = self.cursor_x + Self::TAB_STOP - self.cursor_x % Self::TAB_STOP;
        if next >= self.cols {
            self.line_break();
        } else {
            while self.cursor_x < next {
                self.put_char(' ');
            }
        }
    }
}

/// A Lua handle to a shared [`TextBuffer`].
#[derive(Clone)]
pub struct TextBufferHandle(pub Rc<RefCell<TextBuffer>>);

impl TextBufferHandle {
    /// Wraps an existing buffer.
    #[must_use]
    pub fn new(buffer: Rc<RefCell<TextBuffer>>) -> Self {
        Self(buffer)
    }
}

impl UserData for TextBufferHandle {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("getX", |_, this, ()| Ok(this.0.borrow().x()));
        methods.add_method("getY", |_, this, ()| Ok(this.0.borrow().y()));
        methods.add_method("cols", |_, this, ()| Ok(this.0.borrow().cols()));
        methods.add_method("rows", |_, this, ()| Ok(this.0.borrow().rows()));
        methods.add_method("print", |_, this, text: String| {
            this.0.borrow_mut().print(&text);
            Ok(())
        });
        methods.add_method("clear", |_, this, ()| {
            this.0.borrow_mut().clear();
            Ok(())
        });
        methods.add_method("setSize", |_, this, (cols, rows): (u32, u32)| {
            this.0.borrow_mut().set_size(cols, rows);
            Ok(())
        });
        methods.add_method("moveCursor", |_, this, (x, y): (u32, u32)| {
            this.0.borrow_mut().move_cursor(x, y);
            Ok(())
        });
        methods.add_method("advance", |_, this, amount: i32| {
            this.0.borrow_mut().advance(amount);
            Ok(())
        });
        methods.add_method("setName", |_, this, name: String| {
            this.0.borrow_mut().set_name(name);
            Ok(())
        });
    }
}
