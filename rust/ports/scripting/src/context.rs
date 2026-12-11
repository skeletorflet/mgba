//! The script context: Lua state, globals, lifecycle and callbacks.
//!
//! This is the Rust equivalent of `mScriptContext` plus the Lua engine pieces
//! `scripting.c` relies on: a `console` singleton, a `callbacks` manager, the
//! `C` constants table, and the `emu` object installed by
//! [`ScriptContext::attach_core`].

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use mlua::{Function, Lua, MultiValue, Table, Value, Variadic};

use crate::adapter::{Adapter, AdapterHandle};
use crate::console::{LogLevel, Logger, StderrLogger, TextBuffer, TextBufferHandle};
use crate::core::BreakpointType;
use crate::core::{
    DebuggerEntryInfo, DebuggerEntryKind, DebuggerEntryReason, MemoryBlock, ScriptCore,
};

/// An error loading or running a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptError {
    message: String,
}

impl ScriptError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The error text, as Lua reported it (usually with a source and line).
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ScriptError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ScriptError {}

#[derive(Clone)]
enum ScriptSource {
    Memory(Vec<u8>),
    File(PathBuf),
}

struct LoadedScript {
    name: String,
    function: Function,
}

struct CallbackEntry {
    function: Function,
    oneshot: bool,
}

struct CallbackRegistry {
    by_name: HashMap<String, BTreeMap<u32, CallbackEntry>>,
    by_id: HashMap<u32, String>,
    next_id: u32,
}

impl Default for CallbackRegistry {
    fn default() -> Self {
        Self {
            by_name: HashMap::new(),
            by_id: HashMap::new(),
            next_id: 1,
        }
    }
}

impl CallbackRegistry {
    fn add(&mut self, name: &str, function: Function, oneshot: bool) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.by_id.insert(id, name.to_owned());
        self.by_name
            .entry(name.to_owned())
            .or_default()
            .insert(id, CallbackEntry { function, oneshot });
        id
    }

    fn remove(&mut self, id: u32) -> bool {
        let Some(name) = self.by_id.remove(&id) else {
            return false;
        };
        if let Some(table) = self.by_name.get_mut(&name) {
            table.remove(&id);
            if table.is_empty() {
                self.by_name.remove(&name);
            }
        }
        true
    }

    fn clear(&mut self) {
        self.by_name.clear();
        self.by_id.clear();
    }
}

pub(crate) struct Inner {
    lua: Lua,
    logger: RefCell<Rc<dyn Logger>>,
    core: RefCell<Option<Rc<dyn ScriptCore>>>,
    adapter: RefCell<Option<Rc<Adapter>>>,
    callbacks: RefCell<CallbackRegistry>,
    loaded: RefCell<Option<LoadedScript>>,
    last_source: RefCell<Option<(String, ScriptSource)>>,
    last_error: RefCell<Option<String>>,
    stopped: Cell<bool>,
    buffers: RefCell<Vec<Rc<RefCell<TextBuffer>>>>,
}

impl Inner {
    pub(crate) fn lua(&self) -> &Lua {
        &self.lua
    }

    fn logger(&self) -> Rc<dyn Logger> {
        self.logger.borrow().clone()
    }

    fn log(&self, level: LogLevel, message: &str) {
        self.logger().log(level, message);
    }

    /// `_luaError`: prefer `console:error`, fall back to the logger.
    pub(crate) fn report_error_message(&self, message: &str) {
        self.last_error.replace(Some(message.to_owned()));
        let globals = self.lua.globals();
        let Ok(Value::Table(console)) = globals.get::<Value>("console") else {
            self.log(LogLevel::Error, message);
            return;
        };
        let Ok(Value::Function(error)) = console.get::<Value>("error") else {
            self.log(LogLevel::Error, message);
            return;
        };
        if error.call::<()>((console, message.to_owned())).is_err() {
            self.log(LogLevel::Error, message);
        }
    }

    fn add_callback(&self, name: &str, function: Function, oneshot: bool) -> u32 {
        self.callbacks.borrow_mut().add(name, function, oneshot)
    }

    fn remove_callback(&self, id: u32) -> bool {
        self.callbacks.borrow_mut().remove(id)
    }

    fn callback_snapshot(&self, name: &str) -> Vec<(u32, Function, bool)> {
        self.callbacks
            .borrow()
            .by_name
            .get(name)
            .map(|table| {
                table
                    .iter()
                    .map(|(id, entry)| (*id, entry.function.clone(), entry.oneshot))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn call_callback(&self, function: &Function, args: Option<&MultiValue>) {
        let result = if let Some(args) = args {
            function.call::<()>(args.clone())
        } else {
            function.call::<()>(())
        };
        if let Err(error) = result {
            self.report_error_message(&error.to_string());
        }
    }

    pub(crate) fn trigger(&self, name: &str) {
        self.trigger_values(name, None);
    }

    pub(crate) fn trigger_values(&self, name: &str, args: Option<MultiValue>) {
        let entries = self.callback_snapshot(name);
        for (id, function, oneshot) in entries {
            self.call_callback(&function, args.as_ref());
            if oneshot {
                self.remove_callback(id);
            }
        }
    }

    fn handle_core_event(&self, event: crate::core::CoreEvent) {
        match event {
            crate::core::CoreEvent::MemoryBlocksChanged => {
                let adapter = self.adapter.borrow().clone();
                if let Some(adapter) = adapter {
                    let _ = adapter.rebuild_memory(self.lua());
                }
                self.trigger("memoryBlocksChanged");
            }
            crate::core::CoreEvent::Rumble(level) => {
                self.trigger_values(
                    "rumble",
                    Some(MultiValue::from_vec(vec![Value::Number(f64::from(level))])),
                );
            }
            other => self.trigger(other.callback_name()),
        }
    }

    fn compile(&self, name: &str, source: &[u8]) -> mlua::Result<Function> {
        let lua = &self.lua;
        let globals = lua.globals();

        let (chunk_name, script_path, script_dir) = if let Some(custom) = name.strip_prefix('*') {
            (format!("={custom}"), None, None)
        } else if name.is_empty() {
            ("=script".to_owned(), None, None)
        } else {
            (format!("@{name}"), Some(name.to_owned()), dirname(name))
        };

        let chunk = lua.load(source).set_name(chunk_name);
        let env = lua.create_table()?;
        let metatable = lua.create_table()?;
        metatable.set("__index", globals.clone())?;
        metatable.set("__newindex", globals.clone())?;
        env.set_metatable(Some(metatable))?;

        let script = lua.create_table()?;
        if let Some(path) = script_path {
            script.set("path", path)?;
        }
        if let Some(dir) = script_dir {
            script.set("dir", dir.as_str())?;
            if let Ok(require) = globals.get::<Function>("require") {
                script.set("require", make_require_shim(lua, &dir, require)?)?;
            }
        }
        env.set("script", script)?;

        chunk.set_environment(env).into_function()
    }
}

/// A Lua scripting context.
#[derive(Clone)]
pub struct ScriptContext {
    inner: Rc<Inner>,
}

impl Default for ScriptContext {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptContext {
    /// Creates a context that writes script errors to stderr.
    #[must_use]
    pub fn new() -> Self {
        Self::with_logger(Rc::new(StderrLogger))
    }

    /// Creates a context with a custom logger.
    ///
    /// # Panics
    ///
    /// Panics only if Lua cannot allocate its initial state.
    #[must_use]
    pub fn with_logger(logger: Rc<dyn Logger>) -> Self {
        let lua = Lua::new();
        let inner = Rc::new(Inner {
            lua,
            logger: RefCell::new(logger),
            core: RefCell::new(None),
            adapter: RefCell::new(None),
            callbacks: RefCell::new(CallbackRegistry::default()),
            loaded: RefCell::new(None),
            last_source: RefCell::new(None),
            last_error: RefCell::new(None),
            stopped: Cell::new(false),
            buffers: RefCell::new(Vec::new()),
        });
        setup_globals(&inner).expect("initializing Lua globals");
        Self { inner }
    }

    /// Replaces the logger used by `console` and error reporting.
    pub fn set_logger(&self, logger: Rc<dyn Logger>) {
        self.inner.logger.replace(logger);
    }

    /// The current logger.
    #[must_use]
    pub fn logger(&self) -> Rc<dyn Logger> {
        self.inner.logger()
    }

    /// The underlying Lua state, for hosts that need to add their own objects.
    #[must_use]
    pub fn lua(&self) -> &Lua {
        &self.inner.lua
    }

    /// The Lua global table.
    #[must_use]
    pub fn globals(&self) -> Table {
        self.inner.lua.globals()
    }

    /// Loads Lua source under `name`.
    ///
    /// `name` is used for error messages and `script.path`; a leading `*` means
    /// a custom chunk name, matching `_luaLoad` in `lua.c`.
    ///
    /// # Errors
    ///
    /// Returns the syntax error after reporting it through `console:error`.
    pub fn load_source(&self, name: &str, source: &[u8]) -> Result<(), ScriptError> {
        self.install(name, source, ScriptSource::Memory(source.to_vec()))
    }

    /// Reads and loads a script file.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read or does not compile.
    pub fn load_file(&self, path: impl AsRef<Path>) -> Result<(), ScriptError> {
        let path = path.as_ref();
        let name = path.to_string_lossy().into_owned();
        let source = std::fs::read(path).map_err(|error| {
            let message = format!("cannot open {name}: {error}");
            self.inner.report_error_message(&message);
            ScriptError::new(message)
        })?;
        self.install(&name, &source, ScriptSource::File(path.to_path_buf()))
    }

    fn install(
        &self,
        name: &str,
        source: &[u8],
        script_source: ScriptSource,
    ) -> Result<(), ScriptError> {
        self.inner.last_error.replace(None);
        match self.inner.compile(name, source) {
            Ok(function) => {
                *self.inner.loaded.borrow_mut() = Some(LoadedScript {
                    name: name.to_owned(),
                    function,
                });
                *self.inner.last_source.borrow_mut() = Some((name.to_owned(), script_source));
                self.inner.stopped.set(false);
                Ok(())
            }
            Err(error) => {
                let message = error.to_string();
                self.inner.report_error_message(&message);
                Err(ScriptError::new(message))
            }
        }
    }

    /// Runs the chunk loaded by [`Self::load_source`] or [`Self::load_file`].
    ///
    /// # Errors
    ///
    /// Returns a runtime error after reporting it through `console:error`.
    pub fn run(&self) -> Result<(), ScriptError> {
        if self.inner.stopped.get() {
            return Err(ScriptError::new("script is stopped"));
        }
        let function = self
            .inner
            .loaded
            .borrow()
            .as_ref()
            .map(|loaded| loaded.function.clone())
            .ok_or_else(|| ScriptError::new("no script loaded"))?;
        self.inner.last_error.replace(None);
        match function.call::<()>(()) {
            Ok(()) => Ok(()),
            Err(error) => {
                let message = error.to_string();
                self.inner.report_error_message(&message);
                Err(ScriptError::new(message))
            }
        }
    }

    /// Runs the chunk without requiring a separate [`Self::run`].
    ///
    /// # Errors
    ///
    /// Returns a syntax or runtime error.
    pub fn load_and_run(&self, name: &str, source: &[u8]) -> Result<(), ScriptError> {
        self.load_source(name, source)?;
        self.run()
    }

    /// Re-reads the last script and runs it again.
    ///
    /// File-backed scripts pick up changes on disk. Registered callbacks and
    /// watchpoints are kept; call [`Self::stop`] first to discard them.
    ///
    /// # Errors
    ///
    /// Returns an error if no script has been loaded or the new version fails.
    pub fn reload(&self) -> Result<(), ScriptError> {
        let Some((name, source)) = self.inner.last_source.borrow().clone() else {
            return Err(ScriptError::new("no script loaded"));
        };
        let bytes = match &source {
            ScriptSource::Memory(bytes) => bytes.clone(),
            ScriptSource::File(path) => std::fs::read(path).map_err(|error| {
                let message = format!("cannot open {}: {error}", path.display());
                self.inner.report_error_message(&message);
                ScriptError::new(message)
            })?,
        };
        self.install(&name, &bytes, source)?;
        self.run()
    }

    /// Stops the script: drops the loaded chunk, callbacks and breakpoints.
    ///
    /// The last source is remembered, so [`Self::reload`] can start it again.
    /// The core remains attached, matching the lifetime of `emu` in the C
    /// context.
    pub fn stop(&self) {
        self.inner.stopped.set(true);
        self.inner.loaded.replace(None);
        self.inner.callbacks.borrow_mut().clear();
        if let Some(adapter) = self.inner.adapter.borrow().as_ref() {
            adapter.clear_all_breakpoints();
        }
    }

    /// True between a successful load and [`Self::stop`].
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.inner.loaded.borrow().is_some() && !self.inner.stopped.get()
    }

    /// True after [`Self::stop`] and before the next successful load.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.inner.stopped.get()
    }

    /// The name of the loaded script, if any.
    #[must_use]
    pub fn loaded_name(&self) -> Option<String> {
        self.inner
            .loaded
            .borrow()
            .as_ref()
            .map(|loaded| loaded.name.clone())
    }

    /// The last Lua error reported, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<String> {
        self.inner.last_error.borrow().clone()
    }

    /// Attaches a core and installs the `emu` global.
    ///
    /// # Errors
    ///
    /// Returns an error if Lua cannot allocate the `emu` object or its table of
    /// memory domains.
    pub fn attach_core(&self, core: Rc<dyn ScriptCore>) -> mlua::Result<()> {
        self.detach_core();
        let lua = self.inner.lua();
        let memory_table = lua.create_table()?;
        let adapter = Adapter::new(core.clone(), Rc::downgrade(&self.inner), memory_table);
        adapter.rebuild_memory(lua)?;
        lua.globals().set(
            "emu",
            lua.create_userdata(AdapterHandle::new(adapter.clone()))?,
        )?;
        *self.inner.adapter.borrow_mut() = Some(adapter);
        *self.inner.core.borrow_mut() = Some(core.clone());

        let weak = Rc::downgrade(&self.inner);
        core.set_core_event_handler(Some(Rc::new(move |event| {
            if let Some(inner) = weak.upgrade() {
                inner.handle_core_event(event);
            }
        })));
        Ok(())
    }

    /// Removes the `emu` global and the core's event handler.
    pub fn detach_core(&self) {
        let Some(adapter) = self.inner.adapter.borrow_mut().take() else {
            return;
        };
        adapter.core.set_core_event_handler(None);
        adapter.clear_all_breakpoints();
        let _ = self.inner.lua().globals().set("emu", Value::Nil);
        self.inner.core.borrow_mut().take();
    }

    /// The attached core, if any.
    #[must_use]
    pub fn core(&self) -> Option<Rc<dyn ScriptCore>> {
        self.inner.core.borrow().clone()
    }

    /// The memory domains currently exposed through `emu.memory`.
    #[must_use]
    pub fn memory_blocks(&self) -> Vec<MemoryBlock> {
        self.inner
            .adapter
            .borrow()
            .as_ref()
            .map_or_else(Vec::new, |adapter| adapter.memory_blocks())
    }

    /// The console text buffers created so far.
    #[must_use]
    pub fn text_buffers(&self) -> Vec<Rc<RefCell<TextBuffer>>> {
        self.inner.buffers.borrow().clone()
    }

    /// Triggers a named callback, as `mScriptContextTriggerCallback` does.
    pub fn trigger(&self, name: &str) {
        self.inner.trigger(name);
    }

    /// Adds a Rust-side callback.
    pub fn add_callback(&self, name: &str, function: Function) -> u32 {
        self.inner.add_callback(name, function, false)
    }

    /// Adds a one-shot callback.
    pub fn add_oneshot(&self, name: &str, function: Function) -> u32 {
        self.inner.add_callback(name, function, true)
    }

    /// Removes a callback by id.
    pub fn remove_callback(&self, id: u32) -> bool {
        self.inner.remove_callback(id)
    }

    /// Resolves a global integer, used by `mScriptBridgeLookupSymbol`.
    #[must_use]
    pub fn lookup_symbol(&self, name: &str) -> Option<i32> {
        match self.inner.lua.globals().get::<Value>(name).ok()? {
            Value::Integer(value) => i32::try_from(value).ok(),
            Value::Number(value) => Some(value as i32),
            Value::Boolean(value) => Some(i32::from(value)),
            _ => None,
        }
    }

    /// Dispatches a debugger entry to script breakpoint/watchpoint callbacks.
    pub fn debugger_entered(&self, reason: DebuggerEntryReason, info: &DebuggerEntryInfo) {
        if let Some(adapter) = self.inner.adapter.borrow().as_ref() {
            adapter.debugger_entered(reason, info);
        }
    }

    /// Convenience for a watchpoint hit.
    pub fn watchpoint_hit(&self, info: &DebuggerEntryInfo) {
        self.debugger_entered(DebuggerEntryReason::Watchpoint, info);
    }

    /// Convenience for a breakpoint hit.
    pub fn breakpoint_hit(&self, point_id: i64, address: u32, segment: i32, width: i32) {
        let info = DebuggerEntryInfo {
            address,
            segment,
            width,
            point_id,
            kind: DebuggerEntryKind::Breakpoint {
                opcode: 0,
                breakpoint_type: BreakpointType::Hardware,
            },
        };
        self.debugger_entered(DebuggerEntryReason::Breakpoint, &info);
    }
}

/// Splits a path the way `_luaLoad` does: the returned string includes the
/// trailing separator, and accepts either slash on Windows.
fn dirname(path: &str) -> Option<String> {
    let index = path.rfind(['/', '\\'])?;
    Some(path[..=index].to_owned())
}

fn make_require_shim(lua: &Lua, dir: &str, require: Function) -> mlua::Result<Function> {
    let dir = dir.to_owned();
    let extension = std::env::consts::DLL_EXTENSION;
    lua.create_function(move |lua, args: MultiValue| {
        let package: Table = lua.globals().get("package")?;
        let old_path = package.get::<Option<String>>("path")?;
        let old_cpath = package.get::<Option<String>>("cpath")?;
        let new_path = format!(
            "{dir}/?.lua;{dir}/?/init.lua;{}",
            old_path.as_deref().unwrap_or_default()
        );
        let new_cpath = format!(
            "{dir}/?.{extension};{dir}/?/init.{extension};{}",
            old_cpath.as_deref().unwrap_or_default()
        );
        package.set("path", new_path)?;
        package.set("cpath", new_cpath)?;
        let result = require.call::<MultiValue>(args);
        package.set("path", old_path.unwrap_or_default())?;
        package.set("cpath", old_cpath.unwrap_or_default())?;
        result
    })
}

fn setup_globals(inner: &Rc<Inner>) -> mlua::Result<()> {
    let lua = &inner.lua;
    let globals = lua.globals();

    setup_console(inner)?;
    setup_callbacks(inner)?;
    setup_constants(lua, &globals)?;

    let print = make_print_shim(lua, Rc::downgrade(inner), "log")?;
    globals.set("print", print)?;
    let warn = make_print_shim(lua, Rc::downgrade(inner), "warn")?;
    globals.set("warn", warn)?;

    Ok(())
}

fn setup_console(inner: &Rc<Inner>) -> mlua::Result<()> {
    let lua = &inner.lua;
    let console = lua.create_table()?;
    for (name, level) in [
        ("log", LogLevel::Info),
        ("warn", LogLevel::Warn),
        ("error", LogLevel::Error),
    ] {
        let weak = Rc::downgrade(inner);
        console.set(
            name,
            lua.create_function(move |_, (_this, message): (Value, String)| {
                if let Some(inner) = weak.upgrade() {
                    inner.log(level, &message);
                }
                Ok(())
            })?,
        )?;
    }
    let weak = Rc::downgrade(inner);
    console.set(
        "createBuffer",
        lua.create_function(move |_, (_this, name): (Value, Option<String>)| {
            let buffer = Rc::new(RefCell::new(TextBuffer::new(
                name.unwrap_or_else(|| "Untitled buffer".to_owned()),
            )));
            if let Some(inner) = weak.upgrade() {
                inner.buffers.borrow_mut().push(buffer.clone());
            }
            Ok(TextBufferHandle::new(buffer))
        })?,
    )?;
    lua.globals().set("console", console)
}

fn setup_callbacks(inner: &Rc<Inner>) -> mlua::Result<()> {
    let lua = &inner.lua;
    let callbacks = lua.create_table()?;

    for (name, oneshot) in [("add", false), ("oneshot", true)] {
        let weak = Rc::downgrade(inner);
        callbacks.set(
            name,
            lua.create_function(
                move |_, (_this, callback, function): (Value, String, Function)| {
                    Ok(weak
                        .upgrade()
                        .map_or(0, |inner| inner.add_callback(&callback, function, oneshot)))
                },
            )?,
        )?;
    }

    let weak = Rc::downgrade(inner);
    callbacks.set(
        "remove",
        lua.create_function(move |_, (_this, id): (Value, u32)| {
            if let Some(inner) = weak.upgrade() {
                inner.remove_callback(id);
            }
            Ok(())
        })?,
    )?;
    lua.globals().set("callbacks", callbacks)
}

fn make_print_shim(
    lua: &Lua,
    inner: std::rc::Weak<Inner>,
    method: &'static str,
) -> mlua::Result<Function> {
    lua.create_function(move |lua, values: Variadic<Value>| {
        let mut parts = Vec::with_capacity(values.len());
        for value in values.iter() {
            parts.push(value.to_string()?);
        }
        let text = parts.join("\t");
        let globals = lua.globals();
        match globals.get::<Value>("console")? {
            Value::Nil => {
                if inner.upgrade().is_none() {
                    return Ok(());
                }
                println!("{text}");
                Ok(())
            }
            Value::Table(console) => {
                let log: Function = console.get(method)?;
                log.call::<()>((console, text))
            }
            other => Err(mlua::Error::RuntimeError(format!(
                "attempt to index a {} value (global 'console')",
                other.type_name()
            ))),
        }
    })
}

fn setup_constants(lua: &Lua, globals: &Table) -> mlua::Result<()> {
    let constants = lua.create_table()?;

    let platform = lua.create_table()?;
    platform.set("NONE", -1)?;
    platform.set("GBA", 0)?;
    platform.set("GB", 1)?;
    constants.set("PLATFORM", platform)?;

    let checksum = lua.create_table()?;
    checksum.set("CRC32", 0)?;
    checksum.set("MD5", 1)?;
    checksum.set("SHA1", 2)?;
    constants.set("CHECKSUM", checksum)?;

    let savestate = lua.create_table()?;
    savestate.set("SCREENSHOT", 1)?;
    savestate.set("SAVEDATA", 2)?;
    savestate.set("CHEATS", 4)?;
    savestate.set("RTC", 8)?;
    savestate.set("METADATA", 16)?;
    savestate.set("ALL", 31)?;
    constants.set("SAVESTATE", savestate)?;

    let gba_key = lua.create_table()?;
    for (index, name) in [
        "A", "B", "SELECT", "START", "RIGHT", "LEFT", "UP", "DOWN", "R", "L",
    ]
    .into_iter()
    .enumerate()
    {
        gba_key.set(name, index as i32)?;
    }
    constants.set("GBA_KEY", gba_key)?;

    let gb_key = lua.create_table()?;
    for (index, name) in ["A", "B", "SELECT", "START", "RIGHT", "LEFT", "UP", "DOWN"]
        .into_iter()
        .enumerate()
    {
        gb_key.set(name, index as i32)?;
    }
    constants.set("GB_KEY", gb_key)?;

    let watchpoint = lua.create_table()?;
    watchpoint.set("WRITE", 1)?;
    watchpoint.set("READ", 2)?;
    watchpoint.set("RW", 3)?;
    watchpoint.set("WRITE_CHANGE", 5)?;
    constants.set("WATCHPOINT_TYPE", watchpoint)?;

    globals.set("C", constants)
}
