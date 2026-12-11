//! Differential tests against `src/gba/sio.c`.
//!
//! `build.rs` compiles the C original with a fake GBA whose SIO registers, timing event and IRQ
//! log are visible; the Rust side implements [`SioHost`] over the same observable state. Every
//! operation is followed by a comparison of `RCNT`/`SIOCNT`, the selected mode, every SIO I/O
//! word, the scheduled transfer, the `mTiming` next-event cache, the IRQ trace and the driver
//! callback log.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use gba_sio::{
    GBA_IRQ_SIO, JoyCommand, MAX_GBAS, Sio, SioDriver, SioHost, SioMode, SioRegister,
    transfer_cycles,
};

type DriverEvent = (u32, u32);

// Driver callback log tags; mirrored from tests/support/oracle.c.
const LOG_INIT: u32 = 1;
const LOG_DEINIT: u32 = 2;
const LOG_RESET: u32 = 3;
const LOG_SET_MODE: u32 = 4;
const LOG_HANDLES_MODE: u32 = 5;
const LOG_CONNECTED_DEVICES: u32 = 6;
const LOG_DEVICE_ID: u32 = 7;
const LOG_WRITE_SIOCNT: u32 = 8;
const LOG_WRITE_RCNT: u32 = 9;
const LOG_START: u32 = 10;
const LOG_FINISH_MULTIPLAYER: u32 = 11;
const LOG_FINISH_NORMAL8: u32 = 12;
const LOG_FINISH_NORMAL32: u32 = 13;

/// Byte addresses compared after every operation; includes `SIOCNT` and `RCNT`, which `io.c`
/// stores even though reads are routed to `struct GBASIO`.
const SIO_WORDS: [u16; 13] = [
    0x120, 0x122, 0x124, 0x126, 0x128, 0x12A, 0x134, 0x140, 0x150, 0x152, 0x154, 0x156, 0x158,
];

/// `GBA_REG(SIOCNT)` / `GBA_REG(RCNT)`.
const SIOCNT_WORD: usize = 0x128 >> 1;
const RCNT_WORD: usize = 0x134 >> 1;

/// Mirrors `struct OracleSioDriverConfig` in the oracle.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct DriverConfig {
    id: i32,
    connected: i32,
    handles_mask: u32,
    has_device_id: i32,
    has_connected: i32,
    has_init: i32,
    init_result: i32,
    has_deinit: i32,
    has_reset: i32,
    has_set_mode: i32,
    has_write_siocnt: i32,
    siocnt_and: u16,
    siocnt_or: u16,
    has_write_rcnt: i32,
    rcnt_and: u16,
    rcnt_or: u16,
    has_start: i32,
    start_result: i32,
    has_finish_multi: i32,
    multi: [u16; 4],
    has_finish8: i32,
    normal8: u8,
    has_finish32: i32,
    normal32: u32,
}

impl DriverConfig {
    /// A driver that implements every callback, with the given mode-handling mask.
    fn full(handles_mask: u32) -> Self {
        Self {
            handles_mask,
            has_device_id: 1,
            has_connected: 1,
            has_init: 1,
            init_result: 1,
            has_deinit: 1,
            has_reset: 1,
            has_set_mode: 1,
            has_write_siocnt: 1,
            siocnt_and: 0xFFFF,
            siocnt_or: 0,
            has_write_rcnt: 1,
            rcnt_and: 0xFFFF,
            rcnt_or: 0,
            has_start: 1,
            start_result: 1,
            has_finish_multi: 1,
            multi: [0; 4],
            has_finish8: 1,
            normal8: 0,
            has_finish32: 1,
            normal32: 0,
            ..Self::default()
        }
    }
}

unsafe extern "C" {
    fn oracle_sio_new() -> *mut c_void;
    fn oracle_sio_free(handle: *mut c_void);
    fn oracle_reset(handle: *mut c_void);
    fn oracle_deinit(handle: *mut c_void);
    fn oracle_driver_config(handle: *mut c_void, config: *const DriverConfig);
    fn oracle_set_driver(handle: *mut c_void, attached: i32);
    fn oracle_write_siocnt(handle: *mut c_void, value: u16);
    fn oracle_write_rcnt(handle: *mut c_void, value: u16);
    fn oracle_write_register(handle: *mut c_void, address: u32, value: u16) -> u16;
    fn oracle_joy_send(handle: *mut c_void, command: i32, data: *mut u8) -> i32;
    fn oracle_transfer_cycles(mode: i32, siocnt: u16, connected: i32) -> i32;
    fn oracle_rcnt(handle: *mut c_void) -> u16;
    fn oracle_siocnt(handle: *mut c_void) -> u16;
    fn oracle_mode(handle: *mut c_void) -> i32;
    fn oracle_io(handle: *mut c_void, address: u32) -> u16;
    fn oracle_tick(handle: *mut c_void, cycles: i32) -> i32;
    fn oracle_next_event(handle: *mut c_void) -> i32;
    fn oracle_next_event_field(handle: *mut c_void) -> i32;
    fn oracle_is_scheduled(handle: *mut c_void) -> i32;
    fn oracle_set_relative(handle: *mut c_void, relative: i32);
    fn oracle_master(handle: *mut c_void) -> u32;
    fn oracle_irq_count(handle: *mut c_void) -> usize;
    fn oracle_irq_at(handle: *mut c_void, index: usize) -> u32;
    fn oracle_irq_late_at(handle: *mut c_void, index: usize) -> u32;
    fn oracle_clear_irqs(handle: *mut c_void);
    fn oracle_driver_log_count(handle: *mut c_void) -> usize;
    fn oracle_driver_log_type_at(handle: *mut c_void, index: usize) -> u32;
    fn oracle_driver_log_value_at(handle: *mut c_void, index: usize) -> u32;
    fn oracle_clear_driver_log(handle: *mut c_void);
}

/// Fake machine: SIO I/O words, the single complete event and the IRQ trace.
///
/// The event fields mirror `struct mTiming` exactly: `event_when` is the absolute deadline,
/// `next_event` is the cached `*timing->nextEvent` that `mTimingSchedule` only ever lowers and
/// that `mTimingTick` returns when no event is due.
struct TestHost {
    io: [u16; 0x100],
    master_cycles: u32,
    relative_cycles: i32,
    event_when: Option<u32>,
    next_event: i32,
    irqs: Vec<(u8, u32)>,
}

impl TestHost {
    fn new() -> Self {
        Self {
            io: [0; 0x100],
            master_cycles: 0,
            relative_cycles: 0,
            event_when: None,
            next_event: 0,
            irqs: Vec::new(),
        }
    }

    /// Cycles until the scheduled event, or `i32::MAX` (`mTimingNextEvent`).
    fn next_event_time(&self) -> i32 {
        match self.event_when {
            Some(when) => when
                .wrapping_sub(self.master_cycles)
                .wrapping_sub(self.relative_cycles as u32) as i32,
            None => i32::MAX,
        }
    }

    fn is_scheduled(&self) -> bool {
        self.event_when.is_some()
    }

    /// `mTimingTick`, including calling [`Sio::finish`] when the complete event is due.
    fn tick(&mut self, sio: &mut Sio, cycles: i32) -> i32 {
        self.master_cycles = self.master_cycles.wrapping_add(cycles as u32);
        while let Some(when) = self.event_when {
            let delta = when.wrapping_sub(self.master_cycles) as i32;
            if delta > 0 {
                return delta;
            }
            self.event_when = None;
            let cycles_late = self.master_cycles.wrapping_sub(when);
            sio.finish(self, cycles_late);
        }
        self.next_event
    }
}

impl SioHost for TestHost {
    fn read_register(&self, register: SioRegister) -> u16 {
        self.io[register.index()]
    }

    fn write_register(&mut self, register: SioRegister, value: u16) {
        self.io[register.index()] = value;
    }

    fn schedule_transfer(&mut self, cycles: i32) {
        let next = cycles.wrapping_add(self.relative_cycles);
        self.event_when = Some((next as u32).wrapping_add(self.master_cycles));
        if next < self.next_event {
            self.next_event = next;
        }
    }

    fn deschedule_transfer(&mut self) {
        self.event_when = None;
    }

    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        self.irqs.push((irq, cycles_late));
    }
}

/// Fake driver that mirrors the C oracle's function pointers and callback log.
struct FakeDriver {
    config: Rc<RefCell<DriverConfig>>,
    log: Rc<RefCell<Vec<DriverEvent>>>,
}

impl FakeDriver {
    fn log(&self, kind: u32, value: u32) {
        self.log.borrow_mut().push((kind, value));
    }
}

impl SioDriver for FakeDriver {
    fn init(&mut self) -> bool {
        let config = *self.config.borrow();
        if config.has_init == 0 {
            return true;
        }
        self.log(LOG_INIT, 0);
        config.init_result != 0
    }

    fn deinit(&mut self) {
        if self.config.borrow().has_deinit != 0 {
            self.log(LOG_DEINIT, 0);
        }
    }

    fn reset(&mut self) {
        if self.config.borrow().has_reset != 0 {
            self.log(LOG_RESET, 0);
        }
    }

    fn set_mode(&mut self, mode: SioMode) {
        if self.config.borrow().has_set_mode != 0 {
            self.log(LOG_SET_MODE, u32::from(mode.bits()));
        }
    }

    fn handles_mode(&mut self, mode: SioMode) -> bool {
        let config = *self.config.borrow();
        self.log(LOG_HANDLES_MODE, u32::from(mode.bits()));
        (config.handles_mask >> u32::from(mode.bits())) & 1 != 0
    }

    fn connected_devices(&mut self) -> i32 {
        let config = *self.config.borrow();
        if config.has_connected == 0 {
            return 0;
        }
        self.log(LOG_CONNECTED_DEVICES, 0);
        config.connected
    }

    fn device_id(&mut self) -> Option<i32> {
        let config = *self.config.borrow();
        if config.has_device_id == 0 {
            return None;
        }
        self.log(LOG_DEVICE_ID, 0);
        Some(config.id)
    }

    fn write_siocnt(&mut self, value: u16) -> Option<u16> {
        let config = *self.config.borrow();
        if config.has_write_siocnt == 0 {
            return None;
        }
        self.log(LOG_WRITE_SIOCNT, u32::from(value));
        Some((value & config.siocnt_and) | config.siocnt_or)
    }

    fn write_rcnt(&mut self, value: u16) -> Option<u16> {
        let config = *self.config.borrow();
        if config.has_write_rcnt == 0 {
            return None;
        }
        self.log(LOG_WRITE_RCNT, u32::from(value));
        Some((value & config.rcnt_and) | config.rcnt_or)
    }

    fn start(&mut self) -> Option<bool> {
        let config = *self.config.borrow();
        if config.has_start == 0 {
            return None;
        }
        self.log(LOG_START, 0);
        Some(config.start_result != 0)
    }

    fn finish_multiplayer(&mut self) -> Option<[u16; 4]> {
        let config = *self.config.borrow();
        if config.has_finish_multi == 0 {
            return None;
        }
        self.log(LOG_FINISH_MULTIPLAYER, 0);
        Some(config.multi)
    }

    fn finish_normal8(&mut self) -> Option<u8> {
        let config = *self.config.borrow();
        if config.has_finish8 == 0 {
            return None;
        }
        self.log(LOG_FINISH_NORMAL8, 0);
        Some(config.normal8)
    }

    fn finish_normal32(&mut self) -> Option<u32> {
        let config = *self.config.borrow();
        if config.has_finish32 == 0 {
            return None;
        }
        self.log(LOG_FINISH_NORMAL32, 0);
        Some(config.normal32)
    }
}

struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    fn new() -> Self {
        let handle = unsafe { oracle_sio_new() };
        assert!(!handle.is_null(), "oracle allocation failed");
        Self { handle }
    }

    fn reset(&self) {
        unsafe { oracle_reset(self.handle) };
    }

    fn deinit(&self) {
        unsafe { oracle_deinit(self.handle) };
    }

    fn configure(&self, config: &DriverConfig) {
        unsafe { oracle_driver_config(self.handle, config) };
    }

    fn set_driver(&self, attached: bool) {
        unsafe { oracle_set_driver(self.handle, i32::from(attached)) };
    }

    fn write_siocnt(&self, value: u16) {
        unsafe { oracle_write_siocnt(self.handle, value) };
    }

    fn write_rcnt(&self, value: u16) {
        unsafe { oracle_write_rcnt(self.handle, value) };
    }

    fn write_register(&self, register: SioRegister, value: u16) -> u16 {
        unsafe { oracle_write_register(self.handle, u32::from(register.address()), value) }
    }

    fn joy_send(&self, command: JoyCommand, data: &mut [u8]) -> i32 {
        unsafe { oracle_joy_send(self.handle, i32::from(command.bits()), data.as_mut_ptr()) }
    }

    fn rcnt(&self) -> u16 {
        unsafe { oracle_rcnt(self.handle) }
    }

    fn siocnt(&self) -> u16 {
        unsafe { oracle_siocnt(self.handle) }
    }

    fn mode(&self) -> i32 {
        unsafe { oracle_mode(self.handle) }
    }

    fn io(&self, address: u16) -> u16 {
        unsafe { oracle_io(self.handle, u32::from(address)) }
    }

    fn tick(&self, cycles: i32) -> i32 {
        unsafe { oracle_tick(self.handle, cycles) }
    }

    fn next_event(&self) -> i32 {
        unsafe { oracle_next_event(self.handle) }
    }

    fn next_event_field(&self) -> i32 {
        unsafe { oracle_next_event_field(self.handle) }
    }

    fn is_scheduled(&self) -> bool {
        unsafe { oracle_is_scheduled(self.handle) != 0 }
    }

    fn set_relative(&self, relative: i32) {
        unsafe { oracle_set_relative(self.handle, relative) };
    }

    fn master(&self) -> u32 {
        unsafe { oracle_master(self.handle) }
    }

    fn irq_count(&self) -> usize {
        unsafe { oracle_irq_count(self.handle) }
    }

    fn irq_at(&self, index: usize) -> u32 {
        unsafe { oracle_irq_at(self.handle, index) }
    }

    fn irq_late_at(&self, index: usize) -> u32 {
        unsafe { oracle_irq_late_at(self.handle, index) }
    }

    fn clear_irqs(&self) {
        unsafe { oracle_clear_irqs(self.handle) };
    }

    fn driver_log_count(&self) -> usize {
        unsafe { oracle_driver_log_count(self.handle) }
    }

    fn driver_log_type_at(&self, index: usize) -> u32 {
        unsafe { oracle_driver_log_type_at(self.handle, index) }
    }

    fn driver_log_value_at(&self, index: usize) -> u32 {
        unsafe { oracle_driver_log_value_at(self.handle, index) }
    }

    fn clear_driver_log(&self) {
        unsafe { oracle_clear_driver_log(self.handle) };
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_sio_free(self.handle) };
    }
}

struct Fixture {
    oracle: Oracle,
    sio: Sio,
    host: TestHost,
    config: Rc<RefCell<DriverConfig>>,
    log: Rc<RefCell<Vec<DriverEvent>>>,
}

impl Fixture {
    fn new() -> Self {
        let oracle = Oracle::new();
        let mut fixture = Self {
            oracle,
            sio: Sio::new(),
            host: TestHost::new(),
            config: Rc::new(RefCell::new(DriverConfig::default())),
            log: Rc::new(RefCell::new(Vec::new())),
        };
        fixture.sync_config();
        fixture.check("new");
        fixture
    }

    fn sync_config(&self) {
        self.oracle.configure(&self.config.borrow());
    }

    /// Mutates the driver configuration and pushes it to the C oracle.
    fn configure(&mut self, update: impl FnOnce(&mut DriverConfig)) {
        update(&mut self.config.borrow_mut());
        self.sync_config();
        self.check("configure");
    }

    fn attach(&mut self) {
        self.sync_config();
        self.oracle.set_driver(true);
        self.sio.set_driver(Some(Box::new(FakeDriver {
            config: Rc::clone(&self.config),
            log: Rc::clone(&self.log),
        })));
        self.check("attach");
    }

    fn detach(&mut self) {
        self.oracle.set_driver(false);
        self.sio.set_driver(None);
        self.check("detach");
    }

    fn reset(&mut self) {
        self.sio.reset();
        self.oracle.reset();
        self.check("reset");
    }

    fn deinit(&mut self) {
        self.sio.deinit();
        self.oracle.deinit();
        self.check("deinit");
    }

    fn write_siocnt(&mut self, value: u16) {
        let masked = value & 0x7FFF;
        self.sio.write_siocnt(&mut self.host, masked);
        self.host.io[SIOCNT_WORD] = masked;
        self.oracle.write_siocnt(value);
        self.check("write_siocnt");
    }

    fn write_rcnt(&mut self, value: u16) {
        let masked = value & 0xC1FF;
        self.sio.write_rcnt(masked);
        self.host.io[RCNT_WORD] = masked;
        self.oracle.write_rcnt(value);
        self.check("write_rcnt");
    }

    fn write_register(&mut self, register: SioRegister, value: u16) {
        // io.c sets JOYSTAT_TRANS before forwarding a JOY_TRANS write.
        if matches!(register, SioRegister::JoyTransLo | SioRegister::JoyTransHi) {
            self.host.io[SioRegister::Joystat.index()] |= 0x0008;
        }
        let stored = self.sio.write_register(&self.host, register, value);
        self.host.write_register(register, stored);
        self.oracle.write_register(register, value);
        self.check("write_register");
    }

    fn joy_send(&mut self, command: JoyCommand, data: &mut [u8]) {
        let input = data.to_vec();
        let mut c_data = vec![0u8; data.len().max(8)];
        c_data[..input.len()].copy_from_slice(&input);

        let rust_count = self.sio.joy_send_command(&mut self.host, command, data);
        let c_count = self.oracle.joy_send(command, &mut c_data);
        assert_eq!(rust_count, c_count as usize, "joy command length");
        assert_eq!(
            &data[..rust_count],
            &c_data[..rust_count],
            "joy command payload"
        );
        self.check("joy_send");
    }

    fn tick(&mut self, cycles: i32) -> Vec<(u8, u32)> {
        let next = self.host.tick(&mut self.sio, cycles);
        let oracle_next = self.oracle.tick(cycles);
        assert_eq!(next, oracle_next, "tick({cycles}) return");
        self.check("tick")
    }

    fn set_relative(&mut self, relative: i32) {
        self.host.relative_cycles = relative;
        self.oracle.set_relative(relative);
        self.check("set_relative");
    }

    fn check(&mut self, context: &str) -> Vec<(u8, u32)> {
        assert_eq!(self.sio.rcnt(), self.oracle.rcnt(), "{context}: RCNT");
        assert_eq!(self.sio.siocnt(), self.oracle.siocnt(), "{context}: SIOCNT");
        assert_eq!(
            self.sio.mode().map_or(-1, |mode| i32::from(mode.bits())),
            self.oracle.mode(),
            "{context}: mode"
        );

        for address in SIO_WORDS {
            assert_eq!(
                self.host.io[usize::from(address >> 1)],
                self.oracle.io(address),
                "{context}: I/O word {address:03X}"
            );
        }

        assert_eq!(
            self.host.is_scheduled(),
            self.oracle.is_scheduled(),
            "{context}: event scheduled"
        );
        assert_eq!(
            self.host.next_event_time(),
            self.oracle.next_event(),
            "{context}: next event"
        );
        assert_eq!(
            self.host.next_event,
            self.oracle.next_event_field(),
            "{context}: next-event cache"
        );
        assert_eq!(
            self.host.master_cycles,
            self.oracle.master(),
            "{context}: master cycles"
        );

        let irq_count = self.oracle.irq_count();
        assert_eq!(self.host.irqs.len(), irq_count, "{context}: IRQ count");
        for (index, &(irq, cycles_late)) in self.host.irqs.iter().enumerate() {
            assert_eq!(
                (u32::from(irq), cycles_late),
                (self.oracle.irq_at(index), self.oracle.irq_late_at(index)),
                "{context}: IRQ {index}"
            );
        }
        self.oracle.clear_irqs();
        let irqs = std::mem::take(&mut self.host.irqs);

        let log_count = self.oracle.driver_log_count();
        let log = self.log.borrow();
        assert_eq!(log.len(), log_count, "{context}: driver callback count");
        for (index, &(kind, value)) in log.iter().enumerate() {
            assert_eq!(
                (kind, value),
                (
                    self.oracle.driver_log_type_at(index),
                    self.oracle.driver_log_value_at(index)
                ),
                "{context}: driver callback {index}"
            );
        }
        drop(log);
        self.log.borrow_mut().clear();
        self.oracle.clear_driver_log();
        irqs
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, max: u32) -> u32 {
        self.next() % max
    }
}

/// Bits in `DriverConfig::handles_mask` for the six modes.
fn mode_mask(mode: SioMode) -> u32 {
    1 << u32::from(mode.bits())
}

#[test]
fn initial_state_matches_c() {
    let mut fixture = Fixture::new();
    assert_eq!(fixture.sio.mode(), Some(SioMode::Gpio));
    assert_eq!(fixture.sio.rcnt(), 0x8000);
    assert_eq!(fixture.sio.siocnt(), 0);
    assert!(!fixture.sio.driver_attached());

    fixture.reset();
    fixture.deinit();
    fixture.write_rcnt(0x0000);
    fixture.write_siocnt(0x0002);
    fixture.tick(0);
    fixture.tick(1_000);
}

#[test]
fn mode_selection_matches_c() {
    let mut fixture = Fixture::new();
    let mut config = DriverConfig::full(0xFFFF);
    config.id = 3;
    config.connected = 2;
    fixture.configure(|current| *current = config);
    fixture.attach();

    for rcnt in [0x0000, 0x4000, 0x8000, 0xC000] {
        for siocnt in [0x0000, 0x1000, 0x2000, 0x3000, 0x1002, 0x3002] {
            fixture.write_rcnt(rcnt);
            fixture.write_siocnt(siocnt);
        }
    }

    // Detached, the mode switch still updates the mode but has no driver callbacks.
    fixture.detach();
    for rcnt in [0x0000, 0x4000, 0x8000, 0xC000] {
        fixture.write_rcnt(rcnt);
        fixture.write_rcnt(rcnt | 0x000F);
        fixture.write_siocnt(0x3000);
    }
}

#[test]
fn normal_transfer_timing_matches_c() {
    let mut fixture = Fixture::new();
    let mut config = DriverConfig::full(mode_mask(SioMode::Normal8) | mode_mask(SioMode::Normal32));
    config.connected = 1;
    config.has_finish8 = 1;
    config.normal8 = 0xA5;
    config.has_finish32 = 1;
    config.normal32 = 0x1234_5678;
    fixture.configure(|current| *current = config);
    fixture.attach();

    // Normal 8-bit, external clock: 512 cycles.
    fixture.write_rcnt(0x0000);
    assert_eq!(fixture.sio.mode(), Some(SioMode::Normal8));
    fixture.write_siocnt(0x0080 | 0x4000);
    fixture.write_siocnt(0x0000);
    assert_eq!(transfer_cycles(fixture.sio.mode().unwrap(), 0x0000, 1), 512);
    fixture.tick(511);
    let irqs = fixture.tick(1);
    assert_eq!(fixture.host.io[SioRegister::SiomltSend.index()], 0xA5);
    assert!(irqs.is_empty());

    // Internal clock: 64 cycles, IRQ on completion.
    fixture.write_siocnt(0x0002 | 0x4000);
    fixture.write_siocnt(0x0002 | 0x4080);
    assert_eq!(transfer_cycles(SioMode::Normal8, 0x4002, 1), 64);
    assert_eq!(fixture.tick(64), vec![(GBA_IRQ_SIO, 0)]);

    // Normal 32-bit, external then internal clock, with late completion.
    fixture.write_rcnt(0x0000);
    fixture.write_siocnt(0x1000);
    assert_eq!(fixture.sio.mode(), Some(SioMode::Normal32));
    fixture.write_siocnt(0x1000 | 0x4000);
    fixture.write_siocnt(0x1000 | 0x4080);
    assert_eq!(transfer_cycles(SioMode::Normal32, 0x5000, 1), 2048);
    let irqs = fixture.tick(2053);
    assert_eq!(fixture.host.io[SioRegister::Siomulti0.index()], 0x5678);
    assert_eq!(fixture.host.io[SioRegister::Siomulti1.index()], 0x1234);
    assert_eq!(irqs, vec![(GBA_IRQ_SIO, 5)]);

    fixture.write_siocnt(0x1002 | 0x4000);
    fixture.write_siocnt(0x1002 | 0x4080);
    assert_eq!(transfer_cycles(SioMode::Normal32, 0x5002, 1), 256);
    fixture.tick(256);
}

#[test]
fn normal_32_multiboot_handshake_matches_c() {
    // The first words of the multiboot transmit stream from src/gba/sio/gbp.c.
    let transmit = [
        0x0000_494E_u32,
        0xB6B1_494E,
        0xB6B1_544E,
        0xABB1_544E,
        0xABB1_4E45,
        0xB1BA_4E45,
        0xB1BA_4F44,
        0xB0BB_4F44,
        0xB0BB_8002,
        0x1000_0010,
        0x2000_0013,
        0x3000_0003,
    ];

    let mut fixture = Fixture::new();
    let mut config = DriverConfig::full(mode_mask(SioMode::Normal32));
    config.has_write_siocnt = 1;
    config.siocnt_and = 0xFFFF;
    fixture.configure(|current| *current = config);
    fixture.attach();
    fixture.write_rcnt(0x0000);

    for (index, word) in transmit.iter().enumerate() {
        let received = 0x8000_0000 | index as u32;
        fixture.configure(|current| {
            current.normal32 = received;
            current.has_finish32 = 1;
        });
        fixture.write_siocnt(0x1002);
        fixture.write_siocnt(0x1002 | 0x4000);
        fixture.write_siocnt(0x1002 | 0x4080);
        fixture.tick(256);
        assert_eq!(
            (u32::from(fixture.host.io[SioRegister::Siomulti1.index()]) << 16)
                | u32::from(fixture.host.io[SioRegister::Siomulti0.index()]),
            received,
            "received word {index}"
        );
        // Retransmit the byte pair the handshake would send next.
        fixture.write_register(SioRegister::Siomulti0, *word as u16);
        fixture.write_register(SioRegister::Siomulti1, (*word >> 16) as u16);
    }
}

#[test]
fn multiplayer_transfer_matches_c() {
    for id in [0, 1, 3] {
        for connected in 0..MAX_GBAS as i32 {
            for baud in 0..4u16 {
                let mut fixture = Fixture::new();
                let mut config = DriverConfig::full(mode_mask(SioMode::Multi));
                config.id = id;
                config.connected = connected;
                config.multi = [0x1111, 0x2222, 0x3333, 0x4444];
                fixture.configure(|current| *current = config);
                fixture.attach();
                fixture.write_rcnt(0x0000);

                let baud_bits = baud & 0x3;
                fixture.write_siocnt(0x2000 | baud_bits);
                assert_eq!(fixture.sio.mode(), Some(SioMode::Multi));
                fixture.write_siocnt(0x2000 | baud_bits | 0x4000 | 0x0080);

                if id == 0 {
                    let expected = transfer_cycles_baud(baud, connected);
                    assert_eq!(fixture.host.next_event_time(), expected);
                    let irqs = fixture.tick(expected);
                    assert_eq!(
                        [
                            fixture.host.io[SioRegister::Siomulti0.index()],
                            fixture.host.io[SioRegister::Siomulti1.index()],
                            fixture.host.io[SioRegister::Siomulti2.index()],
                            fixture.host.io[SioRegister::Siomulti3.index()],
                        ],
                        [0x1111, 0x2222, 0x3333, 0x4444]
                    );
                    assert_eq!(irqs, vec![(GBA_IRQ_SIO, 0)]);
                } else {
                    // Slaves do not start transfers; the busy bit is left alone.
                    assert!(!fixture.host.is_scheduled());
                    assert_eq!(fixture.sio.siocnt() & 0x0080, 0x0080);
                    fixture.tick(100_000);
                }
            }
        }
    }
}

/// `GBASIOCyclesPerTransfer` for a raw baud value.
fn transfer_cycles_baud(baud: u16, connected: i32) -> i32 {
    const TABLE: [[i32; MAX_GBAS]; 4] = [
        [31976, 63427, 94884, 125829],
        [8378, 16241, 24104, 31457],
        [5750, 10998, 16241, 20972],
        [3140, 5755, 8376, 10486],
    ];
    TABLE[usize::from(baud & 0x3)][connected as usize]
}

#[test]
fn joybus_commands_match_c() {
    for irq in [0, 0x0040] {
        for command in [
            JoyCommand::Reset,
            JoyCommand::Poll,
            JoyCommand::Trans,
            JoyCommand::Recv,
        ] {
            for has_driver in [false, true] {
                let mut fixture = Fixture::new();
                fixture.write_rcnt(0xC000);
                assert_eq!(fixture.sio.mode(), Some(SioMode::JoyBus));
                fixture.write_register(SioRegister::Joycnt, irq);
                fixture.write_register(SioRegister::JoyTransLo, command.bits() as u16 | 0x1200);
                fixture.write_register(SioRegister::JoyTransHi, 0x3456);
                fixture.write_register(SioRegister::Joystat, 0x0030);
                if has_driver {
                    let config = DriverConfig::full(mode_mask(SioMode::JoyBus));
                    fixture.configure(|current| *current = config);
                    fixture.attach();
                }

                let mut data = [0xDE, 0xAD, 0xBE, 0xEF, 0x12, 0x34, 0x56, 0x78];
                fixture.joy_send(command, &mut data);
                fixture.joy_send(command, &mut data);
            }
        }
    }

    // IRQ enabled through a JOYCNT write that also clears a flag.
    let mut fixture = Fixture::new();
    fixture.write_rcnt(0xC000);
    fixture.write_register(SioRegister::Joycnt, 0x0047);
    fixture.write_register(SioRegister::Joycnt, 0x0040);
    fixture.write_register(SioRegister::Joycnt, 0x0003);
    fixture.write_register(SioRegister::Joystat, 0x00F0);
    let mut data = [9, 8, 7, 6, 5, 4, 3, 2];
    fixture.joy_send(JoyCommand::Reset, &mut data);
}

#[test]
fn driver_lifecycle_matches_c() {
    let mut fixture = Fixture::new();
    let mut config = DriverConfig::full(0xFFFF);
    config.id = 2;
    config.connected = 3;
    config.siocnt_and = 0xFF00;
    config.siocnt_or = 0x0001;
    config.rcnt_and = 0x01F0;
    config.rcnt_or = 0x0005;
    fixture.configure(|current| *current = config);

    fixture.attach();
    assert!(fixture.sio.driver_attached());
    fixture.reset();
    fixture.deinit();
    fixture.write_rcnt(0x001F);
    fixture.write_siocnt(0x0080);
    fixture.detach();
    assert!(!fixture.sio.driver_attached());

    // Reattaching while attached deinitializes the previous driver first.
    fixture.attach();
    fixture.attach();
    fixture.detach();

    // Failed init deinitializes the driver but leaves it attached.
    fixture.configure(|current| {
        current.has_init = 1;
        current.init_result = 0;
        current.has_deinit = 1;
    });
    fixture.attach();
    assert!(fixture.sio.driver_attached());
    fixture.reset();
    fixture.detach();

    // Callbacks that sio.c treats as optional.
    fixture.configure(|current| {
        current.has_init = 0;
        current.has_device_id = 0;
        current.has_write_siocnt = 0;
        current.has_write_rcnt = 0;
        current.has_start = 0;
        current.has_finish_multi = 0;
        current.has_finish8 = 0;
        current.has_finish32 = 0;
        current.has_connected = 1;
    });
    fixture.attach();
    fixture.write_rcnt(0x0000);
    fixture.write_siocnt(0x0080);
    fixture.write_siocnt(0x0002 | 0x0080);
    fixture.tick(1_000);
    fixture.detach();
}

#[test]
fn driver_owns_completion_and_invalid_counts_match_c() {
    // start() returning false tells the unit that the driver completes the transfer itself, so
    // no completion event is scheduled.
    let mut fixture = Fixture::new();
    let mut config = DriverConfig::full(mode_mask(SioMode::Normal8));
    config.connected = 1;
    config.start_result = 0;
    fixture.configure(|current| *current = config);
    fixture.attach();
    fixture.write_rcnt(0x0000);
    fixture.write_siocnt(0x0080);
    assert!(!fixture.host.is_scheduled());
    fixture.tick(1_000);

    // An invalid device count makes GBASIOTransferCycles return zero, scheduling an immediate
    // completion.
    fixture.configure(|current| {
        current.start_result = 1;
        current.connected = MAX_GBAS as i32;
    });
    fixture.write_siocnt(0x0000);
    fixture.write_siocnt(0x0080);
    assert!(fixture.host.is_scheduled());
    assert_eq!(fixture.host.next_event_time(), 0);
    fixture.tick(0);
    assert_eq!(fixture.sio.siocnt() & 0x0080, 0);
}

#[test]
fn transfer_cycles_match_c() {
    for mode in [
        SioMode::Normal8,
        SioMode::Normal32,
        SioMode::Multi,
        SioMode::Uart,
        SioMode::Gpio,
        SioMode::JoyBus,
    ] {
        for connected in -1..=(MAX_GBAS as i32 + 1) {
            for siocnt in [0x0000, 0x0001, 0x0002, 0x0003, 0x4000, 0x4002] {
                assert_eq!(
                    transfer_cycles(mode, siocnt, connected),
                    unsafe { oracle_transfer_cycles(i32::from(mode.bits()), siocnt, connected) },
                    "mode {mode:?} siocnt {siocnt:04X} connected {connected}"
                );
            }
        }
    }
}

#[test]
fn random_operations_match_c() {
    const ROUTED: [SioRegister; 9] = [
        SioRegister::Siomulti0,
        SioRegister::Siomulti1,
        SioRegister::SiomltSend,
        SioRegister::Joycnt,
        SioRegister::Joystat,
        SioRegister::JoyTransLo,
        SioRegister::JoyTransHi,
        SioRegister::JoyRecvLo,
        SioRegister::JoyRecvHi,
    ];
    const COMMANDS: [JoyCommand; 4] = [
        JoyCommand::Reset,
        JoyCommand::Poll,
        JoyCommand::Trans,
        JoyCommand::Recv,
    ];
    const MODES: [SioMode; 6] = [
        SioMode::Normal8,
        SioMode::Normal32,
        SioMode::Multi,
        SioMode::Uart,
        SioMode::Gpio,
        SioMode::JoyBus,
    ];

    for seed in [
        0x1234_5678_9ABC_DEF0,
        0x0FED_CBA9_8765_4321,
        0xDEAD_BEEF_CAFE_F00D,
        0x00C0_FFEE_1234_5678,
    ] {
        let mut rng = Rng(seed);
        let mut fixture = Fixture::new();
        for step in 0..12_000 {
            match rng.range(13) {
                0 => fixture.write_siocnt(rng.next() as u16),
                1 => fixture.write_rcnt(rng.next() as u16),
                2 => {
                    let register = ROUTED[rng.range(ROUTED.len() as u32) as usize];
                    fixture.write_register(register, rng.next() as u16);
                }
                3 => {
                    fixture.tick((rng.next() % 40_000) as i32);
                }
                4 => {
                    fixture.tick(1);
                }
                5 => {
                    let mask = if rng.range(3) == 0 {
                        0xFFFF
                    } else {
                        mode_mask(MODES[rng.range(MODES.len() as u32) as usize])
                    };
                    fixture.configure(|current| {
                        current.handles_mask = mask;
                        current.id = (rng.next() % 5) as i32 - 1;
                        current.connected = (rng.next() % 5) as i32;
                        current.has_device_id = i32::from(rng.range(2) == 0);
                        // Always keep connectedDevices present: sio.c calls it without a null check
                        // when a driver handles the mode.
                        current.has_connected = 1;
                        current.has_init = i32::from(rng.range(2) == 0);
                        current.init_result = i32::from(rng.range(2) == 0);
                        // A failed init calls deinit unconditionally.
                        current.has_deinit = 1;
                        current.has_reset = i32::from(rng.range(2) == 0);
                        current.has_set_mode = i32::from(rng.range(2) == 0);
                        current.has_write_siocnt = i32::from(rng.range(2) == 0);
                        current.siocnt_and = rng.next() as u16;
                        current.siocnt_or = rng.next() as u16;
                        current.has_write_rcnt = i32::from(rng.range(2) == 0);
                        current.rcnt_and = rng.next() as u16;
                        current.rcnt_or = rng.next() as u16;
                        current.has_start = i32::from(rng.range(2) == 0);
                        current.start_result = i32::from(rng.range(2) == 0);
                        current.has_finish_multi = i32::from(rng.range(2) == 0);
                        current.multi = [
                            rng.next() as u16,
                            rng.next() as u16,
                            rng.next() as u16,
                            rng.next() as u16,
                        ];
                        current.has_finish8 = i32::from(rng.range(2) == 0);
                        current.normal8 = rng.next() as u8;
                        current.has_finish32 = i32::from(rng.range(2) == 0);
                        current.normal32 = rng.next();
                    });
                }
                6 => {
                    if !fixture.sio.driver_attached() {
                        fixture.attach();
                    } else {
                        fixture.detach();
                    }
                }
                7 => {
                    let command = COMMANDS[rng.range(COMMANDS.len() as u32) as usize];
                    let mut data = [0u8; 8];
                    for byte in &mut data {
                        *byte = rng.next() as u8;
                    }
                    fixture.joy_send(command, &mut data);
                }
                8 => fixture.reset(),
                9 => fixture.set_relative((rng.next() % 2000) as i32 - 1000),
                10 => fixture.deinit(),
                11 => fixture.write_rcnt(0x8000),
                _ => fixture.write_siocnt(0x0080),
            }
            if step % 997 == 0 {
                fixture.attach();
            }
        }
    }
}
