//! Differential tests against the C original in `src/gba/cart/ereader.c`.
//!
//! Every wrapper in `tests/support/oracle.c` drives the unmodified C code. The tests feed the
//! same card images, control-register sequences, serial commands, scan-timing clocks and state
//! snapshots to both implementations and compare the complete device state after each step.

use std::ffi::c_void;
use std::sync::Mutex;

use gba_ereader::{
    COMMAND_READ_DATA, COMMAND_SET_INDEX, COMMAND_WRITE_DATA, CONTROL0_CLOCK, CONTROL0_DATA,
    CONTROL0_DIRECTION, CONTROL0_SCAN, EREADER_CARDS_MAX, EREADER_DOTCODE_SIZE, Ereader,
    HW_EREADER, SERIAL_BIT_0, SERIAL_END_BIT, SERIAL_INACTIVE, SERIAL_STARTING, STATE_SIZE,
    control1_is_scanline,
};

static ORACLE_LOCK: Mutex<()> = Mutex::new(());

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_free(oracle: *mut c_void);
    fn oracle_init_ereader(oracle: *mut c_void);
    fn oracle_write(oracle: *mut c_void, address: u32, value: u16);
    fn oracle_write_flash(oracle: *mut c_void, address: u32, value: u8);
    fn oracle_read(oracle: *mut c_void, address: u32) -> u16;
    fn oracle_read_flash(oracle: *mut c_void, address: u32) -> u8;
    fn oracle_scan(oracle: *mut c_void, data: *const c_void, size: usize);
    fn oracle_queue_card(oracle: *mut c_void, data: *const c_void, size: usize) -> i32;
    fn oracle_devices(oracle: *mut c_void) -> u32;
    fn oracle_savedata(oracle: *mut c_void, offset: u32) -> u8;
    fn oracle_savedata_write(oracle: *mut c_void, offset: u32, value: u8);
    fn oracle_irq_count() -> i32;
    fn oracle_irq_last() -> u8;
    fn oracle_irq_late() -> u32;
    fn oracle_irq_reset();
    fn oracle_state_size() -> usize;
    fn oracle_save_state(oracle: *mut c_void, out: *mut u8);
    fn oracle_load_state(oracle: *mut c_void, input: *const u8);
    fn oracle_data(oracle: *mut c_void, index: i32) -> u16;
    fn oracle_serial(oracle: *mut c_void, index: i32) -> u8;
    fn oracle_register_unk(oracle: *mut c_void) -> u16;
    fn oracle_register_reset(oracle: *mut c_void) -> u16;
    fn oracle_control0(oracle: *mut c_void) -> u8;
    fn oracle_control1(oracle: *mut c_void) -> u8;
    fn oracle_led(oracle: *mut c_void) -> u16;
    fn oracle_state_machine(oracle: *mut c_void) -> i32;
    fn oracle_command(oracle: *mut c_void) -> i32;
    fn oracle_active_register(oracle: *mut c_void) -> i32;
    fn oracle_byte(oracle: *mut c_void) -> i32;
    fn oracle_scan_x(oracle: *mut c_void) -> i32;
    fn oracle_scan_y(oracle: *mut c_void) -> i32;
    fn oracle_dots(oracle: *mut c_void, size: *mut usize) -> *const u8;
}

struct Oracle {
    ptr: *mut c_void,
}

impl Oracle {
    fn new() -> Self {
        // SAFETY: the oracle owns a heap `struct GBA` for the lifetime of `ptr`.
        let ptr = unsafe { oracle_new() };
        assert!(!ptr.is_null());
        Self { ptr }
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from `oracle_new` and is dropped once.
        unsafe { oracle_free(self.ptr) };
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    data: [u16; 44],
    serial: [u8; 92],
    register_unk: u16,
    register_reset: u16,
    control0: u8,
    control1: u8,
    led: u16,
    state: u8,
    command: u8,
    active_register: u8,
    byte: u8,
    scan_x: i32,
    scan_y: i32,
}

fn c_snapshot(oracle: &Oracle) -> Snapshot {
    let mut snapshot = Snapshot {
        data: [0; 44],
        serial: [0; 92],
        register_unk: 0,
        register_reset: 0,
        control0: 0,
        control1: 0,
        led: 0,
        state: 0,
        command: 0,
        active_register: 0,
        byte: 0,
        scan_x: 0,
        scan_y: 0,
    };
    // SAFETY: every getter reads the live `struct GBACartEReader` behind `oracle.ptr`.
    unsafe {
        for (index, word) in snapshot.data.iter_mut().enumerate() {
            *word = oracle_data(oracle.ptr, index as i32);
        }
        for (index, byte) in snapshot.serial.iter_mut().enumerate() {
            *byte = oracle_serial(oracle.ptr, index as i32);
        }
        snapshot.register_unk = oracle_register_unk(oracle.ptr);
        snapshot.register_reset = oracle_register_reset(oracle.ptr);
        snapshot.control0 = oracle_control0(oracle.ptr);
        snapshot.control1 = oracle_control1(oracle.ptr);
        snapshot.led = oracle_led(oracle.ptr);
        snapshot.state = oracle_state_machine(oracle.ptr) as u8;
        snapshot.command = oracle_command(oracle.ptr) as u8;
        snapshot.active_register = oracle_active_register(oracle.ptr) as u8;
        snapshot.byte = oracle_byte(oracle.ptr) as u8;
        snapshot.scan_x = oracle_scan_x(oracle.ptr);
        snapshot.scan_y = oracle_scan_y(oracle.ptr);
    }
    snapshot
}

fn rust_snapshot(ereader: &Ereader) -> Snapshot {
    Snapshot {
        data: ereader.data,
        serial: ereader.serial,
        register_unk: ereader.register_unk,
        register_reset: ereader.register_reset,
        control0: ereader.register_control0,
        control1: ereader.register_control1,
        led: ereader.register_led,
        state: ereader.state,
        command: ereader.command,
        active_register: ereader.active_register,
        byte: ereader.byte,
        scan_x: ereader.scan_x,
        scan_y: ereader.scan_y,
    }
}

fn c_dots(oracle: &Oracle) -> Option<Vec<u8>> {
    let mut size = 0;
    // SAFETY: the returned pointer is either null or the live mapped dot buffer.
    let ptr = unsafe { oracle_dots(oracle.ptr, &mut size) };
    if ptr.is_null() {
        None
    } else {
        // SAFETY: the oracle reports `EREADER_DOTCODE_SIZE` bytes at `ptr`.
        Some(unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec())
    }
}

fn assert_same_dots(oracle: &Oracle, ereader: &Ereader) {
    let rust = ereader.dots.as_deref().map(<[u8]>::to_vec);
    let c = c_dots(oracle);
    match (&rust, &c) {
        (None, None) => {}
        (Some(rust), Some(c)) => {
            assert_eq!(rust.len(), c.len());
            if let Some(first) = (0..rust.len()).find(|&i| rust[i] != c[i]) {
                let start = first.saturating_sub(8);
                panic!(
                    "dot-code buffers differ at {first}: rust {:?} c {:?}",
                    &rust[start..first + 8],
                    &c[start..first + 8]
                );
            }
        }
        _ => panic!("dot-code buffer presence differs: rust {rust:?} c {c:?}"),
    }
}

fn assert_synced(oracle: &Oracle, ereader: &Ereader) {
    assert_eq!(rust_snapshot(ereader), c_snapshot(oracle));
    assert_same_dots(oracle, ereader);
}

fn sync_irqs(_oracle: &Oracle, ereader: &mut Ereader) {
    let rust: Vec<(u8, u32)> = std::iter::from_fn(|| ereader.pop_irq()).collect();
    // SAFETY: the IRQ getters read the oracle's process-wide sink.
    let count = unsafe { oracle_irq_count() } as usize;
    assert_eq!(rust.len(), count, "IRQ count differs");
    if let Some(&(irq, late)) = rust.last() {
        // SAFETY: process-wide sink, serialized by `ORACLE_LOCK`.
        assert_eq!(irq, unsafe { oracle_irq_last() });
        assert_eq!(late, unsafe { oracle_irq_late() });
    }
    // SAFETY: process-wide sink, serialized by `ORACLE_LOCK`.
    unsafe { oracle_irq_reset() };
}

struct Pair<'a> {
    oracle: &'a Oracle,
    ereader: &'a mut Ereader,
}

impl Pair<'_> {
    fn write(&mut self, address: u32, value: u16) {
        // SAFETY: both handles are live and the test lock serializes the process-wide sink.
        unsafe { oracle_write(self.oracle.ptr, address, value) };
        self.ereader.write(address, value);
        assert_synced(self.oracle, self.ereader);
        sync_irqs(self.oracle, self.ereader);
    }

    fn write_flash(&mut self, address: u32, value: u8) {
        // SAFETY: both handles are live and the test lock serializes the process-wide sink.
        unsafe { oracle_write_flash(self.oracle.ptr, address, value) };
        self.ereader.write_flash(address, value);
        assert_synced(self.oracle, self.ereader);
        sync_irqs(self.oracle, self.ereader);
    }

    fn read(&mut self, address: u32) -> u16 {
        // SAFETY: both handles are live.
        let c = unsafe { oracle_read(self.oracle.ptr, address) };
        let rust = self.ereader.read(address);
        assert_eq!(rust, c, "read at {address:05X} differs");
        rust
    }

    fn read_flash(&mut self, address: u32) -> u8 {
        // SAFETY: both handles are live.
        let c = unsafe { oracle_read_flash(self.oracle.ptr, address) };
        let rust = self.ereader.read_flash(address);
        assert_eq!(rust, c, "flash read at {address:04X} differs");
        rust
    }

    fn queue_card(&mut self, data: &[u8]) -> bool {
        // SAFETY: `data` is a live slice for the call.
        let c = unsafe { oracle_queue_card(self.oracle.ptr, data.as_ptr().cast(), data.len()) };
        let rust = self.ereader.queue_card(data);
        assert_eq!(rust, c != 0);
        rust
    }

    fn restart_serial(&mut self) {
        for value in [
            CONTROL0_CLOCK,
            CONTROL0_CLOCK | CONTROL0_DATA,
            CONTROL0_CLOCK,
            0,
        ] {
            self.write_flash(0xFFB0, value);
        }
        assert_eq!(self.ereader.state, SERIAL_BIT_0);
        assert_eq!(self.ereader.command, 0);
    }

    fn send_byte(&mut self, byte: u8) {
        for bit in 0..8 {
            let data = (byte >> (7 - bit)) & 1;
            self.write_flash(0xFFB0, CONTROL0_DIRECTION | data);
            self.write_flash(0xFFB0, CONTROL0_DIRECTION | CONTROL0_CLOCK | data);
            self.write_flash(0xFFB0, CONTROL0_DIRECTION | data);
        }
    }

    fn read_bit(&mut self) {
        self.write_flash(0xFFB0, CONTROL0_CLOCK);
        self.write_flash(0xFFB0, 0);
    }
}

fn mask_last_block(dots: &mut [u8], blocks: usize) {
    let origin = 200 + 35 * (blocks - 1);
    for row in 0..40 {
        let start = row * gba_ereader::EREADER_DOTCODE_STRIDE + origin;
        dots[start..start + 40].fill(0);
    }
}

fn make_card(size: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    let mut data = Vec::with_capacity(size);
    for _ in 0..size {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        data.push((state >> 16) as u8);
    }
    data
}

#[test]
fn init_matches_and_installs_calibration() {
    let _guard = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut ereader = Ereader::new();
    let mut devices = 0;
    let mut save = vec![0u8; 0x20000];

    // Erased save medium: both calibration pages are installed.
    for offset in [0xD000, 0xE000] {
        // SAFETY: the oracle owns the save medium.
        unsafe { oracle_savedata_write(oracle.ptr, offset, 0xFF) };
        save[offset as usize] = 0xFF;
    }
    // SAFETY: the oracle is live.
    unsafe { oracle_init_ereader(oracle.ptr) };
    ereader.init(&mut save, &mut devices);
    assert_eq!(devices, unsafe { oracle_devices(oracle.ptr) });
    assert_eq!(devices, HW_EREADER);
    assert_eq!(rust_snapshot(&ereader), c_snapshot(&oracle));
    for (offset, byte) in save.iter().enumerate() {
        // SAFETY: in-bounds save read.
        assert_eq!(*byte, unsafe { oracle_savedata(oracle.ptr, offset as u32) });
    }

    // Non-erased pages: init leaves them alone.
    for offset in [0xD000, 0xE000] {
        // SAFETY: in-bounds save write.
        unsafe { oracle_savedata_write(oracle.ptr, offset, 0x12) };
        save[offset as usize] = 0x12;
    }
    // SAFETY: the oracle is live.
    unsafe { oracle_init_ereader(oracle.ptr) };
    ereader.init(&mut save, &mut devices);
    for offset in [0xD000, 0xE000] {
        // SAFETY: in-bounds save read.
        assert_eq!(save[offset as usize], unsafe {
            oracle_savedata(oracle.ptr, offset)
        });
        assert_eq!(save[offset as usize], 0x12);
    }
}

#[test]
fn raw_card_sizes_produce_identical_dotcode() {
    let _guard = ORACLE_LOCK.lock().unwrap();
    for size in [2076usize, 2112, 2912, 1308, 1344, 1872, 5456, 3520] {
        for seed in [1u32, 0xDEAD_BEEF] {
            let data = make_card(size, seed);
            let oracle = Oracle::new();
            let mut ereader = Ereader::new();
            // SAFETY: `data` is a live slice for the call.
            unsafe { oracle_scan(oracle.ptr, data.as_ptr().cast(), data.len()) };
            ereader.scan(&data);
            assert_eq!(
                ereader.dots.as_deref().map(<[u8]>::len),
                c_dots(&oracle).map(|d| d.len())
            );
            let mut rust_dots = ereader.dots.as_deref().map(<[u8]>::to_vec).unwrap();
            let mut c_dots = c_dots(&oracle).unwrap();
            // The C `parsedBlockData` tail is only partially initialised (`memset` uses
            // `sizeof(*parsedBlockData)`), so the incomplete last parsed block depends on stack
            // garbage (`DECISIONS.md` ADR-005). The port zeroes it; mask it out of the diff.
            let parsed = matches!(size, 2076 | 2112 | 1308 | 1344);
            if parsed {
                let blocks = if size == 2112 || size == 2076 { 28 } else { 18 };
                mask_last_block(&mut rust_dots, blocks);
                mask_last_block(&mut c_dots, blocks);
            }
            assert_eq!(
                rust_dots,
                c_dots,
                "size {size} seed {seed}: first diff at {:?}",
                (0..rust_dots.len()).find(|&i| rust_dots[i] != c_dots[i])
            );
            assert_eq!(ereader.scan_x, -24);
            assert_eq!(ereader.scan_y, 0);
        }
    }
}

#[test]
fn queued_scanner_image_is_consumed_by_scan_and_read() {
    let _guard = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut ereader = Ereader::new();
    let data = make_card(2912, 7);

    for index in 0..EREADER_CARDS_MAX {
        assert!(
            Pair {
                oracle: &oracle,
                ereader: &mut ereader
            }
            .queue_card(&data),
            "queue slot {index}"
        );
    }
    assert!(
        !Pair {
            oracle: &oracle,
            ereader: &mut ereader
        }
        .queue_card(&data)
    );

    {
        let mut pair = Pair {
            oracle: &oracle,
            ereader: &mut ereader,
        };
        // Start a scan; the first data read pulls the first queued card.
        pair.write_flash(0xFFB0, CONTROL0_SCAN);
        pair.write_flash(0xFFB1, 0);
        assert!(pair.ereader.dots.is_some());
        assert_eq!(pair.ereader.scan_x, -24);
    }
}

#[test]
fn serial_commands_match_byte_for_byte() {
    let _guard = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut ereader = Ereader::new();
    let mut pair = Pair {
        oracle: &oracle,
        ereader: &mut ereader,
    };

    pair.restart_serial();
    assert_eq!(pair.ereader.state, SERIAL_BIT_0);

    // SET_INDEX 0x14 then two data bytes: writes serial[0x14]/serial[0x15].
    pair.send_byte(COMMAND_SET_INDEX);
    assert_eq!(pair.ereader.command, COMMAND_SET_INDEX);
    pair.send_byte(0x14);
    assert_eq!(pair.ereader.command, COMMAND_WRITE_DATA);
    assert_eq!(pair.ereader.active_register, 0x14);
    pair.send_byte(0x34);
    pair.send_byte(0x12);
    assert_eq!(pair.ereader.serial[0x14], 0x34);
    assert_eq!(pair.ereader.serial[0x15], 0x12);

    // READ_DATA: clock eight bits out of the serial file.
    pair.restart_serial();
    pair.send_byte(COMMAND_SET_INDEX);
    pair.send_byte(0x14);
    pair.restart_serial();
    pair.send_byte(COMMAND_READ_DATA);
    assert_eq!(pair.ereader.command, COMMAND_READ_DATA);
    assert_eq!(pair.ereader.active_register, 0x14);
    for _ in 0..8 {
        pair.read_bit();
    }
    assert_eq!(pair.ereader.state, SERIAL_END_BIT);
    assert_eq!(pair.ereader.active_register, 0x15);

    // A bound-checking read of the last serial register.
    pair.restart_serial();
    pair.send_byte(COMMAND_SET_INDEX);
    pair.send_byte(0x5A);
    pair.send_byte(0x5A);
    pair.send_byte(0x01);
    // `0x57..=0x5A` are read-only in the C switch; writes are ignored.
    assert_eq!(pair.ereader.serial[0x5A], 0);

    // Non-existent registers (> 0x5A) are ignored too.
    pair.send_byte(0x5B);
    pair.send_byte(0x5B);
    assert_eq!(pair.ereader.serial[0x5B], 0);

    assert_eq!(rust_snapshot(&ereader), c_snapshot(&oracle));
}

#[test]
fn control_and_data_windows_match_for_random_sequences() {
    let _guard = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut ereader = Ereader::new();
    let mut pair = Pair {
        oracle: &oracle,
        ereader: &mut ereader,
    };

    let mut rng = 0x1234_5678u32;
    for step in 0..20_000 {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        match step % 5 {
            0 | 1 => pair.write_flash(0xFFB0, (rng >> 8) as u8 & 0x7F),
            2 => pair.write_flash(0xFFB1, (rng >> 16) as u8),
            3 => {
                let address = 0xFFB2 + (rng & 1);
                pair.write_flash(address, (rng >> 24) as u8);
            }
            _ => {
                let addresses = [
                    0x00000, 0x20000, 0x40000, 0x40002, 0x40084, 0x40086, 0x40088, 0x4008A, 0x60000,
                ];
                let address = addresses[(rng as usize) % addresses.len()];
                pair.write(address, (rng >> 13) as u16);
            }
        }
        if step % 17 == 0 {
            let address = rng & 0x700FE;
            pair.read(address);
        }
        if step % 23 == 0 {
            pair.read_flash(0xFFB0);
            pair.read_flash(0xFFB1);
        }
    }
    assert_synced(&oracle, &ereader);
}

#[test]
fn scan_timing_and_data_buffer_match() {
    let _guard = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut ereader = Ereader::new();
    let card = make_card(2912, 0xABCD);
    let mut pair = Pair {
        oracle: &oracle,
        ereader: &mut ereader,
    };

    // serial[0x14]/[0x15] is the scanline count for one dot-code row.
    pair.restart_serial();
    pair.send_byte(COMMAND_SET_INDEX);
    pair.send_byte(0x14);
    pair.send_byte(0);
    pair.send_byte(30);

    assert!(pair.queue_card(&card));
    pair.write_flash(0xFFB0, CONTROL0_SCAN);
    assert!(pair.ereader.dots.is_none());

    // Each falling edge of the scanline bit advances scanY; the first read pulls the card.
    for line in 0..200 {
        pair.write_flash(0xFFB1, if line & 1 == 0 { 0x01 } else { 0x00 });
        assert!(pair.ereader.dots.is_some(), "card scanned on line {line}");
        assert!(control1_is_scanline(pair.ereader.register_control1));
        if (line + 1) % 30 == 0 {
            assert_eq!(pair.ereader.scan_y, 0);
        }
    }
    assert_eq!(pair.ereader.scan_x, -24 + 210 * (200 / 30));
}

#[test]
fn reset_and_state_snapshots_match() {
    let _guard = ORACLE_LOCK.lock().unwrap();
    let oracle = Oracle::new();
    let mut ereader = Ereader::new();
    {
        let mut pair = Pair {
            oracle: &oracle,
            ereader: &mut ereader,
        };
        pair.restart_serial();
        pair.send_byte(COMMAND_SET_INDEX);
        pair.send_byte(0x20);
        pair.send_byte(0x5A);
        pair.send_byte(0xA5);
        pair.write_flash(0xFFB2, 0x34);
        pair.write_flash(0xFFB3, 0x12);
    }

    let mut c_state = [0u8; STATE_SIZE];
    let mut rust_state = [0u8; STATE_SIZE];
    // SAFETY: `c_state` is a `STATE_SIZE` buffer.
    unsafe { oracle_save_state(oracle.ptr, c_state.as_mut_ptr()) };
    assert!(ereader.save_state(&mut rust_state));
    assert_eq!(rust_state, c_state);
    // SAFETY: the oracle reports the same snapshot size.
    assert_eq!(unsafe { oracle_state_size() }, STATE_SIZE);

    // Mutate both through a different path, then restore.
    {
        let mut pair = Pair {
            oracle: &oracle,
            ereader: &mut ereader,
        };
        pair.write_flash(0xFFB0, 0x7F);
        pair.send_byte(0x12);
        pair.write(0x00000, 0x000F);
    }
    // SAFETY: `c_state` is a `STATE_SIZE` buffer.
    unsafe { oracle_load_state(oracle.ptr, c_state.as_ptr()) };
    assert!(ereader.load_state(&rust_state));
    assert_synced(&oracle, &ereader);

    // The restored state machine keeps working identically.
    {
        let mut pair = Pair {
            oracle: &oracle,
            ereader: &mut ereader,
        };
        for byte in [COMMAND_SET_INDEX, 0x30, 0x01, 0x02] {
            pair.send_byte(byte);
        }
    }
    assert_synced(&oracle, &ereader);

    // Trigger `_eReaderReset` through the register window.
    {
        let mut pair = Pair {
            oracle: &oracle,
            ereader: &mut ereader,
        };
        pair.write(0x20000, 2);
    }
    assert_eq!(ereader.register_reset, 4);
    assert_eq!(ereader.register_control1, 0x80);
    assert_eq!(ereader.state, 0);
    assert_eq!(ereader.data, [0; 44]);

    assert!(!ereader.save_state(&mut [0; STATE_SIZE - 1]));
    assert!(!ereader.load_state(&[0; STATE_SIZE - 1]));
}

#[test]
fn state_machine_constants_match_c_values() {
    assert_eq!(SERIAL_INACTIVE, 0);
    assert_eq!(SERIAL_STARTING, 1);
    assert_eq!(SERIAL_BIT_0, 2);
    assert_eq!(SERIAL_END_BIT, 10);
    assert_eq!(COMMAND_SET_INDEX, 0x22);
    assert_eq!(COMMAND_READ_DATA, 0x23);
    assert_eq!(COMMAND_WRITE_DATA, 1);
    assert_eq!(EREADER_DOTCODE_SIZE, 1420 * 40);
}
