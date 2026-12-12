//! Lua scripting for the GUI: the frontend side of `rust/ports/scripting`.
//!
//! [`Host`] implements [`ScriptCore`] over the shared [`Emulator`], so Lua's `emu` object can read
//! and write memory, registers, keys and savestates and advance the machine. A script is loaded
//! and run once; frame callbacks it registered keep firing while the GUI drives
//! [`Runtime::run_frame`] instead of the core directly.
//!
//! Errors are both written to stderr (with source and line) and collected in a shared sink so the
//! GUI can show the failing message in its error dialog.

use std::cell::RefCell;
use std::rc::Rc;

use scripting::mlua::Value;
use scripting::{
    CoreEvent, CoreEventHandler, GameInfo, LogLevel, Logger, MemoryBlock, SavestateFlags,
    ScriptContext, ScriptCore,
};

use crate::emulator::Emulator;

/// Writes the current frame to `path`. `None` has no default path in this frontend.
pub type Screenshot = Rc<dyn Fn(Option<&str>) -> Result<(), String>>;

/// Why a script run did not start or finish.
pub enum Error {
    /// The script console already reported the Lua error; the sink holds the message.
    Reported,
    /// The bridge or frontend failed before Lua could report anything.
    Message(String),
}

/// The emulator operations the Lua bridge needs.
pub trait Emu {
    fn platform(&self) -> scripting::Platform;
    fn frame_counter(&self) -> u32;
    fn frame_cycles(&self) -> i32;
    fn frequency(&self) -> i32;
    fn game_info(&self) -> GameInfo;
    fn rom_size(&mut self) -> i64;
    fn checksum(&mut self, kind: scripting::ChecksumType) -> Option<scripting::Checksum>;

    fn reset(&mut self);
    fn run_frame(&mut self);
    fn step(&mut self);

    fn save_state(&mut self) -> Vec<u8>;
    fn load_state(&mut self, data: &[u8]) -> bool;

    fn set_keys(&mut self, keys: u32);
    fn add_keys(&mut self, keys: u32);
    fn clear_keys(&mut self, keys: u32);
    fn get_keys(&self) -> u32;

    fn bus_read8(&mut self, address: u32) -> u32;
    fn bus_read16(&mut self, address: u32) -> u32;
    fn bus_read32(&mut self, address: u32) -> u32;
    fn bus_write8(&mut self, address: u32, value: u8);
    fn bus_write16(&mut self, address: u32, value: u16);
    fn bus_write32(&mut self, address: u32, value: u32);

    fn raw_read8(&mut self, address: u32, segment: i32) -> u32;
    fn raw_read16(&mut self, address: u32, segment: i32) -> u32;
    fn raw_read32(&mut self, address: u32, segment: i32) -> u32;
    fn raw_write8(&mut self, address: u32, segment: i32, value: u8);
    fn raw_write16(&mut self, address: u32, segment: i32, value: u16);
    fn raw_write32(&mut self, address: u32, segment: i32, value: u32);

    fn read_register(&mut self, name: &str) -> Option<i32>;
    fn write_register(&mut self, name: &str, value: i32) -> bool;

    fn memory_blocks(&mut self) -> Vec<MemoryBlock>;
    fn current_cycle(&self) -> u64;
}

impl Emu for Emulator {
    fn platform(&self) -> scripting::Platform {
        self.script_platform()
    }

    fn frame_counter(&self) -> u32 {
        self.frame_counter()
    }

    fn frame_cycles(&self) -> i32 {
        self.frame_cycles()
    }

    fn frequency(&self) -> i32 {
        self.frequency()
    }

    fn game_info(&self) -> GameInfo {
        self.game_info()
    }

    fn rom_size(&mut self) -> i64 {
        self.rom_size()
    }

    fn checksum(&mut self, kind: scripting::ChecksumType) -> Option<scripting::Checksum> {
        self.checksum(kind)
    }

    fn reset(&mut self) {
        self.reset();
    }

    fn run_frame(&mut self) {
        self.run_frame();
    }

    fn step(&mut self) {
        self.step();
    }

    fn save_state(&mut self) -> Vec<u8> {
        self.save_state()
    }

    fn load_state(&mut self, data: &[u8]) -> bool {
        self.load_state(data)
    }

    fn set_keys(&mut self, keys: u32) {
        self.set_keys(keys);
    }

    fn add_keys(&mut self, keys: u32) {
        self.add_keys(keys);
    }

    fn clear_keys(&mut self, keys: u32) {
        self.clear_keys(keys);
    }

    fn get_keys(&self) -> u32 {
        self.keys()
    }

    fn bus_read8(&mut self, address: u32) -> u32 {
        self.bus_read8(address)
    }

    fn bus_read16(&mut self, address: u32) -> u32 {
        self.bus_read16(address)
    }

    fn bus_read32(&mut self, address: u32) -> u32 {
        self.bus_read32(address)
    }

    fn bus_write8(&mut self, address: u32, value: u8) {
        self.bus_write8(address, value);
    }

    fn bus_write16(&mut self, address: u32, value: u16) {
        self.bus_write16(address, value);
    }

    fn bus_write32(&mut self, address: u32, value: u32) {
        self.bus_write32(address, value);
    }

    fn raw_read8(&mut self, address: u32, segment: i32) -> u32 {
        self.raw_read8(address, segment)
    }

    fn raw_read16(&mut self, address: u32, segment: i32) -> u32 {
        self.raw_read16(address, segment)
    }

    fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        self.raw_read32(address, segment)
    }

    fn raw_write8(&mut self, address: u32, segment: i32, value: u8) {
        self.raw_write8(address, segment, value);
    }

    fn raw_write16(&mut self, address: u32, segment: i32, value: u16) {
        self.raw_write16(address, segment, value);
    }

    fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        self.raw_write32(address, segment, value);
    }

    fn read_register(&mut self, name: &str) -> Option<i32> {
        self.read_register(name)
    }

    fn write_register(&mut self, name: &str, value: i32) -> bool {
        self.write_register(name, value)
    }

    fn memory_blocks(&mut self) -> Vec<MemoryBlock> {
        self.memory_blocks()
    }

    fn current_cycle(&self) -> u64 {
        self.current_cycle()
    }
}

/// The [`ScriptCore`] installed as Lua's `emu`.
pub struct Host<E: Emu> {
    core: Rc<RefCell<E>>,
    handler: RefCell<Option<CoreEventHandler>>,
    screenshot: Screenshot,
    video_size: (u32, u32),
}

impl<E: Emu> Host<E> {
    /// Builds a host around a shared core.
    #[must_use]
    pub fn new(core: Rc<RefCell<E>>, screenshot: Screenshot, video_size: (u32, u32)) -> Self {
        Self {
            core,
            handler: RefCell::new(None),
            screenshot,
            video_size,
        }
    }

    /// Advances one frame and fires the `frame` callback, as `_GBCoreRunFrame` does.
    pub fn advance_frame(&self) {
        self.core.borrow_mut().run_frame();
        self.emit(CoreEvent::Frame);
    }

    fn emit(&self, event: CoreEvent) {
        let handler = self.handler.borrow().clone();
        if let Some(handler) = handler {
            handler(event);
        }
    }
}

impl<E: Emu> ScriptCore for Host<E> {
    fn platform(&self) -> scripting::Platform {
        self.core.borrow().platform()
    }

    fn frame_counter(&self) -> u32 {
        self.core.borrow().frame_counter()
    }

    fn frame_cycles(&self) -> i32 {
        self.core.borrow().frame_cycles()
    }

    fn frequency(&self) -> i32 {
        self.core.borrow().frequency()
    }

    fn game_info(&self) -> GameInfo {
        self.core.borrow().game_info()
    }

    fn rom_size(&self) -> i64 {
        self.core.borrow_mut().rom_size()
    }

    fn checksum(&self, kind: scripting::ChecksumType) -> Option<scripting::Checksum> {
        self.core.borrow_mut().checksum(kind)
    }

    fn reset(&self) {
        self.core.borrow_mut().reset();
    }

    fn run_frame(&self) {
        self.advance_frame();
    }

    fn step(&self) {
        self.core.borrow_mut().step();
    }

    fn set_keys(&self, keys: u32) {
        self.core.borrow_mut().set_keys(keys);
    }

    fn add_keys(&self, keys: u32) {
        self.core.borrow_mut().add_keys(keys);
    }

    fn clear_keys(&self, keys: u32) {
        self.core.borrow_mut().clear_keys(keys);
    }

    fn get_keys(&self) -> u32 {
        self.core.borrow().get_keys()
    }

    fn bus_read8(&self, address: u32) -> u32 {
        self.core.borrow_mut().bus_read8(address)
    }

    fn bus_read16(&self, address: u32) -> u32 {
        self.core.borrow_mut().bus_read16(address)
    }

    fn bus_read32(&self, address: u32) -> u32 {
        self.core.borrow_mut().bus_read32(address)
    }

    fn bus_write8(&self, address: u32, value: u8) {
        self.core.borrow_mut().bus_write8(address, value);
    }

    fn bus_write16(&self, address: u32, value: u16) {
        self.core.borrow_mut().bus_write16(address, value);
    }

    fn bus_write32(&self, address: u32, value: u32) {
        self.core.borrow_mut().bus_write32(address, value);
    }

    fn read_register(&self, name: &str) -> Option<i32> {
        self.core.borrow_mut().read_register(name)
    }

    fn write_register(&self, name: &str, value: i32) -> bool {
        self.core.borrow_mut().write_register(name, value)
    }

    fn save_state(&self, _flags: SavestateFlags) -> Option<Vec<u8>> {
        let state = self.core.borrow_mut().save_state();
        (!state.is_empty()).then_some(state)
    }

    fn load_state(&self, data: &[u8], _flags: SavestateFlags) -> bool {
        self.core.borrow_mut().load_state(data)
    }

    fn save_state_file(&self, path: &str, flags: SavestateFlags) -> bool {
        self.save_state(flags)
            .is_some_and(|state| std::fs::write(path, state).is_ok())
    }

    fn load_state_file(&self, path: &str, flags: SavestateFlags) -> bool {
        std::fs::read(path).is_ok_and(|state| self.load_state(&state, flags))
    }

    fn take_screenshot(&self, path: Option<&str>) {
        if let Err(message) = (self.screenshot)(path) {
            eprintln!("mgba-ui: screenshot: {message}");
        }
    }

    fn video_size(&self) -> (u32, u32) {
        self.video_size
    }

    fn list_memory_blocks(&self) -> Vec<MemoryBlock> {
        self.core.borrow_mut().memory_blocks()
    }

    fn raw_read8(&self, address: u32, segment: i32) -> u32 {
        self.core.borrow_mut().raw_read8(address, segment)
    }

    fn raw_read16(&self, address: u32, segment: i32) -> u32 {
        self.core.borrow_mut().raw_read16(address, segment)
    }

    fn raw_read32(&self, address: u32, segment: i32) -> u32 {
        self.core.borrow_mut().raw_read32(address, segment)
    }

    fn raw_write8(&self, address: u32, segment: i32, value: u8) {
        self.core.borrow_mut().raw_write8(address, segment, value);
    }

    fn raw_write16(&self, address: u32, segment: i32, value: u16) {
        self.core.borrow_mut().raw_write16(address, segment, value);
    }

    fn raw_write32(&self, address: u32, segment: i32, value: u32) {
        self.core.borrow_mut().raw_write32(address, segment, value);
    }

    fn current_cycle(&self) -> u64 {
        self.core.borrow().current_cycle()
    }
}

/// Most console lines kept in the scripting window before the oldest are dropped.
const MAX_OUTPUT_LINES: usize = 400;

/// A started script: the Lua state plus the host the frame loop drives.
pub struct Runtime {
    // Kept alive for the whole run so callbacks and `emu` stay usable.
    _context: ScriptContext,
    host: Rc<Host<Emulator>>,
    output: Rc<RefCell<Vec<String>>>,
}

impl Runtime {
    /// Creates an empty scripting console attached to `core`.
    ///
    /// `console`/`print` output is appended to `output`, and Lua errors are reported through
    /// both `errors` and `output` so the window can show them inline.
    pub fn console(
        core: Rc<RefCell<Emulator>>,
        screenshot: Screenshot,
        video_size: (u32, u32),
        errors: Rc<RefCell<Vec<String>>>,
        output: Rc<RefCell<Vec<String>>>,
    ) -> Result<Self, Error> {
        let context = ScriptContext::with_logger(Rc::new(ConsoleLogger {
            errors,
            output: Rc::clone(&output),
        }));
        let host = Rc::new(Host::new(core, screenshot, video_size));
        context
            .attach_core(host.clone())
            .map_err(|error| Error::Message(format!("script bridge: {error}")))?;
        install_frame_advance(&context)
            .map_err(|error| Error::Message(format!("script bridge: {error}")))?;
        Ok(Self {
            _context: context,
            host,
            output,
        })
    }

    /// Creates the console, then loads and runs `path`.
    ///
    /// The chunk runs to completion here. Scripts that call `emu:runFrame()` advance frames
    /// during this call; the returned runtime then lets the GUI continue with any `frame`
    /// callbacks the chunk registered.
    pub fn start(
        core: Rc<RefCell<Emulator>>,
        path: &str,
        screenshot: Screenshot,
        video_size: (u32, u32),
        errors: Rc<RefCell<Vec<String>>>,
        output: Rc<RefCell<Vec<String>>>,
    ) -> Result<Self, Error> {
        let runtime = Self::console(core, screenshot, video_size, errors, output)?;
        runtime.load(path)?;
        Ok(runtime)
    }

    /// Loads and runs a script file into this context.
    pub fn load(&self, path: &str) -> Result<(), Error> {
        self._context.load_file(path).map_err(|_| Error::Reported)?;
        self._context.run().map_err(|_| Error::Reported)
    }

    /// Evaluates one console line.
    ///
    /// A line starting with `=` is an expression whose value is printed; anything else runs
    /// as a Lua chunk. `console`/`print` output lands in [`Runtime::output`], and the error
    /// text is returned so the window can show it inline.
    pub fn eval(&self, line: &str) -> Result<(), String> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(());
        }
        let lua = self._context.lua();
        if let Some(expression) = line.strip_prefix('=') {
            let value: Value = lua
                .load(format!("return {expression}"))
                .set_name("=console")
                .eval()
                .map_err(|error| error.to_string())?;
            push_output(&self.output, format_value(&value));
            return Ok(());
        }
        lua.load(line)
            .set_name("=console")
            .exec()
            .map_err(|error| error.to_string())
    }

    /// Runs one frame through the host so `frame` callbacks fire.
    pub fn run_frame(&self) {
        self.host.advance_frame();
    }

    /// Stops the loaded script, dropping its callbacks and breakpoints.
    pub fn stop(&self) {
        self._context.stop();
    }

    /// The name of the loaded script, if any.
    #[must_use]
    pub fn loaded_name(&self) -> Option<String> {
        self._context.loaded_name()
    }
}

/// Formats a Lua value the way the console prints an `=expression` result.
fn format_value(value: &Value) -> String {
    match value {
        Value::Nil => "nil".to_owned(),
        Value::Boolean(value) => value.to_string(),
        Value::Integer(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.to_string_lossy().to_owned(),
        other => format!("{other:?}"),
    }
}

/// Appends one line to a console buffer, dropping the oldest past the cap.
fn push_output(output: &Rc<RefCell<Vec<String>>>, line: impl Into<String>) {
    let mut output = output.borrow_mut();
    if output.len() >= MAX_OUTPUT_LINES {
        output.remove(0);
    }
    output.push(line.into());
}

/// Adds `emu:frameAdvance([count])` as a convenience over repeated `emu:runFrame()` calls.
///
/// mGBA's Lua API names the call `runFrame`; the alias lets scripts drive the machine a fixed
/// number of frames in one line without changing the binding crate.
fn install_frame_advance(context: &ScriptContext) -> scripting::mlua::Result<()> {
    let globals = context.globals();
    globals.set("__mgba_emu", globals.get::<Value>("emu")?)?;
    context
        .lua()
        .load(
            r#"
            local raw = __mgba_emu
            __mgba_emu = nil
            local emu = {}
            emu.frameAdvance = function(_, count)
                count = count or 1
                for _ = 1, count do
                    raw:runFrame()
                end
            end
            setmetatable(emu, {
                __index = function(_, key)
                    local value = raw[key]
                    if type(value) == "function" then
                        return function(_, ...) return value(raw, ...) end
                    end
                    return value
                end,
            })
            _G.emu = emu
            "#,
        )
        .exec()
}

/// Sends script console output to stdout, Lua errors to stderr and to the GUI sinks.
struct ConsoleLogger {
    errors: Rc<RefCell<Vec<String>>>,
    output: Rc<RefCell<Vec<String>>>,
}

impl Logger for ConsoleLogger {
    fn log(&self, level: LogLevel, message: &str) {
        match level {
            LogLevel::Error => {
                eprintln!("{message}");
                self.errors.borrow_mut().push(message.to_owned());
                push_output(&self.output, format!("error: {message}"));
            }
            LogLevel::Info | LogLevel::Warn => {
                println!("{message}");
                push_output(&self.output, message);
            }
        }
    }
}
