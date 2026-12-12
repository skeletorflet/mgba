//! Port of `src/platform/headless-main.c`.
//!
//! The C file is a frontend around `struct mCore`: it parses the generic options plus `-S`
//! (stop at an SWI), `-R` (register whose value becomes the exit code) and `--script`, sets
//! up logging, installs the platform-specific shutdown hooks, runs until the game shuts down,
//! and maps that outcome to an exit code.
//!
//! [`run`] keeps that control flow. Emulation reaches it through [`HeadlessCore`]; the C
//! `struct mCore` pointers become methods, and the `_dispatchExiting` flag set by the SWI and
//! shutdown callbacks becomes [`RunOutcome`]. A fake core can therefore drive every branch
//! (register validation, ROM load failure, script failure, clean exit with a register value,
//! interruption) without an emulator.
//!
//! Seams:
//! - `mCoreFind` is a caller-supplied factory. The C code searches the linked core registry.
//! - `signal(SIGINT, ...)` is the caller's: [`Host::interrupted`] reports whether the flag was
//!   set while the loop ran.
//! - `mStandardLoggerInit` and `mCoreLoadConfig` are part of [`HeadlessCore::configure`]; the
//!   driver builds the same [`CoreConfig`] the C code hands to the core (port name `headless`,
//!   command line overrides, `idleOptimization=remove`, `logToStdout=true`) but does not read
//!   the user's configuration file itself.
//! - `ENABLE_SCRIPTING` is assumed on: `--script` is always accepted. A core without scripting
//!   returns `false` from [`HeadlessCore::load_script`].
//! - The debugger options (`-d`/`-g`) stay off, matching the oracle build of `feature-cli`.
//!   `mArgumentsApplyFileLoads` is available as an optional trait hook; the default does
//!   nothing, like the `ENABLE_VFS`-less builds other ports use.

use core_config::CoreConfig;
use feature_cli::commandline::{Arguments, Features, LongOption, SubParser, parse, usage, version};

use crate::Platform;
use crate::host::Host;
use crate::numbers::strtol_base0;

/// `HEADLESS_OPTIONS`.
pub const HEADLESS_OPTIONS: &str = "S:R:";

/// `headlessUsage`, with the `ENABLE_SCRIPTING` line included.
pub const HEADLESS_USAGE: &str = "Additional options:\n  \
    -S SWI           Run until specified SWI call before exiting\n  \
    -R REGISTER      General purpose register to return as exit code\n  \
    --script FILE    Run a script on start. Can be passed multiple times\n";

/// `struct HeadlessOpts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadlessOptions {
    /// `-S`: `exitSwiImmediate`, 3 (shutdown) when the option is absent.
    pub exit_swi_immediate: i32,
    /// `-R`: `returnCodeRegister`.
    pub return_code_register: Option<String>,
    /// `--script`, in command line order.
    pub scripts: Vec<String>,
}

impl Default for HeadlessOptions {
    fn default() -> Self {
        // `struct HeadlessOpts headlessOpts = { 3, NULL };`
        Self {
            exit_swi_immediate: 3,
            return_code_register: None,
            scripts: Vec::new(),
        }
    }
}

impl SubParser for HeadlessOptions {
    fn usage(&self) -> Option<&str> {
        Some(HEADLESS_USAGE)
    }

    fn extra_options(&self) -> &str {
        HEADLESS_OPTIONS
    }

    fn long_options(&self) -> Vec<LongOption> {
        vec![LongOption {
            name: "script".to_owned(),
            has_arg: true,
            val: 0,
        }]
    }

    fn parse(&mut self, option: char, arg: Option<&str>) -> bool {
        match option {
            'S' => match parse_swi(arg.unwrap_or_default()) {
                Some(swi) => {
                    self.exit_swi_immediate = swi;
                    true
                }
                None => false,
            },
            'R' => {
                self.return_code_register = Some(arg.unwrap_or_default().to_owned());
                true
            }
            _ => false,
        }
    }

    fn parse_long(&mut self, option: &str, arg: Option<&str>) -> bool {
        if option != "script" {
            return false;
        }
        self.scripts.push(arg.unwrap_or_default().to_owned());
        true
    }
}

/// `_parseSwi`: `strtol(arg, &end, 0)` with an end-of-string test and a `UINT8_MAX` ceiling.
///
/// Negative values pass the C test (only `> UINT8_MAX` is rejected), so they are returned too.
/// An empty string parses as zero, like `strtol` with no digits and an empty end pointer.
#[must_use]
pub fn parse_swi(text: &str) -> Option<i32> {
    let (value, errno_clear, end) = strtol_base0(text);
    if !errno_clear || end != text.len() || value > i64::from(u8::MAX) {
        return None;
    }
    Some(value as i32)
}

/// `enum mCoreRegisterType`, limited to what the exit code check observes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterKind {
    /// `mCORE_REGISTER_GPR`.
    Gpr,
    /// Any other register type.
    Other,
}

/// `struct mCoreRegisterInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterInfo {
    /// `name`.
    pub name: String,
    /// `aliases`, already terminated by the core.
    pub aliases: Vec<String>,
    /// `width`.
    pub width: u8,
    /// `mask`.
    pub mask: u32,
    /// `type`.
    pub kind: RegisterKind,
}

/// `_headlessCheckResiger`: the register must exist, be a general-purpose register of at most
/// four bytes, and have exactly the mask its width implies.
///
/// `strcasecmp` makes the lookup case-insensitive. A width of zero would shift by 32 in C
/// (undefined); the port rejects it.
#[must_use]
pub fn is_return_code_register(registers: &[RegisterInfo], name: &str) -> bool {
    let Some(register) = registers.iter().find(|register| {
        register.name.eq_ignore_ascii_case(name)
            || register
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
    }) else {
        return false;
    };

    if register.width == 0 || register.width > 4 {
        return false;
    }
    if register.kind != RegisterKind::Gpr {
        return false;
    }
    let expected = u32::MAX >> (u32::from(4 - register.width) * 8);
    register.mask == expected
}

/// What one `core->runLoop(core)` iteration reports to the driver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunOutcome {
    /// The SWI/shutdown callback set `_dispatchExiting`.
    pub exit_requested: bool,
    /// The callback that requested exit also reads the `-R` register (`_headlessCallback`,
    /// `_headlessSwi16` and `_headlessSwi32` do; a signal handler does not).
    pub read_return_register: bool,
}

impl RunOutcome {
    /// Keep looping.
    pub const CONTINUE: Self = Self {
        exit_requested: false,
        read_return_register: false,
    };

    /// The game shut down, and the exit code should be read from the `-R` register.
    pub const EXIT_READING_REGISTER: Self = Self {
        exit_requested: true,
        read_return_register: true,
    };

    /// The game shut down without a configured exit register.
    pub const EXIT: Self = Self {
        exit_requested: true,
        read_return_register: false,
    };
}

/// The `mCore` members `headless-main.c` uses.
pub trait HeadlessCore {
    /// `core->init`.
    fn init(&mut self);
    /// `core->platform`.
    fn platform(&self) -> Platform;
    /// `mCoreInitConfig` + `mArgumentsApply` + `mCoreLoadConfig` and logger setup.
    fn configure(&mut self, config: &CoreConfig);
    /// `core->listRegisters`.
    fn list_registers(&self) -> Vec<RegisterInfo>;
    /// `core->readRegister`. The C callback ignores a failed read and leaves `_exitCode` at 0.
    fn read_register(&mut self, name: &str) -> Option<i32>;
    /// `((struct GBA*) core->board)->hardCrash = false`.
    fn set_hard_crash(&mut self, hard_crash: bool);
    /// `callbacks.shutdown = _headlessCallback; core->addCoreCallbacks(...)`.
    fn install_shutdown_exit(&mut self);
    /// `cpu->irqh.swi16/swi32 = _headlessSwi16/_headlessSwi32` and the saved originals.
    fn install_swi_exit(&mut self, immediate: i32);
    /// `mCoreLoadFile`.
    fn load_rom(&mut self, path: &str) -> bool;
    /// `core->reset`.
    fn reset(&mut self);
    /// `mCoreLoadStateNamed`; a missing or unreadable state is skipped by the driver.
    fn load_savestate(&mut self, path: &str) -> bool;
    /// `mScriptContextLoadFile`.
    fn load_script(&mut self, path: &str) -> bool;
    /// `mArgumentsApplyFileLoads`. The default matches an `ENABLE_VFS`-less build.
    fn apply_file_loads(&mut self, _arguments: &Arguments) {}
    /// `core->runLoop`, until the SWI/shutdown callback or a signal stops it.
    fn run_loop(&mut self) -> RunOutcome;
    /// `core->unloadROM`.
    fn unload_rom(&mut self);
    /// `mStandardLoggerDeinit`, `mCoreConfigDeinit`, `core->deinit`.
    fn deinit(&mut self);
}

/// Port of `main`.
///
/// Returns the C process exit status: `cleanExit ? _exitCode : uncleanExit`, where
/// `uncleanExit` is 1 for an argument or load failure.
pub fn run(
    argv: &[String],
    features: Features,
    find_core: &mut dyn FnMut(&str) -> Option<Box<dyn HeadlessCore>>,
    host: Host<'_>,
) -> i32 {
    let Host {
        out,
        err,
        clock: _,
        interrupted,
    } = host;
    let arg0 = argv.first().map_or("", String::as_str);
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();

    let mut options = HeadlessOptions::default();
    let mut outcome = {
        let mut subparsers: [&mut dyn SubParser; 1] = [&mut options];
        parse(&argv, &mut subparsers, features)
    };
    let _ = err.write_all(outcome.diagnostics.as_bytes());

    let arguments = outcome.arguments.take().unwrap_or_default();
    // `if (!args.fname) parsed = false;`
    let parsed = arguments.fname.is_some();
    if !parsed || arguments.show_help {
        let text = usage(arg0, None, None, &[&options], features);
        let _ = out.write_all(text.as_bytes());
        return if parsed { 0 } else { 1 };
    }

    if arguments.show_version {
        let text = version(arg0);
        let _ = out.write_all(text.as_bytes());
        return 0;
    }

    let fname = arguments.fname.clone().expect("parsed implies a file name");
    let Some(mut core) = find_core(&fname) else {
        return 1;
    };

    core.init();
    let mut config = CoreConfig::new(Some("headless"));
    arguments.apply(&mut [&mut options], &mut config);
    config.set_default_value("idleOptimization", Some("remove"));
    config.set_default_int_value("logToStdout", 1);
    core.configure(&config);

    let return_code_register = options.return_code_register.clone();
    if let Some(name) = &return_code_register
        && !is_return_code_register(&core.list_registers(), name)
    {
        core.deinit();
        return 1;
    }

    match core.platform() {
        Platform::Gba => {
            core.set_hard_crash(false);
            if options.exit_swi_immediate == 3 {
                core.install_shutdown_exit();
            } else {
                core.install_swi_exit(options.exit_swi_immediate);
            }
        }
        Platform::Gb => core.install_shutdown_exit(),
        Platform::Other => {
            core.deinit();
            return 1;
        }
    }

    if !core.load_rom(&fname) {
        core.deinit();
        return 1;
    }

    core.reset();
    core.apply_file_loads(&arguments);
    if let Some(path) = &arguments.savestate {
        let _ = core.load_savestate(path);
    }

    for script in &options.scripts {
        if !core.load_script(script) {
            core.unload_rom();
            core.deinit();
            return 1;
        }
    }

    let mut exit_code = 0;
    loop {
        let outcome = core.run_loop();
        if outcome.exit_requested {
            if outcome.read_return_register
                && let Some(name) = &return_code_register
                && let Some(value) = core.read_register(name)
            {
                exit_code = value;
            }
            break;
        }
        if interrupted() {
            break;
        }
    }

    core.unload_rom();
    core.deinit();
    exit_code
}
