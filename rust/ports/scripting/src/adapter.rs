//! The `emu` object: a safe port of `mScriptCoreAdapter` and `mScriptMemoryDomain`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::{Rc, Weak};

use mlua::{Function, Lua, LuaString, Table, UserData, UserDataFields, UserDataMethods, Value};

use crate::context::Inner;
use crate::core::{
    Breakpoint, ChecksumType, DebuggerEntryInfo, DebuggerEntryKind, DebuggerEntryReason,
    MemoryBlock, SavestateFlags, ScriptCore, Watchpoint, WatchpointType,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct BreakpointName {
    address: u32,
    max_address: u32,
    segment: i32,
    type_: u8,
    subtype: u8,
}

struct ScriptBreakpoint {
    id: i64,
    name: BreakpointName,
    callbacks: BTreeMap<i64, Function>,
    invalidated: bool,
    in_use: bool,
}

#[derive(Default)]
struct DebuggerState {
    breakpoints: HashMap<BreakpointName, Rc<RefCell<ScriptBreakpoint>>>,
    bpid_map: HashMap<i64, Rc<RefCell<ScriptBreakpoint>>>,
    cbid_map: HashMap<i64, Rc<RefCell<ScriptBreakpoint>>>,
    next_cbid: i64,
}

/// The adapter behind the `emu` global.
pub(crate) struct Adapter {
    pub(crate) core: Rc<dyn ScriptCore>,
    inner: Weak<Inner>,
    self_ref: Weak<Adapter>,
    memory_table: Table,
    memory_blocks: RefCell<Vec<MemoryBlock>>,
    debugger: RefCell<DebuggerState>,
    reentered: Cell<bool>,
}

impl Adapter {
    pub(crate) fn new(
        core: Rc<dyn ScriptCore>,
        inner: Weak<Inner>,
        memory_table: Table,
    ) -> Rc<Self> {
        Rc::new_cyclic(|self_ref| Self {
            core,
            inner,
            self_ref: self_ref.clone(),
            memory_table,
            memory_blocks: RefCell::new(Vec::new()),
            debugger: RefCell::new(DebuggerState {
                next_cbid: 1,
                ..DebuggerState::default()
            }),
            reentered: Cell::new(false),
        })
    }

    /// The C `_rebuildMemoryMap`; skips the virtual "all memory" block.
    pub(crate) fn rebuild_memory(&self, lua: &Lua) -> mlua::Result<()> {
        let blocks = self.core.list_memory_blocks();
        self.memory_table.clear()?;
        self.memory_blocks.replace(blocks.clone());
        for block in blocks {
            if block.is_virtual() {
                continue;
            }
            let domain = MemoryDomain {
                adapter: self.weak_self(),
                block: block.clone(),
            };
            self.memory_table
                .set(block.internal_name.as_str(), lua.create_userdata(domain)?)?;
        }
        Ok(())
    }

    pub(crate) fn memory_blocks(&self) -> Vec<MemoryBlock> {
        self.memory_blocks.borrow().clone()
    }

    /// Domains keep a weak adapter so a detached context does not leak through
    /// the memory table.
    fn weak_self(&self) -> Weak<Adapter> {
        self.self_ref.clone()
    }

    fn lua(&self) -> Option<Lua> {
        self.inner.upgrade().map(|inner| inner.lua().clone())
    }

    fn trigger(&self, name: &str) {
        if let Some(inner) = self.inner.upgrade() {
            inner.trigger(name);
        }
    }

    fn report_error(&self, error: mlua::Error) {
        if let Some(inner) = self.inner.upgrade() {
            inner.report_error_message(&error.to_string());
        }
    }

    fn reenter<T>(&self, f: impl FnOnce() -> T) -> T {
        let old = self.reentered.replace(true);
        let value = f();
        self.reentered.set(old);
        value
    }

    fn ensure_breakpoint(&self, breakpoint: Breakpoint) -> Option<Rc<RefCell<ScriptBreakpoint>>> {
        if !self.core.debugger_attached() {
            return None;
        }
        let name = BreakpointName {
            address: breakpoint.address,
            max_address: 0,
            segment: breakpoint.segment,
            type_: 0,
            subtype: breakpoint.breakpoint_type as u8,
        };
        if let Some(point) = self.debugger.borrow().breakpoints.get(&name) {
            return Some(point.clone());
        }
        let id = self.core.set_breakpoint(breakpoint)?;
        self.insert_point(name, id)
    }

    fn ensure_watchpoint(&self, watchpoint: Watchpoint) -> Option<Rc<RefCell<ScriptBreakpoint>>> {
        if !self.core.debugger_attached() {
            return None;
        }
        let name = BreakpointName {
            address: watchpoint.min_address,
            max_address: watchpoint.max_address,
            segment: watchpoint.segment,
            type_: 1,
            subtype: watchpoint.watch_type as u8,
        };
        if let Some(point) = self.debugger.borrow().breakpoints.get(&name) {
            return Some(point.clone());
        }
        let id = self.core.set_watchpoint(watchpoint)?;
        self.insert_point(name, id)
    }

    fn insert_point(&self, name: BreakpointName, id: i64) -> Option<Rc<RefCell<ScriptBreakpoint>>> {
        let point = Rc::new(RefCell::new(ScriptBreakpoint {
            id,
            name: name.clone(),
            callbacks: BTreeMap::new(),
            invalidated: false,
            in_use: false,
        }));
        let mut debugger = self.debugger.borrow_mut();
        debugger.breakpoints.insert(name, point.clone());
        debugger.bpid_map.insert(id, point.clone());
        Some(point)
    }

    fn add_callback(&self, point: Rc<RefCell<ScriptBreakpoint>>, callback: Function) -> i64 {
        let cbid;
        {
            let mut debugger = self.debugger.borrow_mut();
            cbid = debugger.next_cbid;
            debugger.next_cbid += 1;
            debugger.cbid_map.insert(cbid, point.clone());
        }
        let mut point = point.borrow_mut();
        point.callbacks.insert(cbid, callback);
        point.invalidated = true;
        cbid
    }

    fn set_breakpoint(&self, callback: Function, address: u32, segment: i32) -> i64 {
        let Some(point) = self.ensure_breakpoint(Breakpoint {
            address,
            segment,
            breakpoint_type: crate::core::BreakpointType::Hardware,
        }) else {
            return -1;
        };
        self.add_callback(point, callback)
    }

    fn set_watchpoint(
        &self,
        callback: Function,
        address: u32,
        watch_type: i32,
        segment: i32,
    ) -> i64 {
        let Some(watch_type) = WatchpointType::from_i32(watch_type) else {
            return -1;
        };
        let Some(point) = self.ensure_watchpoint(Watchpoint {
            min_address: address,
            max_address: address.wrapping_add(1),
            segment,
            watch_type,
        }) else {
            return -1;
        };
        self.add_callback(point, callback)
    }

    fn set_range_watchpoint(
        &self,
        callback: Function,
        min_address: u32,
        max_address: u32,
        watch_type: i32,
        segment: i32,
    ) -> i64 {
        let Some(watch_type) = WatchpointType::from_i32(watch_type) else {
            return -1;
        };
        let Some(point) = self.ensure_watchpoint(Watchpoint {
            min_address,
            max_address,
            segment,
            watch_type,
        }) else {
            return -1;
        };
        self.add_callback(point, callback)
    }

    fn clear_breakpoint(&self, cbid: i64) -> bool {
        let Some(point) = self.debugger.borrow_mut().cbid_map.remove(&cbid) else {
            return false;
        };
        point.borrow_mut().callbacks.remove(&cbid);
        self.release_if_empty(&point);
        true
    }

    fn release_if_empty(&self, point: &Rc<RefCell<ScriptBreakpoint>>) {
        let (id, name) = {
            let point = point.borrow();
            if !point.callbacks.is_empty() {
                return;
            }
            (point.id, point.name.clone())
        };
        let registered = self
            .debugger
            .borrow()
            .breakpoints
            .get(&name)
            .is_some_and(|mapped| Rc::ptr_eq(mapped, point));
        if !registered {
            return;
        }
        self.core.clear_breakpoint(id);
        let mut debugger = self.debugger.borrow_mut();
        debugger.breakpoints.remove(&name);
        debugger.bpid_map.remove(&id);
        debugger
            .cbid_map
            .retain(|_, mapped| !Rc::ptr_eq(mapped, point));
    }

    /// Port of `_runCallbacks`: restarts iteration when a callback installs
    /// another one, skipping callbacks already invoked in this entry.
    fn run_callbacks(&self, point: &Rc<RefCell<ScriptBreakpoint>>, info: &Table) {
        point.borrow_mut().in_use = true;
        let mut visited = HashSet::new();
        loop {
            point.borrow_mut().invalidated = false;
            let snapshot: Vec<(i64, Function)> = point
                .borrow()
                .callbacks
                .iter()
                .map(|(id, callback)| (*id, callback.clone()))
                .collect();
            for (cbid, callback) in snapshot {
                if !visited.insert(cbid) {
                    continue;
                }
                if !point.borrow().callbacks.contains_key(&cbid) {
                    continue;
                }
                if let Err(error) = callback.call::<()>((info.clone(),)) {
                    self.report_error(error);
                }
                if point.borrow().invalidated {
                    break;
                }
            }
            if !point.borrow().invalidated {
                break;
            }
        }
        point.borrow_mut().in_use = false;
        self.release_if_empty(point);
    }

    fn entered(&self, reason: DebuggerEntryReason, info: &DebuggerEntryInfo) {
        if !matches!(
            reason,
            DebuggerEntryReason::Breakpoint | DebuggerEntryReason::Watchpoint
        ) {
            return;
        }
        if self.reentered.get() {
            return;
        }
        let point = self.debugger.borrow().bpid_map.get(&info.point_id).cloned();
        let Some(point) = point else {
            return;
        };
        let Some(lua) = self.lua() else {
            return;
        };
        let Ok(table) = debugger_info_table(&lua, info) else {
            return;
        };
        self.run_callbacks(&point, &table);
    }
}

fn debugger_info_table(lua: &Lua, info: &DebuggerEntryInfo) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.set("address", info.address)?;
    if info.width > 0 {
        table.set("width", info.width)?;
    }
    if info.segment >= 0 {
        table.set("segment", info.segment)?;
    }
    if let DebuggerEntryKind::Watchpoint {
        old_value,
        new_value,
        watch_type: _,
        access_type,
    } = info.kind
    {
        table.set("oldValue", old_value)?;
        if access_type != WatchpointType::Read {
            table.set("newValue", new_value)?;
        }
        table.set("accessType", access_type as i32)?;
    }
    Ok(table)
}

/// Shared ownership for `emu`, so Lua userdata can keep the adapter alive while
/// the context may detach it.
pub(crate) struct AdapterHandle(Rc<Adapter>);

impl AdapterHandle {
    pub(crate) fn new(adapter: Rc<Adapter>) -> Self {
        Self(adapter)
    }
}

impl UserData for AdapterHandle {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("memory", |_, this| Ok(this.0.memory_table.clone()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("loadFile", |_, this, path: String| {
            Ok(this.0.core.load_file(&path))
        });
        methods.add_method("autoloadSave", |_, this, ()| {
            Ok(this.0.core.autoload_save())
        });
        methods.add_method(
            "loadSaveFile",
            |_, this, (path, temporary): (String, bool)| {
                Ok(this.0.core.load_save_file(&path, temporary))
            },
        );

        methods.add_method("platform", |_, this, ()| Ok(this.0.core.platform() as i32));
        methods.add_method("currentFrame", |_, this, ()| {
            Ok(this.0.core.frame_counter())
        });
        methods.add_method("frameCount", |_, this, ()| Ok(this.0.core.frame_counter()));
        methods.add_method("frameCycles", |_, this, ()| Ok(this.0.core.frame_cycles()));
        methods.add_method("frequency", |_, this, ()| Ok(this.0.core.frequency()));
        methods.add_method("getGameTitle", |_, this, ()| {
            Ok(this.0.core.game_info().title)
        });
        methods.add_method("getGameCode", |_, this, ()| {
            Ok(this.0.core.game_info().code)
        });
        methods.add_method("romSize", |_, this, ()| Ok(this.0.core.rom_size()));
        methods.add_method("checksum", |lua, this, kind: Option<i32>| {
            let Some(kind) = ChecksumType::from_i32(kind.unwrap_or(ChecksumType::Crc32 as i32))
            else {
                return Ok(Value::Nil);
            };
            match this.0.core.checksum(kind) {
                Some(checksum) => Ok(Value::String(lua.create_string(checksum.to_bytes())?)),
                None => Ok(Value::Nil),
            }
        });

        methods.add_method("reset", |_, this, ()| {
            this.0.core.reset();
            this.0.trigger("reset");
            Ok(())
        });
        methods.add_method("runFrame", |_, this, ()| {
            this.0.core.run_frame();
            Ok(())
        });
        methods.add_method("step", |_, this, ()| {
            this.0.core.step();
            Ok(())
        });

        methods.add_method("setKeys", |_, this, keys: u32| {
            this.0.core.set_keys(keys);
            Ok(())
        });
        methods.add_method("addKeys", |_, this, keys: u32| {
            this.0.core.add_keys(keys);
            Ok(())
        });
        methods.add_method("clearKeys", |_, this, keys: u32| {
            this.0.core.clear_keys(keys);
            Ok(())
        });
        methods.add_method("addKey", |_, this, key: i32| {
            if let Some(mask) = key_mask(key) {
                this.0.core.add_keys(mask);
            }
            Ok(())
        });
        methods.add_method("clearKey", |_, this, key: i32| {
            if let Some(mask) = key_mask(key) {
                this.0.core.clear_keys(mask);
            }
            Ok(())
        });
        methods.add_method("getKey", |_, this, key: i32| {
            let keys = this.0.core.get_keys();
            Ok(u32::from(
                key_mask(key).is_some_and(|mask| keys & mask != 0),
            ))
        });
        methods.add_method("getKeys", |_, this, ()| Ok(this.0.core.get_keys()));

        methods.add_method("read8", |_, this, address: u32| {
            Ok(this.0.reenter(|| this.0.core.bus_read8(address)))
        });
        methods.add_method("read16", |_, this, address: u32| {
            Ok(this.0.reenter(|| this.0.core.bus_read16(address)))
        });
        methods.add_method("read32", |_, this, address: u32| {
            Ok(this.0.reenter(|| this.0.core.bus_read32(address)))
        });
        methods.add_method("readRange", |lua, this, (address, length): (u32, u32)| {
            let buffer = this.0.reenter(|| {
                let mut buffer = Vec::with_capacity(length as usize);
                let mut address = address;
                for _ in 0..length {
                    buffer.push(this.0.core.bus_read8(address) as u8);
                    address = address.wrapping_add(1);
                }
                buffer
            });
            lua.create_string(buffer)
        });
        methods.add_method("write8", |_, this, (address, value): (u32, u8)| {
            this.0.reenter(|| this.0.core.bus_write8(address, value));
            Ok(())
        });
        methods.add_method("write16", |_, this, (address, value): (u32, u16)| {
            this.0.reenter(|| this.0.core.bus_write16(address, value));
            Ok(())
        });
        methods.add_method("write32", |_, this, (address, value): (u32, u32)| {
            this.0.reenter(|| this.0.core.bus_write32(address, value));
            Ok(())
        });

        methods.add_method("readRegister", |_, this, name: String| {
            Ok(this.0.core.read_register(&name))
        });
        methods.add_method("writeRegister", |_, this, (name, value): (String, i32)| {
            this.0.core.write_register(&name, value);
            Ok(())
        });

        methods.add_method("saveStateBuffer", |lua, this, flags: Option<u32>| {
            let flags = SavestateFlags(flags.unwrap_or(SavestateFlags::ALL.0));
            match this.0.core.save_state(flags) {
                Some(data) => Ok(Value::String(lua.create_string(data)?)),
                None => Ok(Value::Nil),
            }
        });
        methods.add_method(
            "loadStateBuffer",
            |_, this, (buffer, flags): (LuaString, Option<u32>)| {
                let flags = SavestateFlags(flags.unwrap_or(SavestateFlags::LOAD_DEFAULT.0));
                Ok(this.0.core.load_state(&buffer.as_bytes(), flags))
            },
        );
        methods.add_method(
            "saveStateSlot",
            |_, this, (slot, flags): (i32, Option<u32>)| {
                let flags = SavestateFlags(flags.unwrap_or(SavestateFlags::ALL.0));
                Ok(this.0.core.save_state_slot(slot, flags))
            },
        );
        methods.add_method(
            "saveStateFile",
            |_, this, (path, flags): (String, Option<u32>)| {
                let flags = SavestateFlags(flags.unwrap_or(SavestateFlags::ALL.0));
                Ok(this.0.core.save_state_file(&path, flags))
            },
        );
        methods.add_method(
            "loadStateSlot",
            |_, this, (slot, flags): (i32, Option<u32>)| {
                let flags = SavestateFlags(flags.unwrap_or(SavestateFlags::LOAD_DEFAULT.0));
                Ok(this.0.core.load_state_slot(slot, flags))
            },
        );
        methods.add_method(
            "loadStateFile",
            |_, this, (path, flags): (String, Option<u32>)| {
                let flags = SavestateFlags(flags.unwrap_or(SavestateFlags::LOAD_DEFAULT.0));
                Ok(this.0.core.load_state_file(&path, flags))
            },
        );

        methods.add_method("screenshot", |_, this, filename: Option<String>| {
            this.0.core.take_screenshot(filename.as_deref());
            Ok(())
        });
        methods.add_method("screenshotToImage", |lua, this, ()| {
            let Some(pixels) = this.0.core.pixels() else {
                return Ok(Value::Nil);
            };
            let (width, height) = this.0.core.video_size();
            let stride = if height == 0 {
                0
            } else {
                pixels.len() / height as usize
            };
            let image = lua.create_table()?;
            image.set("width", width)?;
            image.set("height", height)?;
            image.set("stride", stride)?;
            image.set("format", this.0.core.pixel_format().as_i32())?;
            image.set("pixels", lua.create_string(pixels)?)?;
            Ok(Value::Table(image))
        });

        methods.add_method("currentCycle", |_, this, ()| {
            Ok(this.0.core.current_cycle())
        });
        methods.add_method("cycleCount", |_, this, ()| Ok(this.0.core.current_cycle()));
        methods.add_method(
            "setBreakpoint",
            |_, this, (callback, address, segment): (Function, u32, Option<i32>)| {
                Ok(this
                    .0
                    .set_breakpoint(callback, address, segment.unwrap_or(-1)))
            },
        );
        methods.add_method(
            "setWatchpoint",
            |_, this, (callback, address, watch_type, segment): (
                Function,
                u32,
                i32,
                Option<i32>,
            )| {
                Ok(this
                    .0
                    .set_watchpoint(callback, address, watch_type, segment.unwrap_or(-1)))
            },
        );
        methods.add_method(
            "setRangeWatchpoint",
            |_, this, (callback, min, max, watch_type, segment): (
                Function,
                u32,
                u32,
                i32,
                Option<i32>,
            )| {
                Ok(this.0.set_range_watchpoint(
                    callback,
                    min,
                    max,
                    watch_type,
                    segment.unwrap_or(-1),
                ))
            },
        );
        methods.add_method("clearBreakpoint", |_, this, cbid: i64| {
            Ok(this.0.clear_breakpoint(cbid))
        });
    }
}

fn key_mask(key: i32) -> Option<u32> {
    u32::try_from(key)
        .ok()
        .filter(|key| *key < 32)
        .map(|key| 1u32 << key)
}

/// One entry of `emu.memory`, mirroring `mScriptMemoryDomain`.
struct MemoryDomain {
    adapter: Weak<Adapter>,
    block: MemoryBlock,
}

impl MemoryDomain {
    fn core_and_address(&self, address: u32) -> Option<(Rc<dyn ScriptCore>, u32, i32)> {
        let core = self.adapter.upgrade()?.core.clone();
        let (address, segment) = self.block.translate(address)?;
        Some((core, address, segment))
    }
}

impl UserData for MemoryDomain {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("read8", |_, this, address: u32| {
            Ok(this
                .core_and_address(address)
                .map_or(0, |(core, address, segment)| {
                    core.raw_read8(address, segment)
                }))
        });
        methods.add_method("read16", |_, this, address: u32| {
            Ok(this
                .core_and_address(address)
                .map_or(0, |(core, address, segment)| {
                    core.raw_read16(address, segment)
                }))
        });
        methods.add_method("read32", |_, this, address: u32| {
            Ok(this
                .core_and_address(address)
                .map_or(0, |(core, address, segment)| {
                    core.raw_read32(address, segment)
                }))
        });
        methods.add_method("readRange", |lua, this, (address, length): (u32, u32)| {
            let mut buffer = Vec::with_capacity(length as usize);
            let mut address = address;
            for _ in 0..length {
                buffer.push(
                    this.core_and_address(address)
                        .map_or(0, |(core, address, segment)| {
                            core.raw_read8(address, segment)
                        }) as u8,
                );
                address = address.wrapping_add(1);
            }
            lua.create_string(buffer)
        });
        methods.add_method("write8", |_, this, (address, value): (u32, u8)| {
            if let Some((core, address, segment)) = this.core_and_address(address) {
                core.raw_write8(address, segment, value);
            }
            Ok(())
        });
        methods.add_method("write16", |_, this, (address, value): (u32, u16)| {
            if let Some((core, address, segment)) = this.core_and_address(address) {
                core.raw_write16(address, segment, value);
            }
            Ok(())
        });
        methods.add_method("write32", |_, this, (address, value): (u32, u32)| {
            if let Some((core, address, segment)) = this.core_and_address(address) {
                core.raw_write32(address, segment, value);
            }
            Ok(())
        });
        methods.add_method("base", |_, this, ()| Ok(this.block.start));
        methods.add_method("bound", |_, this, ()| Ok(this.block.end));
        methods.add_method("size", |_, this, ()| Ok(this.block.size));
        methods.add_method("name", |_, this, ()| Ok(this.block.short_name.clone()));
    }
}

impl Adapter {
    /// Clears every breakpoint and watchpoint, as `_mScriptCoreAdapterDeinit` does.
    pub(crate) fn clear_all_breakpoints(&self) {
        let points: Vec<Rc<RefCell<ScriptBreakpoint>>> = {
            let mut debugger = self.debugger.borrow_mut();
            let points = debugger.bpid_map.values().cloned().collect();
            debugger.breakpoints.clear();
            debugger.bpid_map.clear();
            debugger.cbid_map.clear();
            points
        };
        for point in points {
            self.core.clear_breakpoint(point.borrow().id);
        }
    }

    /// Entry point used by `ScriptContext::watchpoint_hit`.
    pub(crate) fn debugger_entered(&self, reason: DebuggerEntryReason, info: &DebuggerEntryInfo) {
        self.entered(reason, info);
    }
}
