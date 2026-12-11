//! Lua scripting: the frontend side of `rust/ports/scripting`.
//!
//! [`Host`] implements [`ScriptCore`] over a shared core so Lua's `emu` object can read and
//! write memory, registers, keys and savestates and advance the machine. Both runners put
//! their core behind an `Rc<RefCell<_>>` for the run, so script calls and the frame loop never
//! hold a borrow at the same time.
//!
//! `--script` loads and runs the chunk once, before the `--frames` loop. Frames the chunk
//! advances (with `emu:runFrame()` or the `emu:frameAdvance(n)` convenience alias) come first;
//! `--frames` then runs in addition, so a run is always `script frames + --frames` frames and
//! the order is deterministic. Frame callbacks registered by the script keep firing during the
//! `--frames` loop because the loop drives [`Host::advance_frame`], not the core directly.
//!
//! `print`, `console:log` and `console:warn` write to stdout; Lua errors (including the chunk
//! name and line) and `console:error` write to stderr. A Lua failure, a missing script or a
//! bridge failure exits 1.

use std::cell::RefCell;
use std::rc::Rc;

use gba_core::GbaCore;
use gb_core::GbCore;
use scripting::mlua::Value;
use scripting::{
    Checksum, ChecksumType, CoreEvent, CoreEventHandler, GameInfo, LogLevel, Logger, MemoryBlock,
    MemoryBlockFlags, Platform, SavestateFlags, ScriptContext, ScriptCore,
};

/// Writes the current frame to `path`. `None` has no default path in this frontend.
pub(crate) type Screenshot = Rc<dyn Fn(Option<&str>) -> Result<(), String>>;

/// Refreshes frontend state (the renderer mirrors) after a savestate is loaded.
pub(crate) type StateLoaded = Rc<dyn Fn(&[u8])>;

/// Why a script run did not start or finish.
pub(crate) enum Error {
    /// The script console already wrote the Lua error, with source and line, to stderr.
    Reported,
    /// The bridge or frontend failed before Lua could report anything.
    Message(String),
}

/// The emulator operations the Lua bridge needs, with the mutability the ported cores use.
pub(crate) trait Emu {
    fn platform(&self) -> Platform;
    fn frame_counter(&self) -> u32;
    fn frame_cycles(&self) -> i32;
    fn frequency(&self) -> i32;
    fn game_info(&self) -> GameInfo;
    fn rom_size(&mut self) -> i64;
    fn checksum(&mut self, kind: ChecksumType) -> Option<Checksum>;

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

/// The [`ScriptCore`] installed as Lua's `emu`.
pub(crate) struct Host<E: Emu> {
    core: Rc<RefCell<E>>,
    handler: RefCell<Option<CoreEventHandler>>,
    screenshot: Screenshot,
    state_loaded: Option<StateLoaded>,
    video_size: (u32, u32),
}

impl<E: Emu> Host<E> {
    /// Builds a host around a shared core.
    pub(crate) fn new(
        core: Rc<RefCell<E>>,
        screenshot: Screenshot,
        state_loaded: Option<StateLoaded>,
        video_size: (u32, u32),
    ) -> Self {
        Self {
            core,
            handler: RefCell::new(None),
            screenshot,
            state_loaded,
            video_size,
        }
    }

    /// Advances one frame and fires the `frame` callback, as `_GBCoreRunFrame` does.
    pub(crate) fn advance_frame(&self) {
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
    fn platform(&self) -> Platform {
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

    fn checksum(&self, kind: ChecksumType) -> Option<Checksum> {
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
        let loaded = self.core.borrow_mut().load_state(data);
        if loaded && let Some(hook) = &self.state_loaded {
            hook(data);
        }
        loaded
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
            eprintln!("mgba-pure: screenshot: {message}");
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
        self.core
            .borrow_mut()
            .raw_write16(address, segment, value);
    }

    fn raw_write32(&self, address: u32, segment: i32, value: u32) {
        self.core
            .borrow_mut()
            .raw_write32(address, segment, value);
    }

    /// No debugger peripheral is attached to the pure runner.
    fn debugger_attached(&self) -> bool {
        false
    }

    fn current_cycle(&self) -> u64 {
        self.core.borrow().current_cycle()
    }

    fn set_core_event_handler(&self, handler: Option<CoreEventHandler>) {
        *self.handler.borrow_mut() = handler;
    }
}

/// A started script: the Lua state plus the host the frame loop drives.
pub(crate) struct Runtime<E: Emu> {
    // Kept alive for the whole run so callbacks and `emu` stay usable.
    _context: ScriptContext,
    host: Rc<Host<E>>,
}

impl<E: Emu + 'static> Runtime<E> {
    /// Creates the context, attaches the core, then loads and runs `path`.
    ///
    /// The chunk runs to completion here. Scripts that call `emu:runFrame()` advance frames
    /// during this call; the returned runtime then lets the `--frames` loop continue with any
    /// `frame` callbacks the chunk registered.
    pub(crate) fn start(
        core: Rc<RefCell<E>>,
        path: &str,
        screenshot: Screenshot,
        state_loaded: Option<StateLoaded>,
        video_size: (u32, u32),
    ) -> Result<Self, Error> {
        let context = ScriptContext::with_logger(Rc::new(ConsoleLogger));
        let host = Rc::new(Host::new(core, screenshot, state_loaded, video_size));
        context
            .attach_core(host.clone())
            .map_err(|error| Error::Message(format!("script bridge: {error}")))?;
        install_frame_advance(&context)
            .map_err(|error| Error::Message(format!("script bridge: {error}")))?;
        context.load_file(path).map_err(|_| Error::Reported)?;
        context.run().map_err(|_| Error::Reported)?;
        Ok(Self {
            _context: context,
            host,
        })
    }

    /// Runs one frame through the host so `frame` callbacks fire.
    pub(crate) fn run_frame(&self) {
        self.host.advance_frame();
    }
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

/// Sends script console output to stdout and Lua errors to stderr.
struct ConsoleLogger;

impl Logger for ConsoleLogger {
    fn log(&self, level: LogLevel, message: &str) {
        match level {
            LogLevel::Error => eprintln!("{message}"),
            LogLevel::Info | LogLevel::Warn => println!("{message}"),
        }
    }
}

fn text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| char::from(byte))
        .collect()
}

fn fixed<const N: usize>(bytes: &[u8]) -> Option<[u8; N]> {
    bytes.try_into().ok()
}

fn checksum(kind: ChecksumType, bytes: &[u8]) -> Option<Checksum> {
    match kind {
        ChecksumType::Crc32 => fixed(bytes).map(|digest| Checksum::Crc32(u32::from_le_bytes(digest))),
        ChecksumType::Md5 => fixed(bytes).map(Checksum::Md5),
        ChecksumType::Sha1 => fixed(bytes).map(Checksum::Sha1),
    }
}

impl Emu for GbCore {
    fn platform(&self) -> Platform {
        Platform::Gb
    }

    fn frame_counter(&self) -> u32 {
        GbCore::frame_counter(self)
    }

    fn frame_cycles(&self) -> i32 {
        GbCore::frame_cycles(self)
    }

    fn frequency(&self) -> i32 {
        GbCore::frequency(self)
    }

    fn game_info(&self) -> GameInfo {
        let info = GbCore::game_info(self);
        GameInfo {
            title: text(&info.title),
            code: text(&info.code),
        }
    }

    fn rom_size(&mut self) -> i64 {
        GbCore::rom_size(self) as i64
    }

    fn checksum(&mut self, kind: ChecksumType) -> Option<Checksum> {
        let bytes = GbCore::checksum(
            self,
            match kind {
                ChecksumType::Crc32 => gb_core::ChecksumType::Crc32,
                ChecksumType::Md5 => gb_core::ChecksumType::Md5,
                ChecksumType::Sha1 => gb_core::ChecksumType::Sha1,
            },
        );
        checksum(kind, &bytes)
    }

    fn reset(&mut self) {
        GbCore::reset(self);
    }

    fn run_frame(&mut self) {
        GbCore::run_frame(self);
    }

    fn step(&mut self) {
        GbCore::step(self);
    }

    fn save_state(&mut self) -> Vec<u8> {
        GbCore::save_state(self)
    }

    fn load_state(&mut self, data: &[u8]) -> bool {
        GbCore::load_state(self, data)
    }

    fn set_keys(&mut self, keys: u32) {
        GbCore::set_keys(self, keys);
    }

    fn add_keys(&mut self, keys: u32) {
        GbCore::add_keys(self, keys);
    }

    fn clear_keys(&mut self, keys: u32) {
        GbCore::clear_keys(self, keys);
    }

    fn get_keys(&self) -> u32 {
        GbCore::keys(self)
    }

    fn bus_read8(&mut self, address: u32) -> u32 {
        GbCore::bus_read8(self, address)
    }

    fn bus_read16(&mut self, address: u32) -> u32 {
        GbCore::bus_read16(self, address)
    }

    fn bus_read32(&mut self, address: u32) -> u32 {
        GbCore::bus_read32(self, address)
    }

    fn bus_write8(&mut self, address: u32, value: u8) {
        GbCore::bus_write8(self, address, value);
    }

    fn bus_write16(&mut self, address: u32, value: u16) {
        GbCore::bus_write16(self, address, value);
    }

    fn bus_write32(&mut self, address: u32, value: u32) {
        GbCore::bus_write32(self, address, value);
    }

    fn raw_read8(&mut self, address: u32, segment: i32) -> u32 {
        GbCore::raw_read8(self, address, segment)
    }

    fn raw_read16(&mut self, address: u32, segment: i32) -> u32 {
        GbCore::raw_read16(self, address, segment)
    }

    fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        GbCore::raw_read32(self, address, segment)
    }

    fn raw_write8(&mut self, address: u32, segment: i32, value: u8) {
        GbCore::raw_write8(self, address, segment, value);
    }

    fn raw_write16(&mut self, address: u32, segment: i32, value: u16) {
        GbCore::raw_write16(self, address, segment, value);
    }

    fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        GbCore::raw_write32(self, address, segment, value);
    }

    fn read_register(&mut self, name: &str) -> Option<i32> {
        GbCore::read_register(self, name)
    }

    fn write_register(&mut self, name: &str, value: i32) -> bool {
        GbCore::write_register(self, name, value)
    }

    fn memory_blocks(&mut self) -> Vec<MemoryBlock> {
        GbCore::list_memory_blocks(self)
            .iter()
            .map(|block| MemoryBlock {
                id: block.id as usize,
                internal_name: block.internal_name.to_owned(),
                short_name: block.short_name.to_owned(),
                long_name: block.long_name.to_owned(),
                start: block.start,
                end: block.end,
                size: block.size as u32,
                flags: MemoryBlockFlags(block.flags.0),
                max_segment: block.max_segment,
                segment_start: block.segment_start,
            })
            .collect()
    }

    fn current_cycle(&self) -> u64 {
        self.system().map_or(0, |system| system.global_cycles)
    }
}

impl Emu for GbaCore {
    fn platform(&self) -> Platform {
        Platform::Gba
    }

    fn frame_counter(&self) -> u32 {
        GbaCore::frame_counter(self)
    }

    fn frame_cycles(&self) -> i32 {
        GbaCore::frame_cycles(self)
    }

    fn frequency(&self) -> i32 {
        GbaCore::frequency(self)
    }

    fn game_info(&self) -> GameInfo {
        let info = GbaCore::game_info(self);
        GameInfo {
            title: text(&info.title),
            code: text(&info.code),
        }
    }

    fn rom_size(&mut self) -> i64 {
        GbaCore::rom_size(self) as i64
    }

    fn checksum(&mut self, kind: ChecksumType) -> Option<Checksum> {
        let bytes = GbaCore::checksum(
            self,
            match kind {
                ChecksumType::Crc32 => gba_core::ChecksumType::Crc32,
                ChecksumType::Md5 => gba_core::ChecksumType::Md5,
                ChecksumType::Sha1 => gba_core::ChecksumType::Sha1,
            },
        );
        checksum(kind, &bytes)
    }

    fn reset(&mut self) {
        GbaCore::reset(self);
    }

    fn run_frame(&mut self) {
        GbaCore::run_frame(self);
    }

    fn step(&mut self) {
        GbaCore::step(self);
    }

    fn save_state(&mut self) -> Vec<u8> {
        GbaCore::save_state(self)
    }

    fn load_state(&mut self, data: &[u8]) -> bool {
        GbaCore::load_state(self, data)
    }

    fn set_keys(&mut self, keys: u32) {
        GbaCore::set_keys(self, keys);
    }

    fn add_keys(&mut self, keys: u32) {
        GbaCore::add_keys(self, keys);
    }

    fn clear_keys(&mut self, keys: u32) {
        GbaCore::clear_keys(self, keys);
    }

    fn get_keys(&self) -> u32 {
        GbaCore::keys(self)
    }

    fn bus_read8(&mut self, address: u32) -> u32 {
        GbaCore::bus_read8(self, address)
    }

    fn bus_read16(&mut self, address: u32) -> u32 {
        GbaCore::bus_read16(self, address)
    }

    fn bus_read32(&mut self, address: u32) -> u32 {
        GbaCore::bus_read32(self, address)
    }

    fn bus_write8(&mut self, address: u32, value: u8) {
        GbaCore::bus_write8(self, address, value);
    }

    fn bus_write16(&mut self, address: u32, value: u16) {
        GbaCore::bus_write16(self, address, value);
    }

    fn bus_write32(&mut self, address: u32, value: u32) {
        GbaCore::bus_write32(self, address, value);
    }

    fn raw_read8(&mut self, address: u32, segment: i32) -> u32 {
        u32::from(GbaCore::raw_read8(self, address, segment))
    }

    fn raw_read16(&mut self, address: u32, segment: i32) -> u32 {
        u32::from(GbaCore::raw_read16(self, address, segment))
    }

    fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        GbaCore::raw_read32(self, address, segment)
    }

    fn raw_write8(&mut self, address: u32, segment: i32, value: u8) {
        GbaCore::raw_write8(self, address, segment, value);
    }

    fn raw_write16(&mut self, address: u32, segment: i32, value: u16) {
        GbaCore::raw_write16(self, address, segment, value);
    }

    fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        GbaCore::raw_write32(self, address, segment, value);
    }

    fn read_register(&mut self, name: &str) -> Option<i32> {
        GbaCore::read_register(self, name)
    }

    fn write_register(&mut self, name: &str, value: i32) -> bool {
        GbaCore::write_register(self, name, value)
    }

    fn memory_blocks(&mut self) -> Vec<MemoryBlock> {
        GbaCore::list_memory_blocks(self)
            .iter()
            .map(|block| MemoryBlock {
                id: usize::try_from(block.id).unwrap_or(usize::MAX),
                internal_name: block.internal_name.to_owned(),
                short_name: block.short_name.to_owned(),
                long_name: block.long_name.to_owned(),
                start: block.start,
                end: block.end,
                size: block.size as u32,
                flags: MemoryBlockFlags(block.flags.0),
                max_segment: block.max_segment,
                segment_start: block.segment_start,
            })
            .collect()
    }

    fn current_cycle(&self) -> u64 {
        self.system().map_or(0, |system| system.host().clock.global_cycles)
    }
}
