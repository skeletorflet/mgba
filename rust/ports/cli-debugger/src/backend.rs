//! Console backend, replacing `src/debugger/cli-el-backend.c`.
//!
//! The C backend uses libedit for line editing, tab completion and a
//! background prompt thread. This port keeps the same backend contract but
//! talks to stdin/stdout directly: [`StdioBackend`] provides a plain prompt,
//! blocking line input and persisted history. Inline editing, history
//! navigation keys, the prompt thread and the SIGINT binding are UI concerns
//! that are not reproduced; `line_append` writes the completion text to the
//! output instead of inserting it at the cursor. [`MemoryBackend`] is the
//! scripted backend used by the tests.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The console seam of `struct CLIDebuggerBackend`.
///
/// `readline` returns the command text without its trailing newline, except
/// for a blank line, which is returned as `"\n"` with length one. This mirrors
/// libedit: `_commandLine` tests `line[0] == '\n'` to recall history.
pub trait Backend {
    /// C `backend->init`.
    fn init(&mut self) {}
    /// C `backend->deinit`.
    fn deinit(&mut self) {}
    /// C `backend->printf`.
    fn write(&mut self, text: &str);
    /// C `backend->poll`. Positive means a line is ready, zero means timeout,
    /// negative means the debugger should shut down.
    fn poll(&mut self, timeout_ms: i32) -> i32;
    /// C `backend->readline`. `None` means end of input.
    fn readline(&mut self) -> Option<String>;
    /// C `backend->lineAppend`, used for tab completion.
    fn line_append(&mut self, text: &str);
    /// C `backend->historyLast`.
    fn history_last(&mut self) -> Option<String>;
    /// C `backend->historyAppend`.
    fn history_append(&mut self, line: &str);
    /// C `backend->interrupt`.
    fn interrupt(&mut self) {}
}

const HISTORY_SIZE: usize = 200;

#[derive(Default)]
struct MemoryState {
    output: String,
    appends: String,
    input: VecDeque<String>,
    history: Vec<String>,
    closed: bool,
}

/// A scripted backend: queued input lines and an in-memory output buffer.
///
/// Clones share their state, so a test keeps one handle while the debugger
/// owns another.
#[derive(Clone, Default)]
pub struct MemoryBackend {
    state: Rc<RefCell<MemoryState>>,
}

impl MemoryBackend {
    /// Creates an empty backend.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a backend with the given input, split on newlines.
    #[must_use]
    pub fn with_input(input: &str) -> Self {
        let backend = Self::new();
        backend.push_input(input);
        backend
    }

    /// Queues every line of `input`. A trailing newline does not add a line.
    pub fn push_input(&self, input: &str) {
        let mut state = self.state.borrow_mut();
        for line in input.lines() {
            push_line(&mut state.input, line);
        }
    }

    /// Queues one line. An empty string queues a blank line (`"\n"`).
    pub fn queue_line(&self, line: &str) {
        push_line(&mut self.state.borrow_mut().input, line);
    }

    /// The text written through [`Backend::write`].
    #[must_use]
    pub fn output(&self) -> String {
        self.state.borrow().output.clone()
    }

    /// Removes and returns the accumulated output.
    pub fn take_output(&self) -> String {
        std::mem::take(&mut self.state.borrow_mut().output)
    }

    /// Clears the accumulated output.
    pub fn clear_output(&self) {
        self.state.borrow_mut().output.clear();
    }

    /// The text appended through [`Backend::line_append`].
    #[must_use]
    pub fn appends(&self) -> String {
        self.state.borrow().appends.clone()
    }

    /// Clears the accumulated tab-completion appends.
    pub fn clear_appends(&self) {
        self.state.borrow_mut().appends.clear();
    }

    /// The recorded command history, oldest first.
    #[must_use]
    pub fn history(&self) -> Vec<String> {
        self.state.borrow().history.clone()
    }

    /// Marks the input as closed; the next poll reports an error.
    pub fn close_input(&self) {
        self.state.borrow_mut().closed = true;
    }
}

fn push_line(input: &mut VecDeque<String>, line: &str) {
    if line.is_empty() {
        input.push_back("\n".to_string());
    } else {
        input.push_back(line.trim_end_matches('\r').to_string());
    }
}

impl Backend for MemoryBackend {
    fn write(&mut self, text: &str) {
        self.state.borrow_mut().output.push_str(text);
    }

    fn poll(&mut self, _timeout_ms: i32) -> i32 {
        let state = self.state.borrow();
        if state.closed {
            -1
        } else if state.input.is_empty() {
            0
        } else {
            1
        }
    }

    fn readline(&mut self) -> Option<String> {
        self.state.borrow_mut().input.pop_front()
    }

    fn line_append(&mut self, text: &str) {
        self.state.borrow_mut().appends.push_str(text);
    }

    fn history_last(&mut self) -> Option<String> {
        self.state.borrow().history.last().cloned()
    }

    fn history_append(&mut self, line: &str) {
        let mut state = self.state.borrow_mut();
        if state.history.len() == HISTORY_SIZE {
            state.history.remove(0);
        }
        state.history.push(line.to_string());
    }
}

/// Plain stdin/stdout console backend with persisted history.
pub struct StdioBackend {
    prompt: String,
    history: Vec<String>,
    history_path: Option<PathBuf>,
}

impl Default for StdioBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl StdioBackend {
    /// Creates a backend prompting with `"> "`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            prompt: "> ".to_string(),
            history: Vec::new(),
            history_path: None,
        }
    }

    /// Creates a backend that loads and saves the command history at `path`.
    #[must_use]
    pub fn with_history_path<P: Into<PathBuf>>(path: P) -> Self {
        Self {
            history_path: Some(path.into()),
            ..Self::new()
        }
    }

    /// Overrides the prompt.
    pub fn set_prompt(&mut self, prompt: impl Into<String>) {
        self.prompt = prompt.into();
    }

    /// The loaded command history, oldest first.
    #[must_use]
    pub fn history(&self) -> &[String] {
        &self.history
    }

    fn load_history(&mut self, path: &Path) {
        let Ok(text) = fs::read_to_string(path) else {
            return;
        };
        for line in text.lines() {
            if !line.is_empty() && self.history.len() < HISTORY_SIZE {
                self.history.push(line.to_string());
            }
        }
    }

    fn save_history(&self, path: &Path) {
        let mut text = String::new();
        for line in &self.history {
            text.push_str(line);
            text.push('\n');
        }
        let _ = fs::write(path, text);
    }
}

impl Backend for StdioBackend {
    fn init(&mut self) {
        if let Some(path) = self.history_path.clone() {
            self.load_history(&path);
        }
    }

    fn deinit(&mut self) {
        if let Some(path) = self.history_path.clone() {
            self.save_history(&path);
        }
    }

    fn write(&mut self, text: &str) {
        let mut stdout = io::stdout().lock();
        let _ = stdout.write_all(text.as_bytes());
        let _ = stdout.flush();
    }

    fn poll(&mut self, _timeout_ms: i32) -> i32 {
        1
    }

    fn readline(&mut self) -> Option<String> {
        {
            let mut stdout = io::stdout().lock();
            let _ = stdout.write_all(self.prompt.as_bytes());
            let _ = stdout.flush();
        }
        let mut line = String::new();
        match io::stdin().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => {
                let line = line.trim_end_matches(['\n', '\r']);
                if line.is_empty() {
                    Some("\n".to_string())
                } else {
                    Some(line.to_string())
                }
            }
        }
    }

    fn line_append(&mut self, text: &str) {
        self.write(text);
    }

    fn history_last(&mut self) -> Option<String> {
        self.history.last().cloned()
    }

    fn history_append(&mut self, line: &str) {
        if self.history.len() == HISTORY_SIZE {
            self.history.remove(0);
        }
        self.history.push(line.to_string());
    }
}
