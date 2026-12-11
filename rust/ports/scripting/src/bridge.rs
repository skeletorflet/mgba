//! The multi-engine bridge, a port of `mScriptBridge`.
//!
//! `scripting.c` keeps a table of engines keyed by name. Loading a script tries
//! each engine in turn until one accepts the file; running invokes every
//! engine. The Lua engine below is the v1-style adapter over [`ScriptContext`].

use crate::context::ScriptContext;
use crate::core::{DebuggerEntryInfo, DebuggerEntryReason};

/// `struct mScriptEngine`.
pub trait ScriptEngine {
    /// `name`.
    fn name(&self) -> &str;

    /// `init`. Returning false keeps the engine out of the bridge.
    fn init(&mut self) -> bool {
        true
    }

    /// `deinit`, called when the engine is removed or the bridge is dropped.
    fn deinit(&mut self) {}

    /// `isScript`. `data` is the script contents, which the C version reads
    /// through a `VFile`.
    fn is_script(&self, name: &str, data: &[u8]) -> bool;

    /// `loadScript`. Parses the script but does not run it.
    fn load_script(&mut self, name: &str, data: &[u8]) -> bool;

    /// `run`.
    fn run(&mut self);

    /// `lookupSymbol`.
    fn lookup_symbol(&self, _name: &str) -> Option<i32> {
        None
    }

    /// `debuggerEntered`.
    fn debugger_entered(&mut self, _reason: DebuggerEntryReason, _info: &DebuggerEntryInfo) {}
}

/// A [`ScriptEngine`] backed by a [`ScriptContext`].
pub struct LuaEngine {
    name: String,
    context: ScriptContext,
}

impl LuaEngine {
    /// The engine name used by mGBA's Lua bindings.
    pub const NAME: &'static str = "lua";

    /// Wraps a context.
    #[must_use]
    pub fn new(context: ScriptContext) -> Self {
        Self {
            name: Self::NAME.to_owned(),
            context,
        }
    }

    /// The wrapped context.
    #[must_use]
    pub fn context(&self) -> &ScriptContext {
        &self.context
    }

    /// Consumes the engine, returning its context.
    #[must_use]
    pub fn into_context(self) -> ScriptContext {
        self.context
    }
}

impl ScriptEngine for LuaEngine {
    fn name(&self) -> &str {
        &self.name
    }

    fn is_script(&self, name: &str, _data: &[u8]) -> bool {
        name.ends_with(".lua")
    }

    fn load_script(&mut self, name: &str, data: &[u8]) -> bool {
        self.context.load_source(name, data).is_ok()
    }

    fn run(&mut self) {
        let _ = self.context.run();
    }

    fn lookup_symbol(&self, name: &str) -> Option<i32> {
        self.context.lookup_symbol(name)
    }

    fn debugger_entered(&mut self, reason: DebuggerEntryReason, info: &DebuggerEntryInfo) {
        self.context.debugger_entered(reason, info);
    }
}

/// `struct mScriptBridge`.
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

    /// Installs an engine, replacing one with the same name.
    ///
    /// Returns false if the engine's `init` refuses to load.
    pub fn install_engine(&mut self, mut engine: Box<dyn ScriptEngine>) -> bool {
        if !engine.init() {
            return false;
        }
        let name = engine.name().to_owned();
        if let Some(index) = self
            .engines
            .iter()
            .position(|existing| existing.name() == name)
        {
            self.engines[index].deinit();
            self.engines[index] = engine;
        } else {
            self.engines.push(engine);
        }
        true
    }

    /// Uninstalls an engine by name, calling `deinit`.
    pub fn remove_engine(&mut self, name: &str) -> bool {
        let Some(index) = self.engines.iter().position(|engine| engine.name() == name) else {
            return false;
        };
        self.engines.remove(index).deinit();
        true
    }

    /// The installed engine names, in insertion order.
    #[must_use]
    pub fn engine_names(&self) -> Vec<&str> {
        self.engines.iter().map(|engine| engine.name()).collect()
    }

    /// `mScriptBridgeLoadScript`: the first engine that claims the file parses it.
    pub fn load_script(&mut self, name: &str, data: &[u8]) -> bool {
        for engine in &mut self.engines {
            if engine.is_script(name, data) && engine.load_script(name, data) {
                return true;
            }
        }
        false
    }

    /// Reads `path` and loads it through the engines.
    pub fn load_file(&mut self, path: impl AsRef<std::path::Path>) -> bool {
        let Ok(data) = std::fs::read(path.as_ref()) else {
            return false;
        };
        self.load_script(&path.as_ref().to_string_lossy(), &data)
    }

    /// `mScriptBridgeRun`.
    pub fn run(&mut self) {
        for engine in &mut self.engines {
            engine.run();
        }
    }

    /// `mScriptBridgeLookupSymbol`.
    pub fn lookup_symbol(&self, name: &str) -> Option<i32> {
        self.engines
            .iter()
            .find_map(|engine| engine.lookup_symbol(name))
    }

    /// `mScriptBridgeDebuggerEntered`.
    pub fn debugger_entered(&mut self, reason: DebuggerEntryReason, info: &DebuggerEntryInfo) {
        for engine in &mut self.engines {
            engine.debugger_entered(reason, info);
        }
    }
}

impl Drop for ScriptBridge {
    fn drop(&mut self) {
        for engine in &mut self.engines {
            engine.deinit();
        }
    }
}
