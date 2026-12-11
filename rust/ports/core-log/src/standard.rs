//! Port of `struct mStandardLogger` from `src/core/log.c`.

use std::fmt::{self, Write as _};
use std::fs::{File, OpenOptions};
use std::io::{self, Write as _};
use std::path::Path;

use crate::config::{LogConfig, parse_bool};
use crate::filter::LogFilter;
use crate::{LogLevel, Logger, with_category_name};

/// `MAX_LOG_BUF` from `src/core/log.c`.
const MAX_LOG_BUF: usize = 1024;

/// Output target of a [`StandardLogger`], standing in for `struct VFile`.
pub trait LogSink {
    /// Writes `buffer` and returns the number of bytes accepted, like `VFile::write`.
    fn write(&mut self, buffer: &[u8]) -> usize;
}

impl LogSink for Vec<u8> {
    fn write(&mut self, buffer: &[u8]) -> usize {
        self.extend_from_slice(buffer);
        buffer.len()
    }
}

/// Appends to a file, like `VFileOpen(path, O_WRONLY | O_CREAT | O_APPEND)`.
#[derive(Debug)]
pub struct FileSink {
    file: File,
}

impl FileSink {
    /// Opens `path` for appending, creating it when missing.
    pub fn open_append(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .append(true)
            .open(path)?;
        Ok(Self { file })
    }
}

impl LogSink for FileSink {
    fn write(&mut self, buffer: &[u8]) -> usize {
        match self.file.write_all(buffer) {
            Ok(()) => buffer.len(),
            Err(_) => 0,
        }
    }
}

/// Port of `struct mStandardLogger`.
pub struct StandardLogger {
    /// Per-category filter, owned by the logger like the C `d.filter` allocation.
    pub filter: LogFilter,
    /// Whether lines are echoed to standard output.
    pub log_to_stdout: bool,
    /// Optional append-only output file.
    pub log_file: Option<Box<dyn LogSink + Send>>,
}

impl StandardLogger {
    /// Creates a logger, like `mStandardLoggerInit`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            filter: LogFilter::new(),
            log_to_stdout: false,
            log_file: None,
        }
    }

    /// Applies logging configuration, like `mStandardLoggerConfig`.
    ///
    /// Reads `logFile`/`logToFile` to open the append-only file, `logToStdout` for the
    /// stdout flag (left unchanged when missing or invalid) and then loads the filter
    /// with [`LogFilter::load`].
    pub fn configure(&mut self, config: &dyn LogConfig) {
        let log_to_file = config.get_value("logToFile").and_then(parse_bool) == Some(true);
        if log_to_file
            && let Some(path) = config.get_value("logFile")
            && let Ok(sink) = FileSink::open_append(path)
        {
            self.log_file = Some(Box::new(sink));
        }
        if let Some(log_to_stdout) = config.get_value("logToStdout").and_then(parse_bool) {
            self.log_to_stdout = log_to_stdout;
        }
        self.filter.load(config);
    }

    /// Formats one line exactly like `_mCoreStandardLog`.
    fn format_line(category: i32, message: fmt::Arguments<'_>) -> Vec<u8> {
        with_category_name(category, |name| {
            let mut text = String::new();
            text.push_str(name.unwrap_or("(null)"));
            text.push_str(": ");
            // Writing to a String cannot fail.
            let _ = write!(&mut text, "{message}");
            line_from_text(&text)
        })
    }
}

impl Default for StandardLogger {
    fn default() -> Self {
        Self::new()
    }
}

impl Logger for StandardLogger {
    fn log(&mut self, category: i32, level: LogLevel, message: fmt::Arguments<'_>) {
        // mLog already tested the filter; _mCoreStandardLog tests it again.
        if !self.filter.test(category, level) {
            return;
        }
        let buffer = Self::format_line(category, message);
        if self.log_to_stdout {
            // printf("%s", buffer) stops at the first NUL, including the one written
            // when the line was truncated.
            let end = buffer.iter().position(|&byte| byte == 0);
            let printable = match end {
                Some(end) => &buffer[..end],
                None => &buffer[..],
            };
            let _ = io::stdout().lock().write_all(printable);
        }
        if let Some(sink) = self.log_file.as_mut() {
            sink.write(&buffer);
        }
    }

    fn filter(&self) -> Option<&LogFilter> {
        Some(&self.filter)
    }
}

/// Applies the `snprintf`/`vsnprintf` truncation rules of `_mCoreStandardLog`.
///
/// The C appends a newline when it fits; when the text fills the 1024-byte buffer the
/// write is clamped to 1024 bytes, NUL terminator included.
fn line_from_text(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut buffer = Vec::with_capacity(MAX_LOG_BUF);
    if bytes.len() >= MAX_LOG_BUF {
        buffer.extend_from_slice(&bytes[..MAX_LOG_BUF - 1]);
        buffer.push(0);
    } else if bytes.len() + 1 < MAX_LOG_BUF {
        buffer.extend_from_slice(bytes);
        buffer.push(b'\n');
    } else {
        buffer.extend_from_slice(bytes);
        buffer.push(0);
    }
    buffer
}
