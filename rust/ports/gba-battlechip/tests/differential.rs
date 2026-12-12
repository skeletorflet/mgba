//! Differential tests against the C original in `src/gba/extra/battlechip.c`.
//!
//! Every wrapper in `tests/support/oracle.c` drives the unmodified C device. The tests feed the
//! same `SIOMLT_SEND` command sequences, state seeds, flavors and chip IDs to both
//! implementations and compare the four reply words plus the complete device state after every
//! step.

use std::ffi::c_void;
use std::sync::Mutex;

use gba_battlechip::{
    BATTLECHIP_OK, BEAST_LINK_GATE_OK, BEAST_LINK_GATE_US_OK, BattlechipGate, Flavor,
    PROGRESS_GATE_OK,
};
use gba_sio::{Sio, SioHost, SioMode, SioRegister};

static ORACLE_LOCK: Mutex<()> = Mutex::new(());

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_free(oracle: *mut c_void);
    fn oracle_init(oracle: *mut c_void);
    fn oracle_write_siocnt(oracle: *mut c_void, value: u16) -> u16;
    fn oracle_handles_mode(oracle: *mut c_void, mode: i32) -> i32;
    fn oracle_connected_devices(oracle: *mut c_void) -> i32;
    fn oracle_write_siomlt_send(oracle: *mut c_void, value: u16);
    fn oracle_finish_multiplayer(oracle: *mut c_void, out: *mut u16);
    fn oracle_chip_id(oracle: *mut c_void) -> u16;
    fn oracle_set_chip_id(oracle: *mut c_void, chip_id: u16);
    fn oracle_flavor(oracle: *mut c_void) -> i32;
    fn oracle_set_flavor(oracle: *mut c_void, flavor: i32);
    fn oracle_state(oracle: *mut c_void) -> i32;
    fn oracle_set_state(oracle: *mut c_void, state: i32);
    fn oracle_data(oracle: *mut c_void, index: i32) -> u16;
    fn oracle_set_data(oracle: *mut c_void, index: i32, value: u16);
}

struct Oracle(*mut c_void);

impl Oracle {
    fn new() -> Self {
        // SAFETY: the oracle owns a heap `struct GBA` + gate and is only touched through the
        // matching accessors below.
        Self(unsafe { oracle_new() })
    }

    fn init(&self) {
        unsafe { oracle_init(self.0) };
    }

    fn write_siocnt(&self, value: u16) -> u16 {
        unsafe { oracle_write_siocnt(self.0, value) }
    }

    fn handles_mode(&self, mode: i32) -> bool {
        unsafe { oracle_handles_mode(self.0, mode) != 0 }
    }

    fn connected_devices(&self) -> i32 {
        unsafe { oracle_connected_devices(self.0) }
    }

    fn write_siomlt_send(&self, value: u16) {
        unsafe { oracle_write_siomlt_send(self.0, value) };
    }

    fn finish_multiplayer(&self) -> [u16; 4] {
        let mut out = [0u16; 4];
        unsafe { oracle_finish_multiplayer(self.0, out.as_mut_ptr()) };
        out
    }

    fn chip_id(&self) -> u16 {
        unsafe { oracle_chip_id(self.0) }
    }

    fn set_chip_id(&self, chip_id: u16) {
        unsafe { oracle_set_chip_id(self.0, chip_id) };
    }

    fn flavor(&self) -> i32 {
        unsafe { oracle_flavor(self.0) }
    }

    fn set_flavor(&self, flavor: i32) {
        unsafe { oracle_set_flavor(self.0, flavor) };
    }

    fn state(&self) -> i32 {
        unsafe { oracle_state(self.0) }
    }

    fn set_state(&self, state: i32) {
        unsafe { oracle_set_state(self.0, state) };
    }

    fn data(&self, index: i32) -> u16 {
        unsafe { oracle_data(self.0, index) }
    }

    fn set_data(&self, index: i32, value: u16) {
        unsafe { oracle_set_data(self.0, index, value) };
    }

    fn close(&self) {
        unsafe { oracle_free(self.0) };
    }
}

/// Runs one multiplayer finish on both devices and asserts every observable piece of state.
fn finish_both(oracle: &Oracle, gate: &mut BattlechipGate, cmd: u16) {
    oracle.write_siomlt_send(cmd);
    gate.write_siomlt_send(cmd);
    let expected = oracle.finish_multiplayer();
    assert_eq!(gate.finish_multiplayer(), expected, "reply for {cmd:04X}");
    assert_eq!(gate.state(), oracle.state(), "state after {cmd:04X}");
    assert_eq!(
        gate.data(),
        [oracle.data(0), oracle.data(1)],
        "data after {cmd:04X}"
    );
    assert_eq!(gate.chip_id(), oracle.chip_id());
}

/// Seeds both devices with the same complete state.
fn set_state(oracle: &Oracle, gate: &mut BattlechipGate, state: i32, data: [u16; 2], chip: u16) {
    oracle.set_state(state);
    gate.set_state(state);
    oracle.set_data(0, data[0]);
    oracle.set_data(1, data[1]);
    gate.set_data(data);
    oracle.set_chip_id(chip);
    gate.set_chip_id(chip);
}

#[test]
fn create_and_init_match() {
    let _lock = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut gate = BattlechipGate::create();

    assert_eq!(gate.chip_id(), oracle.chip_id());
    assert_eq!(gate.flavor().bits(), oracle.flavor());
    assert_eq!(gate.state(), oracle.state());
    assert_eq!(gate.data(), [oracle.data(0), oracle.data(1)]);

    oracle.init();
    gate.init();
    assert_eq!(gate.state(), oracle.state());
    assert_eq!(gate.data(), [oracle.data(0), oracle.data(1)]);
    assert_eq!(gate.state(), -1);
    assert_eq!(gate.data(), [0x00FE, 0xFFFE]);

    oracle.close();
}

#[test]
fn siocnt_writes_match() {
    let _lock = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let gate = BattlechipGate::create();

    for value in [
        0x0000, 0x0001, 0x0004, 0x0008, 0x000C, 0x0010, 0x000F, 0x00FF, 0x1234, 0x7FFF, 0x8000,
        0xFFFF,
    ] {
        assert_eq!(
            gate.write_siocnt(value),
            oracle.write_siocnt(value),
            "SIOCNT write {value:04X}"
        );
    }

    oracle.close();
}

#[test]
fn handled_modes_and_devices_match() {
    let _lock = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let gate = BattlechipGate::create();

    for (mode, bits) in [
        (SioMode::Normal8, 0),
        (SioMode::Normal32, 1),
        (SioMode::Multi, 2),
        (SioMode::Uart, 3),
        (SioMode::Gpio, 8),
        (SioMode::JoyBus, 12),
    ] {
        assert_eq!(
            gate.handles_mode(mode),
            oracle.handles_mode(bits),
            "handles mode {bits}"
        );
    }
    assert!(gate.handles_mode(SioMode::Normal32));
    assert!(gate.handles_mode(SioMode::Multi));

    assert_eq!(gate.connected_devices(), oracle.connected_devices());
    assert_eq!(gate.connected_devices(), 1);

    oracle.close();
}

#[test]
fn command_scan_matches_for_every_state() {
    let _lock = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut gate = BattlechipGate::create();
    oracle.init();
    gate.init();

    let mut seed = 0x1234_5678u32;
    let mut next = || {
        // Deterministic LCG so a failure is reproducible; the mix hits controlled edges below.
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as u16
    };

    for start in -2..=9 {
        set_state(&oracle, &mut gate, start, [0x00FE, 0xFFFE], 0xABCD);
        let mut commands = vec![
            0x8FFF, 0xA380, 0xA390, 0xA3A0, 0xA3B0, 0xA3C0, 0xA3D0, 0xA6C0, 0x0000, 0xFFFF,
        ];
        for _ in 0..40 {
            commands.push(next());
        }
        for cmd in commands {
            finish_both(&oracle, &mut gate, cmd);
        }
    }

    oracle.close();
}

#[test]
fn data_stages_match() {
    let _lock = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut gate = BattlechipGate::create();
    oracle.init();
    gate.init();

    for (state, data) in [
        (3, [0x0000, 0x0000]),
        (3, [0x00FC, 0x0000]),
        (4, [0xFF00, 0xFC00]),
        (4, [0x1234, 0xFF00]),
        (5, [0, 0]),
    ] {
        set_state(&oracle, &mut gate, state, data, 0x7FFF);
        for cmd in [0x8FFF, 0x1234, 0xA380, 0xFFFF] {
            finish_both(&oracle, &mut gate, cmd);
        }
    }

    oracle.close();
}

#[test]
fn flavors_and_chip_ids_match() {
    let _lock = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut gate = BattlechipGate::create();
    oracle.init();
    gate.init();

    for (flavor, ok) in [
        (4, BATTLECHIP_OK),
        (5, PROGRESS_GATE_OK),
        (6, BEAST_LINK_GATE_OK),
        (7, BEAST_LINK_GATE_US_OK),
        // Unknown C values take the default arm, i.e. the BattleChip Gate reply.
        (0, BATTLECHIP_OK),
        (99, BATTLECHIP_OK),
    ] {
        oracle.set_flavor(flavor);
        gate.set_flavor(Flavor::from_bits(flavor));
        if (4..=7).contains(&flavor) {
            assert_eq!(oracle.flavor(), gate.flavor().bits());
        } else {
            // Unknown C flavors keep their integer value but take the default reply arm.
            assert_eq!(oracle.flavor(), flavor);
            assert_eq!(gate.flavor(), Flavor::BattlechipGate);
        }

        for chip in [0x0000, 0x0001, 0x00FF, 0x1234, 0xFFFF] {
            set_state(&oracle, &mut gate, -1, [0x00FE, 0xFFFE], chip);
            finish_both(&oracle, &mut gate, 0x8FFF);
            // Walk to the ID stage and check the chip reply there.
            while oracle.state() != 5 {
                finish_both(&oracle, &mut gate, 0x0000);
            }
            oracle.write_siomlt_send(0);
            gate.write_siomlt_send(0);
            let reply = oracle.finish_multiplayer();
            assert_eq!(reply[1], chip);
            assert_eq!(gate.finish_multiplayer(), reply);
            assert_eq!(gate.state(), oracle.state());
        }

        // The `ok` word appears in the sync/command/end stages.
        set_state(&oracle, &mut gate, -1, [0x00FE, 0xFFFE], 0);
        oracle.write_siomlt_send(0x8FFF);
        gate.write_siomlt_send(0x8FFF);
        assert_eq!(oracle.finish_multiplayer()[1], ok);
        assert_eq!(gate.finish_multiplayer()[1], ok);
    }

    oracle.close();
}

/// Minimal machine for the serial unit: an I/O page and a transfer-complete event slot.
struct Host {
    io: [u16; 0x100],
    event: Option<i32>,
    now: i32,
    irqs: Vec<u8>,
}

impl Host {
    fn new() -> Self {
        Self {
            io: [0; 0x100],
            event: None,
            now: 0,
            irqs: Vec::new(),
        }
    }
}

impl SioHost for Host {
    fn read_register(&self, register: SioRegister) -> u16 {
        self.io[register.index()]
    }

    fn write_register(&mut self, register: SioRegister, value: u16) {
        self.io[register.index()] = value;
    }

    fn schedule_transfer(&mut self, cycles: i32) {
        self.event = Some(self.now.wrapping_add(cycles));
    }

    fn deschedule_transfer(&mut self) {
        self.event = None;
    }

    fn raise_irq(&mut self, irq: u8, _cycles_late: u32) {
        self.irqs.push(irq);
    }
}

#[test]
fn serial_unit_forwards_siomlt_send_and_returns_gate_replies() {
    let mut host = Host::new();
    let mut sio = Sio::new();
    sio.reset();

    let mut gate = BattlechipGate::create();
    gate.set_chip_id(0x4242);
    gate.set_flavor(Flavor::ProgressGate);
    sio.set_driver(Some(gate.into_driver()));

    // Enter multiplayer mode: clear RCNT's mode bits, then select multi in SIOCNT.
    sio.write_rcnt(0);
    sio.write_siocnt(&mut host, 0x2000);
    assert_eq!(sio.mode(), Some(SioMode::Multi));

    for (cmd, reply) in [
        (0x8FFF, PROGRESS_GATE_OK),
        (0x0000, PROGRESS_GATE_OK),
        (0x0000, 0xFFFF),
        (0x0000, 0xFFFF),
        (0x0000, 0x00FE),
        (0x0000, 0xFFFE),
        (0x0000, 0x4242),
    ] {
        sio.write_register(&host, SioRegister::SiomltSend, cmd);
        sio.finish(&mut host, 0);
        assert_eq!(host.io[SioRegister::Siomulti0.index()], cmd);
        assert_eq!(host.io[SioRegister::Siomulti1.index()], reply);
        assert_eq!(host.io[SioRegister::Siomulti2.index()], 0xFFFF);
        assert_eq!(host.io[SioRegister::Siomulti3.index()], 0xFFFF);
    }
}
