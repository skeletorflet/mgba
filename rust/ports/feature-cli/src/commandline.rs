//! Port of mGBA's command line parsing (`src/feature/commandline.c`).
//!
//! [`parse`] reproduces `mArgumentsParse`: the same accepted option spellings, the same defaults
//! (`frameskip = -1`, `logLevel = INT_MIN`), the same subparser hooks and the same failure
//! conditions. [`Arguments::apply`] reproduces `mArgumentsApply` against a [`CoreConfig`],
//! including the order the overrides are written in and the C behavior of reusing one `ok` flag
//! across the whole parse loop (a known upstream quirk: once a subparser has claimed an option, a
//! later unhandled option is ignored instead of failing the parse).
//!
//! The pieces that operate on emulator objects rather than configuration are left to the
//! consumer, as the `ENABLE_VFS`-less build does for `mArgumentsApplyFileLoads`: patch, cheat and
//! savestate loading, and debugger module attachment. The parsed fields exist for it on
//! [`Arguments`].
//!
//! Seams:
//! - The parser state lives in the value instead of the `getopt` globals; the C caller resets
//!   `optind`/`optreset` between parses, the port needs no reset.
//! - Diagnostics reproduce the mingw messages without the `<argv[0]>: ` prefix, which comes from
//!   the getopt global `__progname`.
//! - `atoi` saturates on overflow where the C conversion has undefined behavior.
//! - A long or short option that `mArgumentsParse` would hand to a subparser with a null
//!   `optarg` (only possible for a malformed subparser table) gets an empty string instead of
//!   dereferencing null.
//! - Keys from `-C OPTION=VALUE` are truncated to 127 bytes like the C `option[128]` buffer; an
//!   option without `=` uses the whole string, also like the C code.

use core_config::CoreConfig;

pub use crate::getopt::LongOption;
use crate::getopt::{Getopt, Opt};

use crate::{GIT_COMMIT, PROJECT_VERSION};

/// Short options the graphics subparser adds (`GRAPHICS_OPTIONS`).
pub const GRAPHICS_OPTIONS: &str = "12345678f";

/// Usage text the graphics subparser adds (`GRAPHICS_USAGE`).
pub const GRAPHICS_USAGE: &str = "Graphics options:\n  \
    -1, -2, -3, -4, -5, -6, -7, -8  Scale viewport by 1-8 times\n  \
    -f, --fullscreen                Start full-screen\n  \
    --scale X                       Scale viewport by X times";

/// Compile-time features that add options to the generic parser.
///
/// `commandline.c` includes `-d`/`--debug` under `USE_EDITLINE` and `-g`/`--gdb` under
/// `ENABLE_GDB_STUB`. Both default to off, matching a build without those features (the oracle
/// build in this crate).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Features {
    /// `USE_EDITLINE`: accept `-d`/`--debug`.
    pub editline: bool,
    /// `ENABLE_GDB_STUB`: accept `-g`/`--gdb`.
    pub gdb_stub: bool,
}

/// The port of `struct mArguments`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arguments {
    /// ROM or executable file argument, set only when exactly one non-option remains.
    pub fname: Option<String>,
    /// `-p, --patch`.
    pub patch: Option<String>,
    /// `-c, --cheats`.
    pub cheats_file: Option<String>,
    /// `-t, --savestate`.
    pub savestate: Option<String>,
    /// `-b, --bios`.
    pub bios: Option<String>,
    /// `-l, --log-level`, `INT_MIN` when absent.
    pub log_level: i32,
    /// `-s, --frameskip`, `-1` when absent.
    pub frameskip: i32,
    /// `-C, --config` pairs, de-duplicated like the C `Table`.
    pub config_overrides: Vec<(String, String)>,
    /// Whether a debugger was requested (`-d` or `-g`).
    pub debug_at_start: bool,
    /// `-d, --debug` (requires [`Features::editline`]).
    pub debug_cli: bool,
    /// `-g, --gdb` (requires [`Features::gdb_stub`]).
    pub debug_gdb: bool,
    /// `-h, --help`.
    pub show_help: bool,
    /// `--version`.
    pub show_version: bool,
}

impl Default for Arguments {
    fn default() -> Self {
        Self {
            fname: None,
            patch: None,
            cheats_file: None,
            savestate: None,
            bios: None,
            log_level: i32::MIN,
            frameskip: -1,
            config_overrides: Vec::new(),
            debug_at_start: false,
            debug_cli: false,
            debug_gdb: false,
            show_help: false,
            show_version: false,
        }
    }
}

impl Arguments {
    /// `_tableInsert`: split `OPTION=VALUE` at the first `=`, defaulting to `1` without one.
    fn insert_override(&mut self, pair: &str) {
        let (key, value) = match pair.find('=') {
            Some(equals) => (truncate_bytes(&pair[..equals], 127), &pair[equals + 1..]),
            None => (pair, "1"),
        };
        if let Some(existing) = self
            .config_overrides
            .iter_mut()
            .find(|(existing, _)| existing == key)
        {
            existing.1 = value.to_owned();
        } else {
            self.config_overrides
                .push((key.to_owned(), value.to_owned()));
        }
    }

    /// `mArgumentsApply`: write frameskip, log level, BIOS, config overrides and subparser
    /// values into the configuration, in the C order.
    pub fn apply(&self, subparsers: &mut [&mut dyn SubParser], config: &mut CoreConfig) {
        if self.frameskip >= 0 {
            config.set_override_int_value("frameskip", self.frameskip);
        }
        if self.log_level > i32::MIN {
            config.set_override_int_value("logLevel", self.log_level);
        }
        if let Some(bios) = &self.bios {
            config.set_override_value("bios", Some(bios));
            config.set_override_int_value("useBios", 1);
        }
        for (key, value) in &self.config_overrides {
            config.set_override_value(key, Some(value));
        }
        for subparser in subparsers.iter_mut() {
            subparser.apply(config);
        }
    }
}

/// Why [`parse`] rejected an argument vector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseFailure {
    /// A known long option with value `'\0'` (other than `--version`) that no subparser took.
    UnhandledLongOption(String),
    /// A short option (or `?` from getopt) that no subparser took.
    UnhandledShortOption(char),
    /// A non-option argument left over after the file name and unclaimed by a subparser.
    UnhandledExtraArgument(String),
}

impl std::fmt::Display for ParseFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnhandledLongOption(name) => write!(formatter, "unhandled long option -- {name}"),
            Self::UnhandledShortOption(option) => write!(formatter, "unhandled option -{option}"),
            Self::UnhandledExtraArgument(argument) => {
                write!(formatter, "unhandled argument {argument}")
            }
        }
    }
}

/// The result of [`parse`], including the diagnostics getopt printed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseOutcome {
    /// `Some` exactly when `mArgumentsParse` would return true.
    pub arguments: Option<Arguments>,
    /// Why parsing failed, when it did.
    pub failure: Option<ParseFailure>,
    /// Message text the C parser writes to stderr, one message per line, without the
    /// `<argv[0]>: ` prefix. Warnings are emitted even when parsing still succeeds, because
    /// getopt prints as it goes.
    pub diagnostics: String,
}

/// A pluggable subparser, the port of `struct mSubParser`.
///
/// `parse`/`parse_long`/`apply`/`handle_extra_arg` are mutating like the C function pointers'
/// `parser` argument; the C `mSubParserGraphicsInit` becomes [`GraphicsSubParser::new`].
pub trait SubParser {
    /// Usage block printed by [`usage`].
    fn usage(&self) -> Option<&str> {
        None
    }
    /// Short option characters (and `:` argument markers) appended to the option string.
    fn extra_options(&self) -> &str {
        ""
    }
    /// Long options added to the parser.
    fn long_options(&self) -> Vec<LongOption> {
        Vec::new()
    }
    /// Handle a short option or a long option's short-equivalent value.
    fn parse(&mut self, _option: char, _arg: Option<&str>) -> bool {
        false
    }
    /// Handle a long option whose value is `'\0'`.
    fn parse_long(&mut self, _option: &str, _arg: Option<&str>) -> bool {
        false
    }
    /// Apply accumulated options to the configuration.
    fn apply(&mut self, _config: &mut CoreConfig) {}
    /// Claim a non-option argument.
    fn handle_extra_arg(&mut self, _arg: &str) -> bool {
        false
    }
}

/// Port of `struct mGraphicsOpts`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GraphicsOpts {
    /// Viewport multiplier from `-1`..`-8` or `--scale`, `0` when unset.
    pub multiplier: i32,
    /// Whether `-f`/`--fullscreen` appeared.
    pub fullscreen: bool,
}

/// The graphics subparser produced by `mSubParserGraphicsInit`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GraphicsSubParser {
    /// Accumulated graphics options.
    pub opts: GraphicsOpts,
}

impl GraphicsSubParser {
    /// `mSubParserGraphicsInit`: zeroed multiplier, not fullscreen.
    pub fn new() -> Self {
        Self::default()
    }
}

impl SubParser for GraphicsSubParser {
    fn usage(&self) -> Option<&str> {
        Some(GRAPHICS_USAGE)
    }

    fn extra_options(&self) -> &str {
        GRAPHICS_OPTIONS
    }

    fn long_options(&self) -> Vec<LongOption> {
        vec![
            LongOption {
                name: "fullscreen".to_owned(),
                has_arg: false,
                val: b'f',
            },
            LongOption {
                name: "scale".to_owned(),
                has_arg: true,
                val: 0,
            },
        ]
    }

    fn parse(&mut self, option: char, _arg: Option<&str>) -> bool {
        match option {
            'f' => {
                self.opts.fullscreen = true;
                true
            }
            '1'..='8' => {
                if self.opts.multiplier != 0 {
                    return false;
                }
                self.opts.multiplier = option as i32 - '0' as i32;
                true
            }
            _ => false,
        }
    }

    fn parse_long(&mut self, option: &str, arg: Option<&str>) -> bool {
        if option != "scale" {
            return false;
        }
        if self.opts.multiplier != 0 {
            return false;
        }
        let Some(arg) = arg else {
            return false;
        };
        self.opts.multiplier = c_atoi(arg);
        self.opts.multiplier != 0
    }

    fn apply(&mut self, config: &mut CoreConfig) {
        if self.opts.fullscreen {
            config.set_override_int_value("fullscreen", 1);
        }
    }
}

fn builtin_long_options(features: Features) -> Vec<LongOption> {
    let option = |name: &str, has_arg: bool, val: u8| LongOption {
        name: name.to_owned(),
        has_arg,
        val,
    };
    let mut options = vec![
        option("bios", true, b'b'),
        option("cheats", true, b'c'),
        option("config", true, b'C'),
        option("frameskip", true, b's'),
    ];
    if features.editline {
        options.push(option("debug", false, b'd'));
    }
    if features.gdb_stub {
        options.push(option("gdb", false, b'g'));
    }
    options.push(option("help", false, b'h'));
    options.push(option("log-level", true, b'l'));
    options.push(option("savestate", true, b't'));
    options.push(option("patch", true, b'p'));
    options.push(option("version", false, 0));
    options
}

fn option_string(features: Features) -> Vec<u8> {
    let mut options = b"b:c:C:hl:p:s:t:".to_vec();
    if features.editline {
        options.push(b'd');
    }
    if features.gdb_stub {
        options.push(b'g');
    }
    options
}

/// `mArgumentsParse`: parse `argv` (whose first element is the program name, as `getopt` sees
/// it) using the supplied subparsers.
pub fn parse(
    argv: &[&str],
    subparsers: &mut [&mut dyn SubParser],
    features: Features,
) -> ParseOutcome {
    let mut arguments = Arguments::default();
    let mut options = option_string(features);
    let mut long_options = builtin_long_options(features);
    for subparser in subparsers.iter() {
        options.extend_from_slice(subparser.extra_options().as_bytes());
        long_options.extend(subparser.long_options());
    }

    let mut getopt = Getopt::new(argv, options, long_options);
    // The C code declares one `ok` before the loop and never resets it: once any subparser has
    // accepted an option, later unhandled options no longer fail the parse. Preserved.
    let mut ok = false;
    let mut failure = None;

    while let Some(option) = getopt.next() {
        let (code, arg, name) = match option {
            Opt::Short { code, arg } => (code, arg, None),
            Opt::Long { name, code, arg } => (code, arg, Some(name)),
        };
        if code == 0 {
            let name = name.unwrap_or_default();
            if name == "version" {
                arguments.show_version = true;
                continue;
            }
            for subparser in subparsers.iter_mut() {
                ok = subparser.parse_long(&name, arg.as_deref()) || ok;
            }
            if !ok {
                failure = Some(ParseFailure::UnhandledLongOption(name));
                break;
            }
            continue;
        }

        match code {
            b'b' => arguments.bios = Some(arg.unwrap_or_default()),
            b'c' => arguments.cheats_file = Some(arg.unwrap_or_default()),
            b'C' => arguments.insert_override(&arg.unwrap_or_default()),
            b'd' if features.editline => {
                arguments.debug_at_start = true;
                arguments.debug_cli = true;
            }
            b'g' if features.gdb_stub => {
                arguments.debug_at_start = true;
                arguments.debug_gdb = true;
            }
            b'h' => arguments.show_help = true,
            b'l' => arguments.log_level = c_atoi(&arg.unwrap_or_default()),
            b'p' => arguments.patch = Some(arg.unwrap_or_default()),
            b's' => arguments.frameskip = c_atoi(&arg.unwrap_or_default()),
            b't' => arguments.savestate = Some(arg.unwrap_or_default()),
            _ => {
                for subparser in subparsers.iter_mut() {
                    ok = subparser.parse(char::from(code), arg.as_deref()) || ok;
                }
                if !ok {
                    failure = Some(ParseFailure::UnhandledShortOption(char::from(code)));
                    break;
                }
            }
        }
    }

    if failure.is_none() {
        let extras = &getopt.nonopts;
        if extras.len() > 1 {
            for extra in extras {
                let mut handled = false;
                for subparser in subparsers.iter_mut() {
                    if subparser.handle_extra_arg(extra) {
                        handled = true;
                        break;
                    }
                }
                if !handled {
                    failure = Some(ParseFailure::UnhandledExtraArgument(extra.clone()));
                    break;
                }
            }
        } else if let Some(fname) = extras.first() {
            arguments.fname = Some(fname.clone());
        }
    }

    ParseOutcome {
        arguments: if failure.is_none() {
            Some(arguments)
        } else {
            None
        },
        failure,
        diagnostics: getopt.diagnostics,
    }
}

/// `usage`: the text `usage()` prints to stdout.
pub fn usage(
    arg0: &str,
    prologue: Option<&str>,
    epilogue: Option<&str>,
    subparsers: &[&dyn SubParser],
    features: Features,
) -> String {
    let mut out = format!("usage: {arg0} [option ...] file\n");
    if let Some(prologue) = prologue {
        out.push_str(prologue);
        out.push('\n');
    }
    out.push_str(
        "\nGeneric options:\n  \
         -b, --bios FILE            GBA BIOS file to use\n  \
         -c, --cheats FILE          Apply cheat codes from a file\n  \
         -C, --config OPTION=VALUE  Override config value\n",
    );
    if features.editline {
        out.push_str("  -d, --debug                Use command-line debugger\n");
    }
    if features.gdb_stub {
        out.push_str("  -g, --gdb                  Start GDB session (default port 2345)\n");
    }
    out.push_str(
        "  -l, --log-level N          Log level mask\n  \
         -t, --savestate FILE       Load savestate when starting\n  \
         -p, --patch FILE           Apply a specified patch file when running\n  \
         -s, --frameskip N          Skip every N frames\n  \
         --version                  Print version and exit\n",
    );
    for subparser in subparsers {
        if let Some(text) = subparser.usage() {
            out.push('\n');
            out.push_str(text);
            out.push('\n');
        }
    }
    if let Some(epilogue) = epilogue {
        out.push_str(epilogue);
        out.push('\n');
    }
    out
}

/// `version`: the text `version()` prints to stdout.
pub fn version(arg0: &str) -> String {
    format!("{arg0} {PROJECT_VERSION} ({GIT_COMMIT})\n")
}

/// `atoi`: leading whitespace, optional sign, then digits; saturating instead of undefined.
pub(crate) fn c_atoi(text: &str) -> i32 {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && is_c_space(bytes[index]) {
        index += 1;
    }
    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        negative = bytes[index] == b'-';
        index += 1;
    }
    let mut value: i64 = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(bytes[index] - b'0'));
        index += 1;
    }
    if negative {
        value = -value;
    }
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

pub(crate) fn is_c_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// Truncate a string to at most `limit` bytes, keeping it on a UTF-8 boundary.
pub(crate) fn truncate_bytes(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
