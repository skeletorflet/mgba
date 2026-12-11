//! Port of `src/debugger/cli-debugger-scripting.c` and the debugger-facing
//! half of `struct mScriptBridge`.
//!
//! The C script engine hands each line of a `.mrc` file to
//! `CLIDebuggerRunCommand`. Here [`CliScriptEngine`] does the same through
//! [`CLIDebugger::run_command`]. [`ScriptBridge`] is a small replacement for
//! `mScriptBridge` that owns engines and gives the CLI the
//! [`ScriptingHost`] hooks it uses (`source`, symbol lookup and entry
//! notification).

use gdb_stub::{EntryInfo, EntryReason};

use crate::debugger::CLIDebugger;

/// One script engine (`struct mScriptEngine`).
pub trait ScriptEngine {
    /// C `se->name`.
    fn name(&self) -> &str;
    /// C `se->init`.
    fn init(&mut self) -> bool {
        true
    }
    /// C `se->deinit`.
    fn deinit(&mut self) {}
    /// C `se->isScript`.
    fn is_script(&self, name: &str, data: &[u8]) -> bool;
    /// C `se->loadScript`.
    fn load_script(&mut self, name: &str, data: &[u8]) -> bool;
    /// C `se->run`.
    fn run(&mut self, debugger: &mut CLIDebugger);
    /// C `se->lookupSymbol`.
    fn lookup_symbol(&self, _name: &str) -> Option<i32> {
        None
    }
    /// C `se->debuggerEntered`.
    fn debugger_entered(&mut self, _reason: EntryReason, _info: Option<&EntryInfo>) {}
}

/// The debugger-facing hooks of `struct mScriptBridge`.
pub trait ScriptingHost {
    /// Opens `name` and offers it to the installed engines.
    fn load_script(&mut self, name: &str) -> bool;
    /// C `mScriptBridgeRun`.
    fn run(&mut self, debugger: &mut CLIDebugger);
    /// C `mScriptBridgeLookupSymbol`.
    fn lookup_symbol(&mut self, _name: &str) -> Option<i32> {
        None
    }
    /// C `mScriptBridgeDebuggerEntered`.
    fn debugger_entered(&mut self, _reason: EntryReason, _info: Option<&EntryInfo>) {}
}

/// The CLI script engine (`struct CLIScriptEngine`), selected by the `.mrc`
/// extension.
#[derive(Default)]
pub struct CliScriptEngine {
    statements: Vec<String>,
}

impl CliScriptEngine {
    /// Creates an empty engine.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The commands loaded by the last [`ScriptEngine::load_script`].
    #[must_use]
    pub fn statements(&self) -> &[String] {
        &self.statements
    }

    fn clear(&mut self) {
        self.statements.clear();
    }
}

impl ScriptEngine for CliScriptEngine {
    fn name(&self) -> &str {
        "cli-debugger"
    }

    fn is_script(&self, name: &str, _data: &[u8]) -> bool {
        name.ends_with(".mrc")
    }

    fn load_script(&mut self, _name: &str, data: &[u8]) -> bool {
        self.clear();
        let mut position = 0usize;
        while position < data.len() {
            let start = position;
            let mut end = position;
            while end < data.len() && end - start < 255 {
                let byte = data[end];
                end += 1;
                if byte == b'\n' {
                    break;
                }
            }
            if end == start {
                break;
            }
            let mut line = &data[start..end];
            if line.last() == Some(&b'\n') {
                line = &line[..line.len() - 1];
            }
            self.statements
                .push(String::from_utf8_lossy(line).into_owned());
            position = end;
        }
        true
    }

    fn run(&mut self, debugger: &mut CLIDebugger) {
        for statement in &self.statements {
            debugger.run_command(statement);
        }
    }
}

/// Replacement for `struct mScriptBridge`.
#[derive(Default)]
pub struct ScriptBridge {
    engines: Vec<Box<dyn ScriptEngine>>,
}

impl ScriptBridge {
    /// Creates an empty bridge.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Installs an engine if its initialisation succeeds
    /// (`mScriptBridgeInstallEngine`).
    pub fn install<E: ScriptEngine + 'static>(&mut self, mut engine: E) -> bool {
        if !engine.init() {
            return false;
        }
        self.engines.push(Box::new(engine));
        true
    }

    /// Installs a boxed engine.
    pub fn install_boxed(&mut self, mut engine: Box<dyn ScriptEngine>) -> bool {
        if !engine.init() {
            return false;
        }
        self.engines.push(engine);
        true
    }

    /// Number of installed engines.
    #[must_use]
    pub fn len(&self) -> usize {
        self.engines.len()
    }

    /// Whether no engine is installed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.engines.is_empty()
    }
}

impl Drop for ScriptBridge {
    fn drop(&mut self) {
        for engine in &mut self.engines {
            engine.deinit();
        }
    }
}

impl ScriptingHost for ScriptBridge {
    fn load_script(&mut self, name: &str) -> bool {
        let Ok(data) = std::fs::read(name) else {
            return false;
        };
        let mut success = false;
        for engine in &mut self.engines {
            if !success && engine.is_script(name, &data) {
                success = engine.load_script(name, &data);
            }
        }
        success
    }

    fn run(&mut self, debugger: &mut CLIDebugger) {
        for engine in &mut self.engines {
            engine.run(debugger);
        }
    }

    fn lookup_symbol(&mut self, name: &str) -> Option<i32> {
        for engine in &self.engines {
            if let Some(value) = engine.lookup_symbol(name) {
                return Some(value);
            }
        }
        None
    }

    fn debugger_entered(&mut self, reason: EntryReason, info: Option<&EntryInfo>) {
        for engine in &mut self.engines {
            engine.debugger_entered(reason, info);
        }
    }
}
