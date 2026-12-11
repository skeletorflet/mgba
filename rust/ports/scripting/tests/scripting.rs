//! Behavioural tests: real Lua chunks driving a mock `ScriptCore`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use scripting::bridge::LuaEngine;
use scripting::core::{Breakpoint, CoreEventHandler, Watchpoint};
use scripting::{
    Checksum, ChecksumType, CoreEvent, DebuggerEntryInfo, GameInfo, LogLevel, MemoryBlock,
    MemoryBlockFlags, MemoryLogger, Platform, SavestateFlags, ScriptBridge, ScriptContext,
    ScriptCore, ScriptEngine, WatchpointType,
};

#[derive(Default)]
struct MockState {
    memory: Vec<u8>,
    frame: u32,
    keys: u32,
    registers: HashMap<String, i32>,
    blocks: Vec<MemoryBlock>,
    raw_accesses: Vec<(u32, i32)>,
    raw_writes: Vec<(u32, i32, u32)>,
    saved_flags: u32,
    loaded_flags: u32,
    loaded: Option<Vec<u8>>,
    files: HashMap<String, Vec<u8>>,
    slots: HashMap<i32, Vec<u8>>,
    screenshots: Vec<Option<String>>,
    breakpoints: HashMap<i64, Breakpoint>,
    watchpoints: HashMap<i64, Watchpoint>,
    next_id: i64,
    resets: u32,
    steps: u32,
    loaded_files: Vec<String>,
    autoloads: u32,
    save_loads: Vec<(String, bool)>,
}

struct MockCore {
    state: RefCell<MockState>,
    handler: RefCell<Option<CoreEventHandler>>,
    pixels: Vec<u8>,
    video_size: (u32, u32),
}

impl MockCore {
    fn new() -> Self {
        Self {
            state: RefCell::new(MockState {
                memory: (0..=255u8).collect(),
                blocks: vec![
                    MemoryBlock {
                        id: usize::MAX,
                        internal_name: "mem".to_owned(),
                        short_name: "All".to_owned(),
                        long_name: "All".to_owned(),
                        start: 0,
                        end: 0x1000,
                        size: 0x1000,
                        flags: MemoryBlockFlags::VIRTUAL,
                        ..MemoryBlock::default()
                    },
                    MemoryBlock {
                        id: 1,
                        internal_name: "wram".to_owned(),
                        short_name: "EWRAM".to_owned(),
                        long_name: "Working RAM".to_owned(),
                        start: 0x0200_0000,
                        end: 0x0204_0000,
                        size: 0x0004_0000,
                        flags: MemoryBlockFlags(0x12),
                        ..MemoryBlock::default()
                    },
                    MemoryBlock {
                        id: 2,
                        internal_name: "banked".to_owned(),
                        short_name: "Banked".to_owned(),
                        long_name: "Banked memory".to_owned(),
                        start: 0x1000,
                        end: 0x3000,
                        size: 0x4000,
                        flags: MemoryBlockFlags(0x12),
                        segment_start: 0x1800,
                        ..MemoryBlock::default()
                    },
                ],
                next_id: 1,
                ..MockState::default()
            }),
            handler: RefCell::new(None),
            pixels: Vec::new(),
            video_size: (0, 0),
        }
    }

    fn with_pixels(mut self, width: u32, height: u32, pixels: Vec<u8>) -> Self {
        self.video_size = (width, height);
        self.pixels = pixels;
        self
    }

    fn emit(&self, event: CoreEvent) {
        let handler = self.handler.borrow().clone();
        if let Some(handler) = handler {
            handler(event);
        }
    }

    fn watchpoints(&self) -> HashMap<i64, Watchpoint> {
        self.state.borrow().watchpoints.clone()
    }

    fn breakpoints(&self) -> HashMap<i64, Breakpoint> {
        self.state.borrow().breakpoints.clone()
    }
}

impl ScriptCore for MockCore {
    fn platform(&self) -> Platform {
        Platform::Gba
    }
    fn frame_counter(&self) -> u32 {
        self.state.borrow().frame
    }
    fn frame_cycles(&self) -> i32 {
        280_896
    }
    fn frequency(&self) -> i32 {
        16_777_216
    }
    fn game_info(&self) -> GameInfo {
        GameInfo {
            title: "TESTGAME".to_owned(),
            code: "AGBE".to_owned(),
        }
    }
    fn rom_size(&self) -> i64 {
        0x800_000
    }
    fn checksum(&self, kind: ChecksumType) -> Option<Checksum> {
        match kind {
            ChecksumType::Crc32 => Some(Checksum::Crc32(0x1234_5678)),
            ChecksumType::Md5 => Some(Checksum::Md5([0x11; 16])),
            ChecksumType::Sha1 => Some(Checksum::Sha1([0x22; 20])),
        }
    }

    fn load_file(&self, path: &str) -> bool {
        self.state.borrow_mut().loaded_files.push(path.to_owned());
        true
    }
    fn autoload_save(&self) -> bool {
        self.state.borrow_mut().autoloads += 1;
        true
    }
    fn load_save_file(&self, path: &str, temporary: bool) -> bool {
        self.state
            .borrow_mut()
            .save_loads
            .push((path.to_owned(), temporary));
        true
    }

    fn reset(&self) {
        self.state.borrow_mut().resets += 1;
    }
    fn run_frame(&self) {
        self.state.borrow_mut().frame += 1;
        self.emit(CoreEvent::Frame);
    }
    fn step(&self) {
        let mut state = self.state.borrow_mut();
        state.steps += 1;
        state.frame += 1;
    }

    fn set_keys(&self, keys: u32) {
        self.state.borrow_mut().keys = keys;
    }
    fn add_keys(&self, keys: u32) {
        self.state.borrow_mut().keys |= keys;
    }
    fn clear_keys(&self, keys: u32) {
        self.state.borrow_mut().keys &= !keys;
    }
    fn get_keys(&self) -> u32 {
        self.state.borrow().keys
    }

    fn bus_read8(&self, address: u32) -> u32 {
        let state = self.state.borrow();
        u32::from(state.memory[address as usize % state.memory.len()])
    }
    fn bus_read16(&self, address: u32) -> u32 {
        let state = self.state.borrow();
        let low = u32::from(state.memory[address as usize % state.memory.len()]);
        let high = u32::from(state.memory[(address as usize + 1) % state.memory.len()]);
        low | high << 8
    }
    fn bus_read32(&self, address: u32) -> u32 {
        (0..4).fold(0, |value, index| {
            value | self.bus_read8(address.wrapping_add(index)) << (index * 8)
        })
    }
    fn bus_write8(&self, address: u32, value: u8) {
        let mut state = self.state.borrow_mut();
        let length = state.memory.len();
        state.memory[address as usize % length] = value;
    }
    fn bus_write16(&self, address: u32, value: u16) {
        self.bus_write8(address, value as u8);
        self.bus_write8(address.wrapping_add(1), (value >> 8) as u8);
    }
    fn bus_write32(&self, address: u32, value: u32) {
        for index in 0..4 {
            self.bus_write8(address.wrapping_add(index), (value >> (index * 8)) as u8);
        }
    }

    fn read_register(&self, name: &str) -> Option<i32> {
        self.state.borrow().registers.get(name).copied()
    }
    fn write_register(&self, name: &str, value: i32) -> bool {
        self.state
            .borrow_mut()
            .registers
            .insert(name.to_owned(), value);
        true
    }

    fn save_state(&self, flags: SavestateFlags) -> Option<Vec<u8>> {
        self.state.borrow_mut().saved_flags = flags.0;
        Some(vec![0x01, flags.0 as u8])
    }
    fn load_state(&self, data: &[u8], flags: SavestateFlags) -> bool {
        let mut state = self.state.borrow_mut();
        state.loaded_flags = flags.0;
        state.loaded = Some(data.to_vec());
        data.first() == Some(&0x01)
    }
    fn save_state_slot(&self, slot: i32, _flags: SavestateFlags) -> bool {
        self.state
            .borrow_mut()
            .slots
            .insert(slot, vec![0x01, slot as u8]);
        true
    }
    fn load_state_slot(&self, slot: i32, _flags: SavestateFlags) -> bool {
        self.state.borrow().slots.contains_key(&slot)
    }
    fn save_state_file(&self, path: &str, _flags: SavestateFlags) -> bool {
        self.state
            .borrow_mut()
            .files
            .insert(path.to_owned(), vec![0x01]);
        true
    }
    fn load_state_file(&self, path: &str, _flags: SavestateFlags) -> bool {
        self.state.borrow().files.contains_key(path)
    }

    fn take_screenshot(&self, path: Option<&str>) {
        self.state
            .borrow_mut()
            .screenshots
            .push(path.map(ToOwned::to_owned));
    }

    fn video_size(&self) -> (u32, u32) {
        self.video_size
    }
    fn pixels(&self) -> Option<&[u8]> {
        (!self.pixels.is_empty()).then_some(self.pixels.as_slice())
    }

    fn list_memory_blocks(&self) -> Vec<MemoryBlock> {
        self.state.borrow().blocks.clone()
    }
    fn raw_read8(&self, address: u32, segment: i32) -> u32 {
        self.state
            .borrow_mut()
            .raw_accesses
            .push((address, segment));
        address
    }
    fn raw_read16(&self, address: u32, segment: i32) -> u32 {
        self.state
            .borrow_mut()
            .raw_accesses
            .push((address, segment));
        address
    }
    fn raw_read32(&self, address: u32, segment: i32) -> u32 {
        self.state
            .borrow_mut()
            .raw_accesses
            .push((address, segment));
        address
    }
    fn raw_write8(&self, address: u32, segment: i32, value: u8) {
        self.state
            .borrow_mut()
            .raw_writes
            .push((address, segment, u32::from(value)));
    }
    fn raw_write16(&self, address: u32, segment: i32, value: u16) {
        self.state
            .borrow_mut()
            .raw_writes
            .push((address, segment, u32::from(value)));
    }
    fn raw_write32(&self, address: u32, segment: i32, value: u32) {
        self.state
            .borrow_mut()
            .raw_writes
            .push((address, segment, value));
    }

    fn current_cycle(&self) -> u64 {
        0x1234_5678
    }
    fn set_breakpoint(&self, breakpoint: Breakpoint) -> Option<i64> {
        let mut state = self.state.borrow_mut();
        let id = state.next_id;
        state.next_id += 1;
        state.breakpoints.insert(id, breakpoint);
        Some(id)
    }
    fn set_watchpoint(&self, watchpoint: Watchpoint) -> Option<i64> {
        let mut state = self.state.borrow_mut();
        let id = state.next_id;
        state.next_id += 1;
        state.watchpoints.insert(id, watchpoint);
        Some(id)
    }
    fn clear_breakpoint(&self, id: i64) -> bool {
        let mut state = self.state.borrow_mut();
        let breakpoint = state.breakpoints.remove(&id).is_some();
        let watchpoint = state.watchpoints.remove(&id).is_some();
        breakpoint || watchpoint
    }

    fn set_core_event_handler(&self, handler: Option<CoreEventHandler>) {
        self.handler.replace(handler);
    }
}

struct Harness {
    core: Rc<MockCore>,
    context: ScriptContext,
    logger: Rc<MemoryLogger>,
}

fn harness() -> Harness {
    harness_with(MockCore::new())
}

fn harness_with(core: MockCore) -> Harness {
    let core = Rc::new(core);
    let logger = Rc::new(MemoryLogger::new());
    let context = ScriptContext::with_logger(logger.clone());
    context.attach_core(core.clone()).expect("attach mock core");
    Harness {
        core,
        context,
        logger,
    }
}

fn run(harness: &Harness, name: &str, source: &str) {
    harness
        .context
        .load_and_run(name, source.as_bytes())
        .unwrap_or_else(|error| panic!("{name}: {error}"));
}

fn global_i32(context: &ScriptContext, name: &str) -> Option<i32> {
    context.lookup_symbol(name)
}

fn global_bool(context: &ScriptContext, name: &str) -> bool {
    context
        .globals()
        .get::<bool>(name)
        .unwrap_or_else(|_| panic!("{name} is not a boolean"))
}

#[test]
fn lua_version_and_constants() {
    let harness = harness();
    run(
        &harness,
        "constants.lua",
        r#"
        assert(_VERSION == "Lua 5.4", _VERSION)
        assert(C.PLATFORM.NONE == -1)
        assert(C.PLATFORM.GBA == 0)
        assert(C.PLATFORM.GB == 1)
        assert(C.CHECKSUM.CRC32 == 0 and C.CHECKSUM.MD5 == 1 and C.CHECKSUM.SHA1 == 2)
        assert(C.SAVESTATE.SCREENSHOT == 1 and C.SAVESTATE.ALL == 31)
        assert(C.GBA_KEY.A == 0 and C.GBA_KEY.L == 9)
        assert(C.GB_KEY.A == 0 and C.GB_KEY.DOWN == 7)
        assert(C.WATCHPOINT_TYPE.WRITE == 1 and C.WATCHPOINT_TYPE.READ == 2)
        assert(C.WATCHPOINT_TYPE.RW == 3 and C.WATCHPOINT_TYPE.WRITE_CHANGE == 5)
        assert(type(console) == "table")
        assert(type(callbacks) == "table")
        assert(type(emu) == "userdata")
        assert(type(emu.memory) == "table")
        assert(script.path == "constants.lua")
        result = true
        "#,
    );
    assert!(global_bool(&harness.context, "result"));
}

#[test]
fn console_and_print_output() {
    let harness = harness();
    run(
        &harness,
        "console.lua",
        r#"
        print("hello", 1, true, nil)
        warn("careful")
        console:log("one")
        console:warn("two")
        console:error("three")
        local buffer = console:createBuffer("custom")
        assert(buffer:cols() == 80 and buffer:rows() == 24)
        buffer:setSize(10, 3)
        buffer:clear()
        buffer:print("ab\ncd")
        assert(buffer:getX() == 2 and buffer:getY() == 1)
        buffer:moveCursor(4, 2)
        assert(buffer:getX() == 4 and buffer:getY() == 2)
        buffer:advance(-3)
        assert(buffer:getX() == 1 and buffer:getY() == 2)
        buffer:setName("renamed")
        "#,
    );

    let records = harness.logger.records();
    assert!(records.contains(&scripting::LogRecord {
        level: LogLevel::Info,
        message: "hello\t1\ttrue\tnil".to_owned()
    }));
    assert!(records.contains(&scripting::LogRecord {
        level: LogLevel::Warn,
        message: "careful".to_owned()
    }));
    assert!(records.contains(&scripting::LogRecord {
        level: LogLevel::Info,
        message: "one".to_owned()
    }));
    assert!(records.contains(&scripting::LogRecord {
        level: LogLevel::Warn,
        message: "two".to_owned()
    }));
    assert!(records.contains(&scripting::LogRecord {
        level: LogLevel::Error,
        message: "three".to_owned()
    }));

    let buffers = harness.context.text_buffers();
    assert_eq!(buffers.len(), 1);
    let buffer = buffers[0].borrow();
    assert_eq!(buffer.name(), "renamed");
    assert_eq!(buffer.cols(), 10);
    assert_eq!(buffer.rows(), 3);
    assert_eq!(buffer.line(0), "ab");
    assert_eq!(buffer.line(1), "cd");
}

#[test]
fn bus_memory_ranges_and_writes() {
    let harness = harness();
    run(
        &harness,
        "memory.lua",
        r#"
        assert(emu:read8(0x10) == 0x10)
        assert(emu:read16(0x10) == 0x1110)
        assert(emu:read32(0x10) == 0x13121110)
        emu:write8(0x20, 0xAB)
        assert(emu:read8(0x20) == 0xAB)
        emu:write16(0x22, 0x1234)
        assert(emu:read16(0x22) == 0x1234)
        emu:write32(0x24, 0xDEADBEEF)
        assert(emu:read32(0x24) == 0xDEADBEEF)
        local bytes = emu:readRange(0, 4)
        assert(#bytes == 4)
        assert(bytes:byte(1) == 0 and bytes:byte(4) == 3)
        "#,
    );
}

#[test]
fn memory_domains_and_segments() {
    let harness = harness();
    run(
        &harness,
        "domains.lua",
        r#"
        assert(emu.memory.mem == nil)
        local wram = emu.memory.wram
        assert(type(wram) == "userdata")
        assert(wram:base() == 0x02000000)
        assert(wram:bound() == 0x02040000)
        assert(wram:size() == 0x40000)
        assert(wram:name() == "EWRAM")
        assert(wram:read8(0x10) == 0x02000010)
        wram:write8(0x10, 0x5A)
        local banked = emu.memory.banked
        assert(banked:read8(0) == 0x1000)
        assert(banked:read8(0x1800) == 0x1800)
        assert(banked:read16(0x1800) == 0x1800)
        local range = banked:readRange(0x17FE, 4)
        assert(#range == 4)
        "#,
    );
    let state = harness.core.state.borrow();
    assert!(state.raw_writes.contains(&(0x0200_0010, 0, 0x5A)));
    assert!(state.raw_accesses.contains(&(0x1000, 0)));
    assert!(state.raw_accesses.contains(&(0x1800, 1)));
}

#[test]
fn keys_registers_and_info() {
    let harness = harness();
    run(
        &harness,
        "info.lua",
        r#"
        assert(emu:platform() == C.PLATFORM.GBA)
        assert(emu:currentFrame() == 0)
        assert(emu:frameCycles() == 280896)
        assert(emu:frequency() == 16777216)
        assert(emu:getGameTitle() == "TESTGAME")
        assert(emu:getGameCode() == "AGBE")
        assert(emu:romSize() == 0x800000)
        local crc = emu:checksum()
        assert(#crc == 4 and crc:byte(1) == 0x12 and crc:byte(4) == 0x78)
        assert(#emu:checksum(C.CHECKSUM.MD5) == 16)
        assert(#emu:checksum(C.CHECKSUM.SHA1) == 20)
        assert(emu:checksum(99) == nil)

        assert(emu:readRegister("pc") == nil)
        emu:writeRegister("pc", 0x08000000)
        assert(emu:readRegister("pc") == 0x08000000)

        emu:setKeys(1)
        assert(emu:getKeys() == 1 and emu:getKey(C.GB_KEY.A) == 1)
        emu:addKey(C.GB_KEY.B)
        assert(emu:getKey(C.GB_KEY.B) == 1)
        emu:addKeys(4)
        assert(emu:getKeys() == 7)
        emu:clearKey(C.GB_KEY.A)
        assert(emu:getKey(C.GB_KEY.A) == 0)
        emu:clearKeys(6)
        assert(emu:getKeys() == 0)
        "#,
    );
    assert_eq!(harness.core.state.borrow().registers["pc"], 0x0800_0000);
}

#[test]
fn frame_count_reports_advanced_frames() {
    let harness = harness();
    run(
        &harness,
        "frame_count.lua",
        r#"
        assert(emu:frameCount() == 0)
        assert(emu:currentFrame() == 0)
        assert(emu:cycleCount() == emu:currentCycle())
        emu:runFrame()
        emu:runFrame()
        emu:runFrame()
        assert(emu:frameCount() == 3)
        assert(emu:frameCount() == emu:currentFrame())
        assert(emu:cycleCount() == emu:currentCycle())
        "#,
    );
    assert_eq!(harness.core.state.borrow().frame, 3);
}

#[test]
fn frame_advance_events_and_callbacks() {
    let harness = harness();
    run(
        &harness,
        "events.lua",
        r#"
        frames = 0
        resets = 0
        keysReads = 0
        one = 0
        rumbleLevel = nil
        blocksChanged = 0
        callbacks:add("frame", function() frames = frames + 1 end)
        callbacks:add("reset", function() resets = resets + 1 end)
        callbacks:add("keysRead", function() keysReads = keysReads + 1 end)
        callbacks:add("rumble", function(level) rumbleLevel = level end)
        callbacks:add("memoryBlocksChanged", function()
            blocksChanged = blocksChanged + 1
            sawNew = emu.memory.extra ~= nil
        end)
        local id = callbacks:oneshot("frame", function() one = one + 1 end)
        assert(type(id) == "number" and id > 0)
        emu:runFrame()
        assert(frames == 1 and one == 1)
        assert(emu:currentFrame() == 1)
        assert(emu:currentCycle() == 0x12345678)
        emu:step()
        assert(emu:currentFrame() == 2)
        emu:reset()
        assert(resets == 1)
        "#,
    );
    assert_eq!(harness.core.state.borrow().frame, 2);
    assert_eq!(harness.core.state.borrow().steps, 1);
    assert_eq!(harness.core.state.borrow().resets, 1);
    assert_eq!(global_i32(&harness.context, "frames"), Some(1));
    assert_eq!(global_i32(&harness.context, "one"), Some(1));

    harness.core.emit(CoreEvent::Frame);
    assert_eq!(global_i32(&harness.context, "frames"), Some(2));
    assert_eq!(global_i32(&harness.context, "one"), Some(1));

    harness.core.emit(CoreEvent::KeysRead);
    assert_eq!(global_i32(&harness.context, "keysReads"), Some(1));

    harness.core.emit(CoreEvent::Rumble(0.5));
    let level: f64 = harness
        .context
        .globals()
        .get("rumbleLevel")
        .expect("rumble level");
    assert!((level - 0.5).abs() < f64::EPSILON);

    harness.core.state.borrow_mut().blocks.push(MemoryBlock {
        id: 3,
        internal_name: "extra".to_owned(),
        short_name: "Extra".to_owned(),
        long_name: "Extra".to_owned(),
        start: 0x4000,
        end: 0x5000,
        size: 0x1000,
        flags: MemoryBlockFlags(0x12),
        ..MemoryBlock::default()
    });
    harness.core.emit(CoreEvent::MemoryBlocksChanged);
    assert_eq!(global_i32(&harness.context, "blocksChanged"), Some(1));
    assert!(global_bool(&harness.context, "sawNew"));
    assert!(
        harness
            .context
            .memory_blocks()
            .iter()
            .any(|block| block.internal_name == "extra")
    );

    for event in [
        CoreEvent::Crashed,
        CoreEvent::Sleep,
        CoreEvent::Stop,
        CoreEvent::SavedataUpdated,
        CoreEvent::Alarm,
    ] {
        harness.core.emit(event);
    }
}

#[test]
fn savestates_screenshots_and_files() {
    let harness = harness();
    run(
        &harness,
        "state.lua",
        r#"
        local buffer = emu:saveStateBuffer()
        assert(#buffer == 2 and buffer:byte(1) == 1 and buffer:byte(2) == 31)
        assert(emu:loadStateBuffer(buffer))
        assert(emu:saveStateSlot(2))
        assert(emu:loadStateSlot(2))
        assert(emu:saveStateFile("state.ss0"))
        assert(emu:loadStateFile("state.ss0"))
        assert(not emu:loadStateFile("missing.ss0"))
        emu:screenshot()
        emu:screenshot("shot.png")
        assert(emu:screenshotToImage() == nil)
        "#,
    );
    let state = harness.core.state.borrow();
    assert_eq!(state.saved_flags, 31);
    assert_eq!(state.loaded_flags, 29);
    assert_eq!(state.loaded.as_deref(), Some(&[1, 31][..]));
    assert!(state.files.contains_key("state.ss0"));
    assert!(state.slots.contains_key(&2));
    assert_eq!(state.screenshots, vec![None, Some("shot.png".to_owned())]);
}

#[test]
fn screenshot_to_image() {
    let harness = harness_with(MockCore::new().with_pixels(2, 2, vec![1, 2, 3, 4, 5, 6, 7, 8]));
    run(
        &harness,
        "image.lua",
        r#"
        local image = emu:screenshotToImage()
        assert(image.width == 2 and image.height == 2)
        assert(image.stride == 4)
        assert(image.format == 0)
        assert(#image.pixels == 8)
        assert(image.pixels:byte(1) == 1 and image.pixels:byte(8) == 8)
        "#,
    );
}

#[test]
fn watchpoints_and_breakpoints() {
    let harness = harness();
    run(
        &harness,
        "watch.lua",
        r#"
        hits = 0
        wpAddress = nil
        wpOld = nil
        wpNew = nil
        wpAccess = nil
        wpSegment = nil
        wpWidth = nil
        cbid = emu:setWatchpoint(function(info)
            hits = hits + 1
            wpAddress = info.address
            wpOld = info.oldValue
            wpNew = info.newValue
            wpAccess = info.accessType
            wpSegment = info.segment
            wpWidth = info.width
        end, 0x100, C.WATCHPOINT_TYPE.WRITE, 0)
        assert(type(cbid) == "number" and cbid >= 1)
        "#,
    );

    let watchpoints = harness.core.watchpoints();
    assert_eq!(watchpoints.len(), 1);
    let (&point_id, watchpoint) = watchpoints.iter().next().expect("watchpoint");
    assert_eq!(watchpoint.min_address, 0x100);
    assert_eq!(watchpoint.max_address, 0x101);
    assert_eq!(watchpoint.segment, 0);
    assert_eq!(watchpoint.watch_type, WatchpointType::Write);

    harness
        .context
        .watchpoint_hit(&DebuggerEntryInfo::watchpoint(
            point_id,
            0x100,
            0,
            2,
            0x11,
            0x22,
            WatchpointType::Write,
        ));
    assert_eq!(global_i32(&harness.context, "hits"), Some(1));
    assert_eq!(global_i32(&harness.context, "wpAddress"), Some(0x100));
    assert_eq!(global_i32(&harness.context, "wpOld"), Some(0x11));
    assert_eq!(global_i32(&harness.context, "wpNew"), Some(0x22));
    assert_eq!(global_i32(&harness.context, "wpAccess"), Some(1));
    assert_eq!(global_i32(&harness.context, "wpSegment"), Some(0));
    assert_eq!(global_i32(&harness.context, "wpWidth"), Some(2));

    let read_info =
        DebuggerEntryInfo::watchpoint(point_id, 0x100, 0, 1, 0x11, 0x11, WatchpointType::Read);
    harness.context.watchpoint_hit(&read_info);
    assert_eq!(global_i32(&harness.context, "hits"), Some(2));
    assert_eq!(global_i32(&harness.context, "wpAccess"), Some(2));
    // Read accesses do not include newValue.
    run(&harness, "check_read.lua", "assert(wpNew == nil)");

    harness
        .context
        .load_and_run("clear.lua", b"assert(emu:clearBreakpoint(cbid))")
        .expect("clear watchpoint");
    harness.context.watchpoint_hit(&read_info);
    assert_eq!(global_i32(&harness.context, "hits"), Some(2));
    assert!(harness.core.watchpoints().is_empty());
}

#[test]
fn breakpoints_dedupe_and_callbacks() {
    let harness = harness();
    run(
        &harness,
        "break.lua",
        r#"
        bpCount = 0
        local function cb(info) bpCount = bpCount + 1 end
        bp1 = emu:setBreakpoint(cb, 0x08000000)
        bp2 = emu:setBreakpoint(cb, 0x08000000)
        assert(bp1 ~= bp2)
        "#,
    );
    assert_eq!(harness.core.breakpoints().len(), 1);
    let breakpoints = harness.core.breakpoints();
    let (&point_id, breakpoint) = breakpoints.iter().next().expect("breakpoint");
    assert_eq!(breakpoint.address, 0x0800_0000);
    harness.context.breakpoint_hit(point_id, 0x0800_0000, -1, 4);
    assert_eq!(global_i32(&harness.context, "bpCount"), Some(2));
}

#[test]
fn watchpoint_callback_adding_another_callback() {
    let harness = harness();
    run(
        &harness,
        "reentrant.lua",
        r#"
        first = 0
        second = 0
        added = false
        function secondCb(info) second = second + 1 end
        function firstCb(info)
            first = first + 1
            if not added then
                added = true
                emu:setWatchpoint(secondCb, 0x300, C.WATCHPOINT_TYPE.WRITE, 0)
            end
        end
        emu:setWatchpoint(firstCb, 0x300, C.WATCHPOINT_TYPE.WRITE, 0)
        "#,
    );
    let point_id = *harness
        .core
        .watchpoints()
        .keys()
        .next()
        .expect("watchpoint");
    harness
        .context
        .watchpoint_hit(&DebuggerEntryInfo::watchpoint(
            point_id,
            0x300,
            0,
            1,
            0,
            1,
            WatchpointType::Write,
        ));
    assert_eq!(global_i32(&harness.context, "first"), Some(1));
    assert_eq!(global_i32(&harness.context, "second"), Some(1));
}

#[test]
fn callback_can_clear_remaining_watchpoint_callbacks() {
    let harness = harness();
    run(
        &harness,
        "clear_during.lua",
        r#"
        first = 0
        second = 0
        function secondCb(info) second = second + 1 end
        local function firstCb(info)
            first = first + 1
            emu:clearBreakpoint(cbid)
            emu:clearBreakpoint(secondCbid)
        end
        cbid = emu:setWatchpoint(firstCb, 0x600, C.WATCHPOINT_TYPE.WRITE)
        secondCbid = emu:setWatchpoint(secondCb, 0x600, C.WATCHPOINT_TYPE.WRITE)
        "#,
    );
    let point_id = *harness
        .core
        .watchpoints()
        .keys()
        .next()
        .expect("watchpoint");
    harness
        .context
        .watchpoint_hit(&DebuggerEntryInfo::watchpoint(
            point_id,
            0x600,
            0,
            1,
            0,
            1,
            WatchpointType::Write,
        ));
    assert_eq!(global_i32(&harness.context, "first"), Some(1));
    assert_eq!(global_i32(&harness.context, "second"), Some(0));
    assert!(harness.core.watchpoints().is_empty());
}

#[test]
fn range_watchpoint_and_dedupe() {
    let harness = harness();
    run(
        &harness,
        "range.lua",
        r#"
        local function cb(info) end
        a = emu:setRangeWatchpoint(cb, 0x200, 0x204, C.WATCHPOINT_TYPE.RW)
        b = emu:setRangeWatchpoint(cb, 0x200, 0x204, C.WATCHPOINT_TYPE.RW)
        assert(a ~= b)
        bad = emu:setWatchpoint(cb, 0x400, 99)
        assert(bad == -1)
        "#,
    );
    let watchpoints = harness.core.watchpoints();
    assert_eq!(watchpoints.len(), 1);
    let watchpoint = watchpoints.values().next().expect("watchpoint");
    assert_eq!(watchpoint.min_address, 0x200);
    assert_eq!(watchpoint.max_address, 0x204);
    assert_eq!(watchpoint.watch_type, WatchpointType::ReadWrite);
}

#[test]
fn syntax_and_runtime_errors_are_reported() {
    let harness = harness();
    let error = harness
        .context
        .load_source("broken.lua", b"function (")
        .unwrap_err();
    assert!(error.message().contains("broken.lua"), "{}", error);
    assert!(harness.context.last_error().is_some());
    assert!(
        harness
            .logger
            .records()
            .iter()
            .any(|record| record.level == LogLevel::Error)
    );

    harness
        .context
        .load_source("runtime.lua", b"error('boom')")
        .expect("compiles");
    let error = harness.context.run().unwrap_err();
    assert!(error.message().contains("boom"), "{}", error);
    assert!(
        harness
            .logger
            .records()
            .iter()
            .any(|record| record.message.contains("boom"))
    );

    harness
        .context
        .load_source("missing.lua", b"return emu:nope()")
        .expect("compiles");
    let error = harness.context.run().unwrap_err();
    assert!(error.message().contains("nope"), "{}", error);
}

#[test]
fn run_without_script_and_without_core() {
    let context = ScriptContext::with_logger(Rc::new(MemoryLogger::new()));
    assert!(context.run().is_err());
    assert!(context.reload().is_err());
    assert!(context.globals().get::<mlua::Value>("emu").is_ok());
    assert!(
        context
            .globals()
            .get::<mlua::Value>("emu")
            .unwrap()
            .is_nil()
    );
    let error = context
        .load_and_run("no_core.lua", b"emu:runFrame()")
        .unwrap_err();
    assert!(error.message().contains("nil"), "{}", error);
}

#[test]
fn reload_from_memory_and_file() {
    let harness = harness();
    run(&harness, "counter.lua", "version = 1");
    assert_eq!(global_i32(&harness.context, "version"), Some(1));
    harness
        .context
        .load_and_run("counter.lua", b"version = 2")
        .expect("second version");
    assert_eq!(global_i32(&harness.context, "version"), Some(2));
    harness.context.reload().expect("reload memory source");
    assert_eq!(global_i32(&harness.context, "version"), Some(2));

    let path = unique_temp_path("reload.lua");
    std::fs::write(&path, "fileVersion = 1").expect("write script");
    harness.context.load_file(&path).expect("load file");
    harness.context.run().expect("run file");
    assert_eq!(global_i32(&harness.context, "fileVersion"), Some(1));
    std::fs::write(&path, "fileVersion = 2").expect("rewrite script");
    harness.context.reload().expect("reload file");
    assert_eq!(global_i32(&harness.context, "fileVersion"), Some(2));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn stop_clears_callbacks_and_watchpoints() {
    let harness = harness();
    let path = unique_temp_path("stop.lua");
    std::fs::write(
        &path,
        r#"
        stopFrames = 0
        callbacks:add("frame", function() stopFrames = stopFrames + 1 end)
        emu:setWatchpoint(function(info) end, 0x500, C.WATCHPOINT_TYPE.WRITE)
        stopVersion = 1
        "#,
    )
    .expect("write script");
    harness.context.load_file(&path).expect("load");
    harness.context.run().expect("run");
    harness.core.emit(CoreEvent::Frame);
    assert_eq!(global_i32(&harness.context, "stopFrames"), Some(1));
    assert_eq!(harness.core.watchpoints().len(), 1);

    harness.context.stop();
    assert!(harness.context.is_stopped());
    assert!(!harness.context.is_running());
    assert!(harness.core.watchpoints().is_empty());
    harness.core.emit(CoreEvent::Frame);
    assert_eq!(global_i32(&harness.context, "stopFrames"), Some(1));
    assert!(harness.context.run().is_err());

    std::fs::write(&path, "stopVersion = 2").expect("rewrite");
    harness.context.reload().expect("reload after stop");
    assert!(!harness.context.is_stopped());
    assert_eq!(global_i32(&harness.context, "stopVersion"), Some(2));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn script_dir_and_require() {
    let dir = unique_temp_path("scriptdir");
    std::fs::create_dir_all(&dir).expect("create dir");
    let module = dir.join("module.lua");
    let main = dir.join("main.lua");
    std::fs::write(&module, "return 99").expect("write module");
    std::fs::write(
        &main,
        r#"
        assert(script.path == mainPath)
        assert(script.dir:sub(-1) == package.config:sub(1, 1))
        local pathBefore = package.path
        local value = script.require("module")
        assert(value == 99)
        assert(package.path == pathBefore)
        requiredValue = value
        "#,
    )
    .expect("write main");

    let harness = harness();
    let name = main.to_string_lossy().into_owned();
    harness
        .context
        .load_source(
            &name,
            format!(
                "local mainPath = {name:?}\n{}",
                std::fs::read_to_string(&main).unwrap()
            )
            .as_bytes(),
        )
        .expect("compile main");
    harness.context.run().expect("run main");
    assert_eq!(global_i32(&harness.context, "requiredValue"), Some(99));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bridge_and_lua_engine() {
    let logger = Rc::new(MemoryLogger::new());
    let context = ScriptContext::with_logger(logger.clone());
    let core = Rc::new(MockCore::new());
    context.attach_core(core).expect("attach");
    let mut bridge = ScriptBridge::new();
    assert!(bridge.install_engine(Box::new(LuaEngine::new(context.clone()))));
    assert_eq!(bridge.engine_names(), vec!["lua"]);
    assert!(!bridge.load_script("not-a-script.txt", b"ignored = 1"));
    assert!(bridge.load_script("bridge.lua", b"symbol = 42\nprint('bridge ran')"));
    bridge.run();
    assert_eq!(bridge.lookup_symbol("symbol"), Some(42));
    assert!(
        logger
            .records()
            .iter()
            .any(|record| record.message == "bridge ran")
    );

    let info = DebuggerEntryInfo::watchpoint(1, 0, -1, 1, 0, 0, WatchpointType::Read);
    bridge.debugger_entered(scripting::DebuggerEntryReason::Manual, &info);
    assert!(bridge.lookup_symbol("absent").is_none());
    assert!(bridge.remove_engine("lua"));
    assert!(bridge.engine_names().is_empty());
}

#[test]
fn bridge_replaces_engines_and_honours_init() {
    struct EchoEngine {
        name: &'static str,
        ext: &'static str,
        init: bool,
        deinit_calls: Rc<RefCell<u32>>,
        runs: Rc<RefCell<u32>>,
        symbols: HashMap<&'static str, i32>,
        loaded: Rc<RefCell<Vec<String>>>,
    }

    impl ScriptEngine for EchoEngine {
        fn name(&self) -> &str {
            self.name
        }
        fn init(&mut self) -> bool {
            self.init
        }
        fn deinit(&mut self) {
            *self.deinit_calls.borrow_mut() += 1;
        }
        fn is_script(&self, name: &str, _data: &[u8]) -> bool {
            name.ends_with(self.ext)
        }
        fn load_script(&mut self, name: &str, _data: &[u8]) -> bool {
            self.loaded.borrow_mut().push(name.to_owned());
            true
        }
        fn run(&mut self) {
            *self.runs.borrow_mut() += 1;
        }
        fn lookup_symbol(&self, name: &str) -> Option<i32> {
            self.symbols.get(name).copied()
        }
    }

    let deinit_calls = Rc::new(RefCell::new(0));
    let runs = Rc::new(RefCell::new(0));
    let loaded = Rc::new(RefCell::new(Vec::new()));
    let mut bridge = ScriptBridge::new();
    let engine = EchoEngine {
        name: "echo",
        ext: ".echo",
        init: true,
        deinit_calls: deinit_calls.clone(),
        runs: runs.clone(),
        symbols: HashMap::from([("answer", 42)]),
        loaded: loaded.clone(),
    };
    assert!(bridge.install_engine(Box::new(engine)));
    assert!(bridge.load_script("thing.echo", b""));
    bridge.run();
    assert_eq!(*runs.borrow(), 1);
    assert_eq!(bridge.lookup_symbol("answer"), Some(42));
    assert_eq!(loaded.borrow().as_slice(), ["thing.echo"]);

    let replacement = EchoEngine {
        name: "echo",
        ext: ".echo",
        init: true,
        deinit_calls: deinit_calls.clone(),
        runs: runs.clone(),
        symbols: HashMap::new(),
        loaded: loaded.clone(),
    };
    assert!(bridge.install_engine(Box::new(replacement)));
    assert_eq!(*deinit_calls.borrow(), 1);
    assert!(bridge.lookup_symbol("answer").is_none());

    let rejected = EchoEngine {
        name: "rejected",
        ext: ".echo",
        init: false,
        deinit_calls: deinit_calls.clone(),
        runs: runs.clone(),
        symbols: HashMap::new(),
        loaded: loaded.clone(),
    };
    assert!(!bridge.install_engine(Box::new(rejected)));
    assert!(bridge.lookup_symbol("answer").is_none());
    drop(bridge);
    assert_eq!(*deinit_calls.borrow(), 2);
}

fn unique_temp_path(name: &str) -> PathBuf {
    let pid = std::process::id();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    std::env::temp_dir().join(format!("mgba-scripting-{pid}-{stamp}-{name}"))
}

#[test]
fn core_detach_removes_emu() {
    let harness = harness();
    run(&harness, "detach.lua", "before = emu:frameCycles()");
    harness.context.detach_core();
    assert!(harness.context.core().is_none());
    assert!(
        harness
            .context
            .globals()
            .get::<mlua::Value>("emu")
            .unwrap()
            .is_nil()
    );
    let error = harness
        .context
        .load_and_run("after.lua", b"return emu:frameCycles()")
        .unwrap_err();
    assert!(error.message().contains("nil"), "{}", error);
    harness
        .context
        .attach_core(harness.core.clone())
        .expect("reattach");
    run(
        &harness,
        "reattach.lua",
        "assert(emu:frameCycles() == 280896)",
    );
}

#[test]
fn block_translation_matches_c_macro() {
    let block = MemoryBlock {
        internal_name: "banked".to_owned(),
        short_name: "Banked".to_owned(),
        start: 0x1000,
        end: 0x3000,
        size: 0x4000,
        segment_start: 0x1800,
        ..MemoryBlock::default()
    };
    assert_eq!(block.translate(0), Some((0x1000, 0)));
    assert_eq!(block.translate(0x17FF), Some((0x27FF, 0)));
    assert_eq!(block.translate(0x1800), Some((0x1800, 1)));
    assert_eq!(block.translate(0x3000), Some((0x1800, 2)));

    let plain = MemoryBlock {
        start: 0x0200_0000,
        end: 0x0204_0000,
        size: 0x0004_0000,
        ..MemoryBlock::default()
    };
    assert_eq!(plain.translate(0x10), Some((0x0200_0010, 0)));
    assert_eq!(plain.translate(0x4_0000), Some((0x0200_0000, 1)));
}

#[test]
fn checksums_are_big_endian_crc32() {
    let harness = harness();
    run(
        &harness,
        "checksum.lua",
        r#"
        local crc = emu:checksum()
        assert(#crc == 4)
        assert(crc:byte(1) == 0x12 and crc:byte(2) == 0x34)
        assert(crc:byte(3) == 0x56 and crc:byte(4) == 0x78)
        local md5 = emu:checksum(C.CHECKSUM.MD5)
        assert(#md5 == 16 and md5:byte(1) == 0x11)
        "#,
    );
}

#[test]
fn core_rom_and_save_helpers() {
    let harness = harness();
    run(
        &harness,
        "helpers.lua",
        r#"
        assert(emu:loadFile("/rom.gba"))
        assert(emu:autoloadSave())
        assert(emu:loadSaveFile("/save.sav", true))
        "#,
    );
    let state = harness.core.state.borrow();
    assert_eq!(state.loaded_files, ["/rom.gba"]);
    assert_eq!(state.autoloads, 1);
    assert_eq!(state.save_loads, [("/save.sav".to_owned(), true)]);
}

#[test]
fn callback_remove_and_oneshot_ids() {
    let harness = harness();
    run(
        &harness,
        "callbacks.lua",
        r#"
        count = 0
        local id = callbacks:add("frame", function() count = count + 1 end)
        callbacks:remove(id)
        emu:runFrame()
        assert(count == 0)
        local first = callbacks:oneshot("frame", function() count = count + 10 end)
        local second = callbacks:oneshot("frame", function() count = count + 100 end)
        assert(first ~= second)
        emu:runFrame()
        assert(count == 110)
        emu:runFrame()
        assert(count == 110)
        "#,
    );
}

#[test]
fn custom_name_and_no_path() {
    let harness = harness();
    harness
        .context
        .load_source("*custom", b"assert(script.path == nil)")
        .expect("compile");
    harness.context.run().expect("run custom");
}

#[test]
fn print_uses_lua_tostring_metamethod() {
    let harness = harness();
    run(
        &harness,
        "tostring.lua",
        r#"
        local object = setmetatable({}, {__tostring = function() return "object!" end})
        print(object)
        "#,
    );
    assert!(
        harness
            .logger
            .records()
            .iter()
            .any(|record| record.message == "object!")
    );
}

#[test]
fn stop_preserves_core_attachment() {
    let harness = harness();
    harness
        .context
        .load_source("stop.lua", b"x = 1")
        .expect("load");
    harness.context.run().expect("run");
    harness.context.stop();
    assert!(harness.context.core().is_some());
    assert!(harness.context.globals().get::<mlua::Value>("emu").is_ok());
}
