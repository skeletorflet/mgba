//! Differential tests against the C originals.
//!
//! Each case drives `mArgumentsParse`/`mArgumentsApply` (through `tests/support/oracle.c`) and
//! the Rust port with the same argument vector, then compares the parsed fields, the applied
//! configuration overrides, the graph/test subparser state, the `mArgumentsParse` result and the
//! diagnostics getopt printed. The updater half compares platform lists, channel tables, channel
//! lookups, record/load round trips and registration against `mUpdater*`/`mUpdate*`.
//!
//! The oracle serializes everything as line-oriented text; the Rust side builds the same text, so
//! a mismatch points at the exact field. Seams are documented in `build.rs`, the crate docs and
//! `src/commandline.rs`/`src/updater.rs`.

use core_config::CoreConfig;
use feature_cli::commandline::{
    Arguments, Features, GraphicsOpts, GraphicsSubParser, LongOption, ParseFailure, SubParser,
    parse, usage, version,
};
use feature_cli::updater::{
    Update, UpdaterContext, archive_path_in, command, deregister, load, record, register, root,
};
use std::ffi::{CString, c_char, c_void};
use std::ptr;
use std::sync::{Mutex, MutexGuard, OnceLock};

unsafe extern "C" {
    fn oracle_args_parse(
        argc: i32,
        argv: *mut *mut c_char,
        mode: i32,
        out: *mut c_char,
        out_size: usize,
        diagnostics: *mut c_char,
        diagnostics_size: usize,
    ) -> i32;
    fn oracle_usage(
        arg0: *const c_char,
        prologue: *const c_char,
        epilogue: *const c_char,
        mode: i32,
        out: *mut c_char,
        out_size: usize,
    );
    fn oracle_version(arg0: *const c_char, out: *mut c_char, out_size: usize);
    fn oracle_updater_new(manifest: *const c_char) -> *mut c_void;
    fn oracle_updater_free(handle: *mut c_void);
    fn oracle_updater_platforms(handle: *mut c_void, out: *mut c_char, out_size: usize);
    fn oracle_updater_updates(
        handle: *mut c_void,
        platform: *const c_char,
        out: *mut c_char,
        out_size: usize,
    );
    fn oracle_updater_update_for_channel(
        handle: *mut c_void,
        platform: *const c_char,
        channel: *const c_char,
        out: *mut c_char,
        out_size: usize,
    );
    fn oracle_updater_bucket(handle: *mut c_void, out: *mut c_char, out_size: usize);
    fn oracle_update_record_load(
        prefix: *const c_char,
        path: *const c_char,
        size: u64,
        rev: i32,
        version: *const c_char,
        commit: *const c_char,
        sha256: *const c_char,
        out: *mut c_char,
        out_size: usize,
    );
    fn oracle_update_register(
        arg0: *const c_char,
        update_path: *const c_char,
        out: *mut c_char,
        out_size: usize,
    );
    fn oracle_set_directory(directory: *const c_char);
}

/// The C parser keeps `optind`/`optreset`/`optarg` and the capture fd in globals, so oracle
/// calls are serialized across test threads.
fn oracle_guard() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

const BUFFER_SIZE: usize = 256 * 1024;
const ORACLE_DIRECTORY: &str = "C:/oracle";

fn cstring(value: &str) -> CString {
    CString::new(value).expect("argument has no interior NUL")
}

fn call<F: FnOnce(*mut c_char, usize)>(call: F) -> String {
    let mut buffer = vec![0u8; BUFFER_SIZE];
    call(buffer.as_mut_ptr().cast(), buffer.len());
    let end = buffer
        .iter()
        .position(|&byte| byte == 0)
        .expect("oracle terminates its output");
    String::from_utf8(buffer[..end].to_vec()).expect("oracle output is ASCII")
}

fn hex(value: Option<&str>) -> String {
    match value {
        None => "-".to_owned(),
        Some(value) => value.bytes().map(|byte| format!("{byte:02x}")).collect(),
    }
}

fn flag(value: bool) -> u8 {
    u8::from(value)
}

// --- the C test subparser, mirrored in Rust -------------------------------------------------

#[derive(Clone, Debug, Default)]
struct TestOpts {
    value: String,
    flag: bool,
    extras: String,
}

#[derive(Default)]
struct TestSubParser {
    opts: TestOpts,
}

impl SubParser for TestSubParser {
    fn usage(&self) -> Option<&str> {
        Some(
            "Test options:\n  -x, --extra FILE          Test value\n  \
             --longonly FILE           Long-only value\n  \
             -y, --flag                Test flag",
        )
    }

    fn extra_options(&self) -> &str {
        "x:yW;"
    }

    fn long_options(&self) -> Vec<LongOption> {
        vec![
            LongOption {
                name: "extra".to_owned(),
                has_arg: true,
                val: b'x',
            },
            LongOption {
                name: "longonly".to_owned(),
                has_arg: true,
                val: 0,
            },
            LongOption {
                name: "flag".to_owned(),
                has_arg: false,
                val: b'y',
            },
        ]
    }

    fn parse(&mut self, option: char, arg: Option<&str>) -> bool {
        match option {
            'x' => {
                if let Some(arg) = arg {
                    self.opts.value = truncate(arg, 255).to_owned();
                }
                true
            }
            'y' => {
                self.opts.flag = true;
                true
            }
            _ => false,
        }
    }

    fn parse_long(&mut self, option: &str, arg: Option<&str>) -> bool {
        if option != "longonly" {
            return false;
        }
        if let Some(arg) = arg {
            self.opts.value = truncate(arg, 255).to_owned();
        }
        true
    }

    fn apply(&mut self, config: &mut CoreConfig) {
        config.set_override_value("test.value", Some(&self.opts.value));
        if self.opts.flag {
            config.set_override_value("test.flag", Some("1"));
        }
    }

    fn handle_extra_arg(&mut self, arg: &str) -> bool {
        if !arg.starts_with('@') {
            return false;
        }
        if self.opts.extras.len() + arg.len() + 2 >= 1024 {
            return true;
        }
        if !self.opts.extras.is_empty() {
            self.opts.extras.push('\n');
        }
        self.opts.extras.push_str(arg);
        true
    }
}

/// A subparser that advertises a long option but refuses it, for the unhandled-long-option path.
struct RejectingSubParser;

impl SubParser for RejectingSubParser {
    fn long_options(&self) -> Vec<LongOption> {
        vec![LongOption {
            name: "stubborn".to_owned(),
            has_arg: true,
            val: 0,
        }]
    }
}

fn truncate(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

// --- serialization mirrored from the oracle ------------------------------------------------

fn dump_arguments(
    args: &Arguments,
    graphics: Option<&GraphicsOpts>,
    test: Option<&TestOpts>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("fname={}\n", hex(args.fname.as_deref())));
    out.push_str(&format!("patch={}\n", hex(args.patch.as_deref())));
    out.push_str(&format!(
        "cheatsFile={}\n",
        hex(args.cheats_file.as_deref())
    ));
    out.push_str(&format!("savestate={}\n", hex(args.savestate.as_deref())));
    out.push_str(&format!("bios={}\n", hex(args.bios.as_deref())));
    out.push_str(&format!("logLevel={}\n", args.log_level));
    out.push_str(&format!("frameskip={}\n", args.frameskip));
    out.push_str(&format!("debugAtStart={}\n", flag(args.debug_at_start)));
    out.push_str(&format!("debugCli={}\n", flag(args.debug_cli)));
    out.push_str(&format!("debugGdb={}\n", flag(args.debug_gdb)));
    out.push_str(&format!("showHelp={}\n", flag(args.show_help)));
    out.push_str(&format!("showVersion={}\n", flag(args.show_version)));

    let mut overrides = args.config_overrides.clone();
    overrides.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
    for (key, value) in &overrides {
        out.push_str(&format!(
            "override\t{}\t{}\n",
            hex(Some(key)),
            hex(Some(value))
        ));
    }

    if let Some(graphics) = graphics {
        out.push_str(&format!(
            "graphics\tmultiplier={}\tfullscreen={}\n",
            graphics.multiplier,
            flag(graphics.fullscreen)
        ));
    }
    if let Some(test) = test {
        out.push_str(&format!(
            "test\tvalue={}\tflag={}\textras={}\n",
            hex(Some(&test.value)),
            flag(test.flag),
            hex(Some(&test.extras))
        ));
    }
    out
}

fn dump_table(label: &str, entries: &[(&str, &str)]) -> String {
    let mut entries = entries.to_vec();
    entries.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
    let mut out = String::new();
    for (key, value) in entries {
        out.push_str(&format!(
            "{label}\t{}\t{}\n",
            hex(Some(key)),
            hex(Some(value))
        ));
    }
    out
}

fn dump_config(label: &str, config: &CoreConfig) -> String {
    dump_table(label, &config.configuration().enumerate(None))
}

fn dump_overrides(config: &CoreConfig) -> String {
    dump_table("config", &config.overrides_table().enumerate(None))
}

fn dump_update(label: &str, update: &Update) -> String {
    format!(
        "{label}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        hex(update.path.as_deref()),
        update.size,
        update.rev,
        hex(update.version.as_deref()),
        hex(update.commit.as_deref()),
        hex(update.sha256.as_deref())
    )
}

// --- command line ---------------------------------------------------------------------------

fn oracle_args(tokens: &[&str], mode: i32) -> (bool, String, String) {
    let _guard = oracle_guard();
    let strings: Vec<CString> = tokens.iter().map(|token| cstring(token)).collect();
    let mut pointers: Vec<*mut c_char> = strings
        .iter()
        .map(|string| string.as_ptr().cast_mut())
        .collect();
    // getopt reads argv[argc] as NULL when a final long option is missing its argument.
    pointers.push(ptr::null_mut());
    let mut out = vec![0u8; BUFFER_SIZE];
    let mut diagnostics = vec![0u8; BUFFER_SIZE];
    let ok = unsafe {
        oracle_args_parse(
            tokens.len() as i32,
            pointers.as_mut_ptr(),
            mode,
            out.as_mut_ptr().cast(),
            out.len(),
            diagnostics.as_mut_ptr().cast(),
            diagnostics.len(),
        )
    };
    let read = |buffer: &[u8]| {
        let end = buffer
            .iter()
            .position(|&byte| byte == 0)
            .expect("oracle terminates");
        String::from_utf8(buffer[..end].to_vec()).expect("ASCII")
    };
    (ok != 0, read(&out), read(&diagnostics))
}

fn check_args(tokens: &[&str], mode: i32) {
    let (oracle_ok, oracle_out, oracle_diagnostics) = oracle_args(tokens, mode);

    let mut graphics = GraphicsSubParser::new();
    let mut test = TestSubParser::default();
    let outcome = {
        let mut subparsers: Vec<&mut dyn SubParser> = Vec::new();
        if mode >= 1 {
            subparsers.push(&mut graphics);
        }
        if mode >= 2 {
            subparsers.push(&mut test);
        }
        parse(tokens, &mut subparsers, Features::default())
    };

    assert_eq!(
        outcome.diagnostics, oracle_diagnostics,
        "diagnostics differ for {tokens:?} mode {mode}"
    );
    assert_eq!(
        outcome.arguments.is_some(),
        oracle_ok,
        "result differs for {tokens:?} mode {mode}: {:?}",
        outcome.failure
    );

    if let Some(arguments) = &outcome.arguments {
        let mut config = CoreConfig::new(None);
        {
            let mut subparsers: Vec<&mut dyn SubParser> = Vec::new();
            if mode >= 1 {
                subparsers.push(&mut graphics);
            }
            if mode >= 2 {
                subparsers.push(&mut test);
            }
            arguments.apply(&mut subparsers, &mut config);
        }

        let graphics_opts = (mode >= 1).then_some(&graphics.opts);
        let test_opts = (mode >= 2).then_some(&test.opts);
        let mut rust_out = dump_arguments(arguments, graphics_opts, test_opts);
        rust_out.push_str(&dump_overrides(&config));
        assert_eq!(
            rust_out, oracle_out,
            "fields differ for {tokens:?} mode {mode}"
        );
    }
}

const TOKENS: &[&str] = &[
    "-b",
    "--bios",
    "--bios=bios.bin",
    "-bbios.bin",
    "-c",
    "--cheats=cheats.cht",
    "-C",
    "-Ckey=value",
    "-Ckey",
    "--config=a=b",
    "-1",
    "-2",
    "-8",
    "-12",
    "-ff",
    "-f",
    "--fullscreen",
    "--scale",
    "--scale=3",
    "--scale=0",
    "--sc",
    "-l",
    "-l5",
    "--log-level=7",
    "--log-level",
    "-s",
    "-s2",
    "--frameskip=0",
    "-t",
    "-tstate.ss1",
    "--savestate=s.ss1",
    "-p",
    "-ppatch.ips",
    "--patch=p.ips",
    "-h",
    "--help",
    "--version",
    "--vers",
    "--debug",
    "-d",
    "--gdb",
    "-g",
    "--extra",
    "--extra=x",
    "-x",
    "-xy",
    "--longonly",
    "--longonly=v",
    "--flag",
    "-y",
    "--foo",
    "--f",
    "--s",
    "-",
    "--",
    "file.gba",
    "@one",
    "@two",
    "--frame",
    "--log",
    "-3",
    "-9",
    "--=x",
    "--bios=",
    "--version=1",
    "--help=1",
    "--fullscreen=1",
    "-h1",
    "-Cval=1",
    "-Wextra=v",
    "-Wextra",
    "-W",
    "-Wfoo",
    "",
];

fn curated_arguments() -> Vec<Vec<&'static str>> {
    vec![
        vec!["mGBA"],
        vec!["mGBA", "rom.gba"],
        vec!["mGBA", "-h"],
        vec!["mGBA", "--help"],
        vec!["mGBA", "--version"],
        vec!["mGBA", "--vers"],
        vec!["mGBA", "-b", "bios.bin", "rom.gba"],
        vec!["mGBA", "--bios=bios.bin"],
        vec!["mGBA", "--bios"],
        vec!["mGBA", "-b"],
        vec!["mGBA", "-C", "a=1", "-C", "b", "-C", "a=2", "rom.gba"],
        vec!["mGBA", "-Ckey=value", "rom.gba"],
        vec!["mGBA", "-C", "=x"],
        vec!["mGBA", "-12"],
        vec!["mGBA", "-1", "-2"],
        vec!["mGBA", "-18"],
        vec!["mGBA", "-f", "--scale", "3"],
        vec!["mGBA", "--scale=0"],
        vec!["mGBA", "--scale"],
        vec!["mGBA", "--scale="],
        vec!["mGBA", "--sc", "2"],
        vec!["mGBA", "--s"],
        vec!["mGBA", "--f"],
        vec!["mGBA", "--frame", "2"],
        vec!["mGBA", "-l", "-5"],
        vec!["mGBA", "--log-level=abc"],
        vec!["mGBA", "-s", "12x"],
        vec!["mGBA", "-p", "patch.ips", "rom.gba"],
        vec!["mGBA", "--patch"],
        vec!["mGBA", "-x", "val"],
        vec!["mGBA", "--extra=v"],
        vec!["mGBA", "--longonly", "v"],
        vec!["mGBA", "--longonly"],
        vec!["mGBA", "--flag"],
        vec!["mGBA", "@a", "@b"],
        vec!["mGBA", "@a", "rom.gba"],
        vec!["mGBA", "-x", "a", "@b"],
        vec!["mGBA", "--bogus"],
        vec!["mGBA", "--bogus=1"],
        vec!["mGBA", "-q"],
        vec!["mGBA", "--", "-b", "x"],
        vec!["mGBA", "-", "rom.gba"],
        vec!["mGBA", "-1", "--bogus"],
        vec!["mGBA", "-1", "--scale"],
        vec!["mGBA", "--scale", "2", "--bogus"],
        vec!["mGBA", "--debug"],
        vec!["mGBA", "-d"],
        vec!["mGBA", "--d"],
        vec!["mGBA", "--bios="],
        vec!["mGBA", "-C"],
        vec!["mGBA", "-1", "-C", "a=b"],
        vec!["mGBA", "--=x"],
        vec!["mGBA", "-fh"],
        vec!["mGBA", "-9", "--version"],
        vec!["mGBA", "-b", "--help"],
        vec!["mGBA", "--", "--version"],
        vec!["mGBA", "-C", "key=", "-C", "key2"],
        vec!["mGBA", "-C", "a=b=c"],
        vec!["mGBA", "-t", "-s", "1"],
        vec!["mGBA", "-Wextra=v"],
        vec!["mGBA", "-W", "extra=v"],
        vec!["mGBA", "-W"],
        vec!["mGBA", "-W", "foo"],
        vec!["mGBA", "--version=1"],
        vec!["mGBA", "--fullscreen=1"],
        vec!["mGBA", "-h1"],
    ]
}

fn curated_arguments_match_c() {
    for tokens in curated_arguments() {
        for mode in 0..=2 {
            check_args(&tokens, mode);
        }
    }
}

fn random_arguments_match_c() {
    let mut rng = Rng(0x5eed_1234_abcd_9876);
    for _ in 0..600 {
        let mode = (rng.below(3)) as i32;
        let mut tokens = Vec::new();
        tokens.push("mGBA");
        let count = rng.below(9);
        for _ in 0..count {
            tokens.push(TOKENS[rng.below(TOKENS.len())]);
        }
        check_args(&tokens, mode);
    }
}

fn long_override_keys_match_c() {
    // `_tableInsert` uses `strncpy(option, pair, eq - pair)` into `char option[128]` and then
    // terminates at 127, so a 128-byte key is safe and gets truncated. A 200-byte key without
    // `=` is stored whole.
    let key = "k".repeat(128);
    check_args(&["mGBA", "-C", &key], 0);
    let pair = format!("{key}=value");
    check_args(&["mGBA", "-C", &pair], 0);
    let bare = "k".repeat(200);
    check_args(&["mGBA", "-C", &bare], 0);
}

fn usage_matches_c() {
    for mode in 0..=2 {
        for (prologue, epilogue) in [
            (None, None),
            (Some("prologue text"), Some("epilogue text")),
            (Some(""), Some("")),
        ] {
            let _guard = oracle_guard();
            let c_prologue = prologue.map(cstring);
            let c_epilogue = epilogue.map(cstring);
            let expected = call(|out, size| unsafe {
                oracle_usage(
                    cstring("mGBA").as_ptr(),
                    c_prologue
                        .as_ref()
                        .map_or(ptr::null(), |value| value.as_ptr()),
                    c_epilogue
                        .as_ref()
                        .map_or(ptr::null(), |value| value.as_ptr()),
                    mode,
                    out,
                    size,
                )
            });

            let graphics = GraphicsSubParser::new();
            let test = TestSubParser::default();
            let mut subparsers: Vec<&dyn SubParser> = Vec::new();
            if mode >= 1 {
                subparsers.push(&graphics);
            }
            if mode >= 2 {
                subparsers.push(&test);
            }
            let actual = usage("mGBA", prologue, epilogue, &subparsers, Features::default());
            assert_eq!(actual, expected, "usage differs for mode {mode}");
        }
    }
}

fn version_matches_c() {
    let _guard = oracle_guard();
    let expected = call(|out, size| unsafe { oracle_version(cstring("mgba").as_ptr(), out, size) });
    assert_eq!(version("mgba"), expected);
}

fn feature_flags_match_the_c_build() {
    // The oracle is built without USE_EDITLINE/ENABLE_GDB_STUB, so -d/-g/--debug/--gdb are
    // unknown there. With the feature enabled the port accepts them; that path has no C oracle.
    let mut subparsers: Vec<&mut dyn SubParser> = Vec::new();
    let features = Features {
        editline: true,
        gdb_stub: true,
    };
    let outcome = parse(&["mGBA", "-d", "-g", "rom.gba"], &mut subparsers, features);
    let arguments = outcome.arguments.expect("debug flags accepted");
    assert!(arguments.debug_at_start);
    assert!(arguments.debug_cli);
    assert!(arguments.debug_gdb);
    assert_eq!(arguments.fname.as_deref(), Some("rom.gba"));

    let outcome = parse(&["mGBA", "--debug", "--gdb"], &mut subparsers, features);
    let arguments = outcome.arguments.expect("debug long options accepted");
    assert!(arguments.debug_cli && arguments.debug_gdb);

    let text = usage("mGBA", None, None, &[], features);
    assert!(text.contains("  -d, --debug                Use command-line debugger\n"));
    assert!(text.contains("  -g, --gdb                  Start GDB session (default port 2345)\n"));
    let text = usage("mGBA", None, None, &[], Features::default());
    assert!(!text.contains("--debug"));
    assert!(!text.contains("--gdb"));
}

fn failure_kinds_are_reported() {
    let mut subparsers: Vec<&mut dyn SubParser> = Vec::new();
    let outcome = parse(&["mGBA", "--bogus"], &mut subparsers, Features::default());
    assert_eq!(
        outcome.failure,
        Some(ParseFailure::UnhandledShortOption('?'))
    );
    assert!(outcome.diagnostics.contains("unknown option -- bogus"));

    let mut subparsers: Vec<&mut dyn SubParser> = Vec::new();
    let outcome = parse(
        &["mGBA", "--scale", "2"],
        &mut subparsers,
        Features::default(),
    );
    assert_eq!(
        outcome.failure,
        Some(ParseFailure::UnhandledShortOption('?'))
    );

    let mut rejecting = RejectingSubParser;
    let mut subparsers: Vec<&mut dyn SubParser> = vec![&mut rejecting];
    let outcome = parse(
        &["mGBA", "--stubborn", "2"],
        &mut subparsers,
        Features::default(),
    );
    assert_eq!(
        outcome.failure,
        Some(ParseFailure::UnhandledLongOption("stubborn".to_owned()))
    );

    let mut graphics = GraphicsSubParser::new();
    let mut subparsers: Vec<&mut dyn SubParser> = vec![&mut graphics];
    let outcome = parse(
        &["mGBA", "one", "two"],
        &mut subparsers,
        Features::default(),
    );
    assert_eq!(
        outcome.failure,
        Some(ParseFailure::UnhandledExtraArgument("one".to_owned()))
    );
}

// --- updater ---------------------------------------------------------------------------------

fn check_manifest(manifest: &str) {
    let _guard = oracle_guard();
    let oracle = unsafe { oracle_updater_new(cstring(manifest).as_ptr()) };
    let rust = UpdaterContext::new(manifest);
    assert_eq!(
        !oracle.is_null(),
        rust.is_some(),
        "init differs for manifest:\n{manifest}"
    );
    let Some(rust) = rust else {
        return;
    };
    let oracle = OracleUpdater(oracle);

    let expected = call(|out, size| unsafe { oracle_updater_platforms(oracle.0, out, size) });
    let mut platforms = rust.platforms();
    platforms.sort();
    let actual: String = platforms
        .iter()
        .map(|platform| format!("{platform}\n"))
        .collect();
    assert_eq!(
        actual, expected,
        "platforms differ for manifest:\n{manifest}"
    );

    let expected = call(|out, size| unsafe { oracle_updater_bucket(oracle.0, out, size) });
    assert_eq!(hex(rust.bucket()), expected, "bucket differs");

    let mut probes: Vec<&str> = vec!["", "win64", "win32", "appimage-x64", "missing"];
    probes.extend(platforms.iter().map(String::as_str));
    for platform in probes {
        let expected = call(|out, size| unsafe {
            oracle_updater_updates(oracle.0, cstring(platform).as_ptr(), out, size)
        });
        let updates = rust.updates(platform);
        let mut actual = String::new();
        for (channel, update) in &updates {
            actual.push_str(&dump_update(channel, update));
        }
        assert_eq!(
            actual, expected,
            "updates differ for platform {platform:?} manifest:\n{manifest}"
        );

        let mut channels: Vec<&str> = updates.keys().map(String::as_str).collect();
        channels.extend(["", "stable", "dev", "medusa.stable", "a.very.long.channel"]);
        for channel in channels {
            let expected = call(|out, size| unsafe {
                oracle_updater_update_for_channel(
                    oracle.0,
                    cstring(platform).as_ptr(),
                    cstring(channel).as_ptr(),
                    out,
                    size,
                )
            });
            let update = rust.update_for_channel(platform, channel);
            assert_eq!(
                dump_update("update", &update),
                expected,
                "channel {channel:?} differs for platform {platform:?}"
            );
        }
    }
}

struct OracleUpdater(*mut c_void);

impl Drop for OracleUpdater {
    fn drop(&mut self) {
        unsafe { oracle_updater_free(self.0) };
    }
}

const MANIFESTS: &[&str] = &[
    "",
    "[meta]\nbucket=https://mgba.io/updates/\n",
    concat!(
        "[meta]\n",
        "bucket=https://mgba.io/updates/\n",
        "\n",
        "[platform.win64]\n",
        "stable.name=mGBA-0.11.0-win64.7z\n",
        "stable.version=0.11.0\n",
        "stable.size=1234567\n",
        "stable.rev=0\n",
        "stable.commit=deadbeef\n",
        "stable.sha256=abcdef0123456789\n",
        "dev.name=mGBA-0.11.0-win64-dev.7z\n",
        "dev.version=0.11.0\n",
        "dev.rev=42\n",
        "dev.commit=cafe\n",
        "dev.sha256=0123\n",
        "\n",
        "[platform.appimage-x64]\n",
        "stable.name=mGBA-0.10.5-x86_64.AppImage\n",
        "stable.version=0.10.5\n",
        "stable.size=0\n",
    ),
    concat!(
        "[platform.win64]\n",
        "medusa.stable.name=mGBA-medusa.7z\n",
        "medusa.stable.version=1.2.3\n",
        "medusa.stable.size=notanumber\n",
        "medusa.dev.rev=-5\n",
        "medusa.broken\n",
        "medusa.\n",
        "plain\n",
        "weird..name=double.dot\n",
        ".name=empty.channel\n",
        "stable.name=first\n",
        "stable.name=second\n",
    ),
    concat!(
        "[platform.p]\n",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.name=too.long\n",
        "short.name=x\n",
        "short.unknown=ignored\n",
    ),
    concat!("[platform.\n", "stable.name=x\n",),
    concat!(
        "[platform.]\n",
        ".name=dotless\n",
        "stable.name=empty.platform\n",
    ),
    concat!(
        "[meta]\n",
        "bucket=\n",
        "[platform.verylongplatformnameverylongplatformnameverylongplatformname]\n",
        "stable.name=long.platform\n",
        "stable.size= 12\n",
        "dev.size=+7\n",
        "dev.rev=999999999999999999999999\n",
        "stable.rev=-999999999999999999999999\n",
        "stable.version=1.2.3\n",
        "dev.version=1.10.0\n",
        "dev.commit=\n",
        "dev.sha256=  \n",
        "dev.size=0x10\n",
        "dev.rev=12abc\n",
    ),
    "[other]\nkey=value\n[platform.win64]\nnotachannel\n",
];

fn manifests_match_c() {
    for manifest in MANIFESTS {
        check_manifest(manifest);
    }

    let mut rng = Rng(0x1234_5678_9abc_def0);
    let platforms = ["win64", "win32", "appimage-x64", "macos", "", "x"];
    let channels = ["stable", "dev", "medusa.stable", "", "beta"];
    let items = [
        "name", "version", "size", "rev", "commit", "sha256", "other",
    ];
    let values = [
        "1",
        "0",
        "-1",
        " 42",
        "+3",
        "999999999999999999999999",
        "",
        "abc",
        "1.2.3",
        "mGBA-1.0.0-win64.7z",
        "deadbeef",
        "12abc",
    ];

    for _ in 0..120 {
        let mut manifest = String::new();
        if rng.below(2) == 0 {
            manifest.push_str("[meta]\nbucket=");
            manifest.push_str(values[rng.below(values.len())]);
            manifest.push('\n');
        }
        let sections = 1 + rng.below(3);
        for _ in 0..sections {
            let platform = platforms[rng.below(platforms.len())];
            manifest.push_str(&format!("[platform.{platform}]\n"));
            let entries = rng.below(8);
            for _ in 0..entries {
                let channel = channels[rng.below(channels.len())];
                let item = items[rng.below(items.len())];
                let value = values[rng.below(values.len())];
                if channel.is_empty() {
                    manifest.push_str(&format!("{item}={value}\n"));
                } else {
                    manifest.push_str(&format!("{channel}.{item}={value}\n"));
                }
            }
        }
        check_manifest(&manifest);
    }
}

fn record_and_load_match_c() {
    let mut rng = Rng(0x0bad_f00d_dead_beef);
    let prefixes = [
        "",
        "update.stable",
        "update.dev",
        "prefix",
        "a",
        // Kept short enough that `prefix.field` fits `char key[128]`; a longer prefix hits the
        // C `_snprintf` truncation bug documented in `src/updater.rs` (the buffer is left
        // unterminated, so the C result is undefined).
        "update.with.a.very.long.prefix.that.goes.on.and.on.and.on.and.on.and.on",
    ];
    let values: [Option<&str>; 6] = [
        None,
        Some(""),
        Some("file.7z"),
        Some(" 12"),
        Some("0x10"),
        Some("a=b"),
    ];
    let sizes = [0u64, 1, 1234567, u64::from(u32::MAX) + 5, u64::MAX];
    let revs = [0i32, 1, -1, i32::MAX, i32::MIN, 42];

    for iteration in 0..150 {
        let prefix = prefixes[rng.below(prefixes.len())];
        let path = values[rng.below(values.len())];
        let version = values[rng.below(values.len())];
        let commit = values[rng.below(values.len())];
        let sha256 = values[rng.below(values.len())];
        let size = sizes[rng.below(sizes.len())];
        let rev = revs[rng.below(revs.len())];

        let update = Update {
            path: path.map(str::to_owned),
            size,
            rev,
            version: version.map(str::to_owned),
            commit: commit.map(str::to_owned),
            sha256: sha256.map(str::to_owned),
        };

        let c_path = path.map(cstring);
        let c_version = version.map(cstring);
        let c_commit = commit.map(cstring);
        let c_sha256 = sha256.map(cstring);
        let _guard = oracle_guard();
        let expected = call(|out, out_size| unsafe {
            oracle_update_record_load(
                cstring(prefix).as_ptr(),
                c_path.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
                size,
                rev,
                c_version
                    .as_ref()
                    .map_or(ptr::null(), |value| value.as_ptr()),
                c_commit
                    .as_ref()
                    .map_or(ptr::null(), |value| value.as_ptr()),
                c_sha256
                    .as_ref()
                    .map_or(ptr::null(), |value| value.as_ptr()),
                out,
                out_size,
            )
        });

        let mut config = CoreConfig::new(None);
        record(&mut config, prefix, &update);
        let mut actual = dump_config("config", &config);
        match load(&config, prefix) {
            Some(loaded) => {
                actual.push_str("loaded=1\n");
                actual.push_str(&dump_update("load", &loaded));
            }
            None => actual.push_str("loaded=0\n"),
        }
        assert_eq!(
            actual, expected,
            "record/load differs for iteration {iteration} prefix {prefix:?}"
        );
    }
}

fn register_matches_c() {
    let executables = [
        "mGBA.exe",
        "C:\\Games\\mGBA\\mGBA.exe",
        "C:/Games/mGBA/mGBA.exe",
        "/usr/bin/mgba",
        "C:\\a\\b\\c\\mGBA.exe",
        "C:\\single",
    ];
    let update_paths = [
        "mGBA-0.11.0-win64.7z",
        "archive.tar.gz",
        "noext",
        "C:/dir.v1/file",
        ".hidden",
        "",
        "a/b.c/d",
    ];

    unsafe { oracle_set_directory(cstring(ORACLE_DIRECTORY).as_ptr()) };

    for executable in executables {
        for update_path in update_paths {
            let _guard = oracle_guard();
            let expected = call(|out, size| unsafe {
                oracle_update_register(
                    cstring(executable).as_ptr(),
                    cstring(update_path).as_ptr(),
                    out,
                    size,
                )
            });

            let mut config = CoreConfig::new(None);
            register(&mut config, executable, update_path);
            let mut actual = dump_config("config", &config);
            actual.push_str(&format!("root={}\n", hex(root(&config))));
            actual.push_str(&format!("command={}\n", hex(command(&config))));
            actual.push_str(&format!(
                "extension={}\n",
                hex(feature_cli::updater::archive_extension_of(&config))
            ));
            match archive_path_in(ORACLE_DIRECTORY, &config) {
                Some(archive) => actual.push_str(&format!("archive={}\n", hex(Some(&archive)))),
                None => actual.push_str("archive=-\n"),
            }
            deregister(&mut config);
            actual.push_str(&dump_config("deregistered", &config));

            assert_eq!(
                actual, expected,
                "register differs for {executable:?} / {update_path:?}"
            );
        }
    }
}

/// One test runs the whole differential suite: the usage/version oracle captures the process
/// stdout, and the harness prints test progress to the same handle between parallel tests.
#[test]
fn differential_suite() {
    curated_arguments_match_c();
    random_arguments_match_c();
    long_override_keys_match_c();
    usage_matches_c();
    version_matches_c();
    feature_flags_match_the_c_build();
    failure_kinds_are_reported();
    manifests_match_c();
    record_and_load_match_c();
    register_matches_c();
}

// --- deterministic PRNG ----------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}
