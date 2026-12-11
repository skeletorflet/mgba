//! Differential tests against `src/gba/savedata.c`.
//!
//! `build.rs` compiles the C original with an in-memory save medium, a one-event timing
//! scheduler and a core-callback entry; the Rust side implements [`SaveHost`] over the same
//! observable state. After every operation the tests compare the type, command state, Flash
//! unlock phase, EEPROM bit/address counters, bank, settling timer, dirty flags, callback
//! counts and (periodically) the whole save medium.

use std::ffi::c_void;

use gba_savedata::{
    EEPROM_COMMAND_READ, EEPROM_COMMAND_READ_PENDING, EEPROM_COMMAND_WRITE, FLASH_COMMAND_ERASE,
    FLASH_COMMAND_ERASE_SECTOR, FLASH_COMMAND_ID, FLASH_COMMAND_PROGRAM, FLASH_COMMAND_SWITCH_BANK,
    FLASH_COMMAND_TERMINATE, FLASH_ERASE_CYCLES, FLASH_PROGRAM_CYCLES, FlashState, GBA_SIZE_EEPROM,
    GBA_SIZE_EEPROM512, GBA_SIZE_FLASH1M, GBA_SIZE_FLASH512, GBA_SIZE_SRAM, GBA_SIZE_SRAM512,
    SaveData, SaveHost, SavedataType,
};

unsafe extern "C" {
    fn oracle_new(bytes: *const u8, size: usize) -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_set_time(handle: *mut c_void, time: i32);
    fn oracle_time(handle: *mut c_void) -> i32;
    fn oracle_advance(handle: *mut c_void, cycles: i32);
    fn oracle_fire_dust(handle: *mut c_void);
    fn oracle_dust_scheduled(handle: *mut c_void) -> bool;
    fn oracle_dust_when(handle: *mut c_void) -> u32;
    fn oracle_reset(handle: *mut c_void);
    fn oracle_deinit(handle: *mut c_void);
    fn oracle_force_type(handle: *mut c_void, savedata_type: i32);
    fn oracle_init_flash(handle: *mut c_void);
    fn oracle_init_eeprom(handle: *mut c_void);
    fn oracle_init_sram(handle: *mut c_void);
    fn oracle_init_sram512(handle: *mut c_void);
    fn oracle_read_flash(handle: *mut c_void, address: u16) -> u8;
    fn oracle_write_flash(handle: *mut c_void, address: u16, value: u8);
    fn oracle_read_eeprom(handle: *mut c_void) -> u16;
    fn oracle_write_eeprom(handle: *mut c_void, value: u16, size: u32);
    fn oracle_size(handle: *mut c_void) -> usize;
    fn oracle_clean(handle: *mut c_void, frame_count: u32);
    fn oracle_type(handle: *mut c_void) -> i32;
    fn oracle_command(handle: *mut c_void) -> i32;
    fn oracle_flash_state(handle: *mut c_void) -> i32;
    fn oracle_read_bits(handle: *mut c_void) -> i32;
    fn oracle_read_address(handle: *mut c_void) -> u32;
    fn oracle_write_address(handle: *mut c_void) -> u32;
    fn oracle_bank(handle: *mut c_void) -> usize;
    fn oracle_settling(handle: *mut c_void) -> u32;
    fn oracle_mapped(handle: *mut c_void) -> i32;
    fn oracle_mark_dirty(handle: *mut c_void);
    fn oracle_dirty(handle: *mut c_void) -> i32;
    fn oracle_dirt_age(handle: *mut c_void) -> u32;
    fn oracle_blocks_changed(handle: *mut c_void) -> u32;
    fn oracle_syncs(handle: *mut c_void) -> u32;
    fn oracle_set_writeable(handle: *mut c_void, writeable: bool);
    fn oracle_save_size(handle: *mut c_void) -> usize;
    fn oracle_save_at(handle: *mut c_void, offset: usize) -> u8;
    fn oracle_save_dump(handle: *mut c_void, out: *mut u8, size: usize);
    fn oracle_serialize(handle: *mut c_void);
    fn oracle_copy_state(dest: *mut c_void, src: *mut c_void);
    fn oracle_deserialize(handle: *mut c_void);
    fn oracle_state_type(handle: *mut c_void) -> i32;
    fn oracle_state_command(handle: *mut c_void) -> i32;
    fn oracle_state_flash_state(handle: *mut c_void) -> i32;
    fn oracle_state_flash_bank(handle: *mut c_void) -> i32;
    fn oracle_state_dust_settling(handle: *mut c_void) -> i32;
    fn oracle_state_settling_dust(handle: *mut c_void) -> u32;
    fn oracle_state_read_bits(handle: *mut c_void) -> i32;
    fn oracle_state_read_address(handle: *mut c_void) -> u32;
    fn oracle_state_write_address(handle: *mut c_void) -> u32;
    fn oracle_state_settling(handle: *mut c_void) -> u32;
}

/// Fake machine: the save medium bytes, the scheduler clock and the core callbacks.
struct TestHost {
    save: Vec<u8>,
    time: i32,
    dust: Option<i32>,
    blocks_changed: u32,
    syncs: u32,
    writeable: bool,
}

impl TestHost {
    fn new(bytes: &[u8]) -> Self {
        Self {
            save: bytes.to_vec(),
            time: 0,
            dust: None,
            blocks_changed: 0,
            syncs: 0,
            writeable: true,
        }
    }
}

impl SaveHost for TestHost {
    fn save_len(&self) -> usize {
        self.save.len()
    }

    fn read_save(&self, offset: usize) -> u8 {
        self.save[offset]
    }

    fn write_save(&mut self, offset: usize, value: u8) {
        self.save[offset] = value;
    }

    fn fill_save(&mut self, offset: usize, len: usize, value: u8) {
        self.save[offset..offset + len].fill(value);
    }

    fn resize_save(&mut self, size: usize) {
        self.save.resize(size, 0);
    }

    fn save_sync(&mut self, _offset: usize, _len: usize) -> bool {
        self.syncs += 1;
        true
    }

    fn save_writeable(&self) -> bool {
        self.writeable
    }

    fn current_time(&self) -> i32 {
        self.time
    }

    fn dust_scheduled(&self) -> bool {
        self.dust.is_some()
    }

    fn schedule_dust(&mut self, delay: i32) {
        self.dust = Some(self.time + delay);
    }

    fn deschedule_dust(&mut self) {
        self.dust = None;
    }

    fn dust_when(&self) -> i32 {
        self.dust.unwrap_or(0)
    }

    fn memory_blocks_changed(&mut self) {
        self.blocks_changed += 1;
    }
}

struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    fn new(bytes: &[u8]) -> Self {
        let handle = unsafe { oracle_new(bytes.as_ptr(), bytes.len()) };
        assert!(!handle.is_null(), "oracle allocation failed");
        Self { handle }
    }

    fn force_type(&self, savedata_type: SavedataType) {
        unsafe { oracle_force_type(self.handle, savedata_type.raw()) };
    }

    fn init_flash(&self) {
        unsafe { oracle_init_flash(self.handle) };
    }

    fn init_eeprom(&self) {
        unsafe { oracle_init_eeprom(self.handle) };
    }

    fn init_sram(&self) {
        unsafe { oracle_init_sram(self.handle) };
    }

    fn init_sram512(&self) {
        unsafe { oracle_init_sram512(self.handle) };
    }

    fn read_flash(&self, address: u16) -> u8 {
        unsafe { oracle_read_flash(self.handle, address) }
    }

    fn write_flash(&self, address: u16, value: u8) {
        unsafe { oracle_write_flash(self.handle, address, value) };
    }

    fn read_eeprom(&self) -> u16 {
        unsafe { oracle_read_eeprom(self.handle) }
    }

    fn write_eeprom(&self, value: u16, size: u32) {
        unsafe { oracle_write_eeprom(self.handle, value, size) };
    }

    fn set_time(&self, time: i32) {
        unsafe { oracle_set_time(self.handle, time) };
    }

    fn fire_dust(&self) {
        unsafe { oracle_fire_dust(self.handle) };
    }

    fn reset(&self) {
        unsafe { oracle_reset(self.handle) };
    }

    fn deinit(&self) {
        unsafe { oracle_deinit(self.handle) };
    }

    fn clean(&self, frame_count: u32) {
        unsafe { oracle_clean(self.handle, frame_count) };
    }

    fn mark_dirty(&self) {
        unsafe { oracle_mark_dirty(self.handle) };
    }

    fn set_writeable(&self, writeable: bool) {
        unsafe { oracle_set_writeable(self.handle, writeable) };
    }

    fn size(&self) -> usize {
        unsafe { oracle_size(self.handle) }
    }

    fn bank(&self) -> usize {
        unsafe { oracle_bank(self.handle) }
    }

    fn dust(&self) -> Option<u32> {
        unsafe { oracle_dust_scheduled(self.handle).then(|| oracle_dust_when(self.handle)) }
    }

    fn dump(&self) -> Vec<u8> {
        let size = unsafe { oracle_save_size(self.handle) };
        let mut bytes = vec![0; size];
        unsafe { oracle_save_dump(self.handle, bytes.as_mut_ptr(), size) };
        bytes
    }

    fn save_size(&self) -> usize {
        unsafe { oracle_save_size(self.handle) }
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_free(self.handle) };
    }
}

/// Deterministic xorshift generator so failures reproduce.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 16) as u32
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.next() % bound
    }

    fn bit(&mut self) -> u16 {
        (self.next() & 1) as u16
    }
}

fn assert_state(data: &SaveData, host: &TestHost, oracle: &Oracle) {
    unsafe {
        assert_eq!(
            data.savedata_type().raw(),
            oracle_type(oracle.handle),
            "type"
        );
        assert_eq!(
            i32::from(data.command()),
            oracle_command(oracle.handle),
            "command"
        );
        assert_eq!(
            i32::from(data.flash_state().raw()),
            oracle_flash_state(oracle.handle),
            "flash state"
        );
        assert_eq!(
            i32::from(data.read_bits_remaining()),
            oracle_read_bits(oracle.handle),
            "read bits"
        );
        assert_eq!(
            data.read_address(),
            oracle_read_address(oracle.handle),
            "read address"
        );
        assert_eq!(
            data.write_address(),
            oracle_write_address(oracle.handle),
            "write address"
        );
        assert_eq!(
            data.is_mapped(),
            oracle_mapped(oracle.handle) != 0,
            "mapped"
        );
        if data.savedata_type().is_flash() {
            assert_eq!(data.bank_offset(), oracle_bank(oracle.handle), "bank");
        }
        assert_eq!(
            u32::from(data.settling()),
            oracle_settling(oracle.handle),
            "settling sector"
        );
        assert_eq!(data.dirty(), oracle_dirty(oracle.handle), "dirty");
        assert_eq!(data.dirt_age(), oracle_dirt_age(oracle.handle), "dirt age");
        let oracle_size_value = oracle_size(oracle.handle);
        assert_eq!(
            data.size(host),
            oracle_size_value,
            "size (rust {:?}, c type {})",
            data.savedata_type(),
            oracle_type(oracle.handle)
        );
        assert_eq!(
            host.blocks_changed,
            oracle_blocks_changed(oracle.handle),
            "memoryBlocksChanged count"
        );
        assert_eq!(host.syncs, oracle_syncs(oracle.handle), "sync count");
        assert_eq!(
            host.dust.map(|when| when as u32),
            oracle.dust(),
            "settling event"
        );
    }
}

fn assert_memory(host: &TestHost, oracle: &Oracle) {
    assert_eq!(host.save.len(), oracle.save_size(), "save length");
    assert_eq!(host.save, oracle.dump(), "save bytes");
}

fn assert_all(data: &SaveData, host: &TestHost, oracle: &Oracle) {
    assert_state(data, host, oracle);
    assert_memory(host, oracle);
}

fn force_both(
    data: &mut SaveData,
    host: &mut TestHost,
    oracle: &Oracle,
    savedata_type: SavedataType,
) {
    data.force_type(host, savedata_type);
    oracle.force_type(savedata_type);
}

fn init_both(
    data: &mut SaveData,
    host: &mut TestHost,
    oracle: &Oracle,
    savedata_type: SavedataType,
) {
    match savedata_type {
        SavedataType::Flash512 | SavedataType::Flash1m => {
            data.init_flash(host);
            oracle.init_flash();
        }
        SavedataType::Eeprom | SavedataType::Eeprom512 => {
            data.init_eeprom(host);
            oracle.init_eeprom();
        }
        SavedataType::Sram => {
            data.init_sram(host);
            oracle.init_sram();
        }
        SavedataType::Sram512 => {
            data.init_sram512(host);
            oracle.init_sram512();
        }
        SavedataType::ForceNone | SavedataType::AutoDetect => {}
    }
}

fn flash_address(rng: &mut Rng) -> u16 {
    match rng.below(12) {
        0 => 0x5555,
        1 => 0x2AAA,
        2 => 0x0000,
        3 => 0x0FFF,
        4 => 0x1000,
        5 => 0xE000,
        6 => 0xFFFF,
        _ => rng.next() as u16,
    }
}

fn flash_value(rng: &mut Rng) -> u8 {
    match rng.below(14) {
        0 => 0xAA,
        1 => 0x55,
        2 => 0x80,
        3 => 0x90,
        4 => 0xA0,
        5 => 0xB0,
        6 => 0x10,
        7 => 0x30,
        8 => 0xF0,
        9 => 0x00,
        10 => 0xFF,
        _ => rng.next() as u8,
    }
}

fn flash_write_both(
    data: &mut SaveData,
    host: &mut TestHost,
    oracle: &Oracle,
    address: u16,
    value: u8,
) {
    data.write_flash(host, address, value);
    oracle.write_flash(address, value);
}

fn flash_unlock(data: &mut SaveData, host: &mut TestHost, oracle: &Oracle) {
    flash_write_both(data, host, oracle, 0x5555, 0xAA);
    flash_write_both(data, host, oracle, 0x2AAA, 0x55);
}

fn flash_structured_op(rng: &mut Rng, data: &mut SaveData, host: &mut TestHost, oracle: &Oracle) {
    match rng.below(6) {
        0 => {
            let address = flash_address(rng);
            let value = flash_value(rng);
            flash_unlock(data, host, oracle);
            flash_write_both(data, host, oracle, 0x5555, FLASH_COMMAND_PROGRAM);
            flash_write_both(data, host, oracle, address, value);
        }
        1 => {
            let sector = (rng.below(16) as u16) << 12;
            flash_unlock(data, host, oracle);
            flash_write_both(data, host, oracle, 0x5555, FLASH_COMMAND_ERASE);
            flash_unlock(data, host, oracle);
            flash_write_both(
                data,
                host,
                oracle,
                sector | (rng.next() as u16 & 0x0FFF),
                FLASH_COMMAND_ERASE_SECTOR,
            );
        }
        2 => {
            flash_unlock(data, host, oracle);
            flash_write_both(data, host, oracle, 0x5555, FLASH_COMMAND_ERASE);
            flash_unlock(data, host, oracle);
            flash_write_both(data, host, oracle, 0x5555, 0x10);
        }
        3 => {
            flash_unlock(data, host, oracle);
            flash_write_both(data, host, oracle, 0x5555, FLASH_COMMAND_ID);
            for address in 0..4 {
                assert_eq!(
                    data.read_flash(host, address),
                    oracle.read_flash(address),
                    "ID read"
                );
            }
            flash_unlock(data, host, oracle);
            flash_write_both(data, host, oracle, 0x5555, FLASH_COMMAND_TERMINATE);
        }
        4 => {
            flash_unlock(data, host, oracle);
            flash_write_both(data, host, oracle, 0x5555, FLASH_COMMAND_SWITCH_BANK);
            let bank = rng.below(2) as u8;
            flash_write_both(data, host, oracle, 0x0000, bank);
        }
        _ => {
            let address = rng.next() as u16;
            assert_eq!(
                data.read_flash(host, address),
                oracle.read_flash(address),
                "flash read"
            );
        }
    }
}

fn eeprom_write_both(
    data: &mut SaveData,
    host: &mut TestHost,
    oracle: &Oracle,
    value: u16,
    size: u32,
) {
    data.write_eeprom(host, value, size);
    oracle.write_eeprom(value, size);
}

fn eeprom_read_both(data: &mut SaveData, host: &mut TestHost, oracle: &Oracle) {
    assert_eq!(data.read_eeprom(host), oracle.read_eeprom(), "EEPROM read");
}

fn eeprom_random_op(rng: &mut Rng, data: &mut SaveData, host: &mut TestHost, oracle: &Oracle) {
    match rng.below(10) {
        0..=4 => {
            let size = match rng.below(7) {
                0 => 1,
                1 => 2,
                2 => 3,
                3 => 65,
                4 => 66,
                5 => 67,
                _ => rng.next() % 200,
            };
            eeprom_write_both(data, host, oracle, rng.bit(), size);
        }
        5 => eeprom_read_both(data, host, oracle),
        6 => {
            data.reset();
            oracle.reset();
        }
        7 => {
            let time = rng.next() as i32 & 0xFFFF;
            host.time = time;
            oracle.set_time(time);
        }
        8 if rng.below(2) == 0 => {
            host.dust = None;
            oracle.fire_dust();
        }
        _ => {
            let frame = rng.next() % 100;
            data.clean(host, frame);
            oracle.clean(frame);
        }
    }
}

fn eeprom_seed(seed: usize) -> Vec<u8> {
    (0..seed).map(|index| (index * 37 + 11) as u8).collect()
}

fn initial_variants(save_type: SavedataType) -> Vec<Vec<u8>> {
    let mut variants = vec![Vec::new(), eeprom_seed(0x7F), eeprom_seed(0x200)];
    if let Some(size) = save_type.capacity() {
        variants.push(eeprom_seed(size / 2));
        variants.push(eeprom_seed(size));
        variants.push(eeprom_seed(size + 0x100));
    }
    variants
}

#[test]
fn save_type_capacities_match_c() {
    assert_eq!(SavedataType::Sram.capacity(), Some(GBA_SIZE_SRAM));
    assert_eq!(SavedataType::Sram512.capacity(), Some(GBA_SIZE_SRAM512));
    assert_eq!(SavedataType::Flash512.capacity(), Some(GBA_SIZE_FLASH512));
    assert_eq!(SavedataType::Flash1m.capacity(), Some(GBA_SIZE_FLASH1M));
    assert_eq!(SavedataType::Eeprom.capacity(), Some(GBA_SIZE_EEPROM));
    assert_eq!(SavedataType::Eeprom512.capacity(), Some(GBA_SIZE_EEPROM512));
    assert_eq!(SavedataType::AutoDetect.capacity(), None);
    assert_eq!(SavedataType::ForceNone.capacity(), None);
}

#[test]
fn sram_random_transitions() {
    for seed in 1..=4u64 {
        let initial = eeprom_seed((seed as usize * 0x93) & 0x1FFFF);
        let oracle = Oracle::new(&initial);
        let mut host = TestHost::new(&initial);
        let mut data = SaveData::new();
        let mut rng = Rng::new(seed * 0xA24B_AED4);
        for step in 0..250 {
            match rng.below(10) {
                0 => force_both(&mut data, &mut host, &oracle, SavedataType::Sram),
                1 => force_both(&mut data, &mut host, &oracle, SavedataType::Sram512),
                2 => force_both(&mut data, &mut host, &oracle, SavedataType::AutoDetect),
                3 => {
                    data.reset();
                    oracle.reset();
                }
                4 => {
                    // Direct GBASavedataDeinit leaves the C savedata without a VFile; the
                    // dedicated deinit test covers that terminal state, while the random
                    // stream keeps a backing attached so both sides address the same bytes.
                    force_both(&mut data, &mut host, &oracle, SavedataType::ForceNone);
                }
                5 => {
                    let savedata_type = if rng.below(2) == 0 {
                        SavedataType::Sram
                    } else {
                        SavedataType::Sram512
                    };
                    init_both(&mut data, &mut host, &oracle, savedata_type);
                }
                6 => {
                    let frame = rng.next() % 80;
                    data.clean(&mut host, frame);
                    oracle.clean(frame);
                }
                7 => {
                    let time = (rng.next() & 0xFFFF) as i32;
                    host.time = time;
                    oracle.set_time(time);
                }
                8 => {
                    host.dust = None;
                    oracle.fire_dust();
                }
                _ => {
                    assert_eq!(data.size(&host), oracle.size());
                    assert_eq!(data.savedata_type().raw(), unsafe {
                        oracle_type(oracle.handle)
                    });
                }
            }
            assert_state(&data, &host, &oracle);
            if step % 32 == 0 {
                assert_memory(&host, &oracle);
            }
        }
        assert_all(&data, &host, &oracle);
    }
}

#[test]
fn force_type_covers_every_transition() {
    let types = [
        SavedataType::AutoDetect,
        SavedataType::ForceNone,
        SavedataType::Sram,
        SavedataType::Sram512,
        SavedataType::Flash512,
        SavedataType::Flash1m,
        SavedataType::Eeprom,
        SavedataType::Eeprom512,
    ];
    for from in types {
        for to in types {
            for initial in [Vec::new(), eeprom_seed(0x80), eeprom_seed(0x400)] {
                let oracle = Oracle::new(&initial);
                let mut host = TestHost::new(&initial);
                let mut data = SaveData::new();
                force_both(&mut data, &mut host, &oracle, from);
                assert_all(&data, &host, &oracle);
                force_both(&mut data, &mut host, &oracle, to);
                assert_all(&data, &host, &oracle);
            }
        }
    }
}

#[test]
fn direct_init_functions_match() {
    let types = [
        SavedataType::Sram,
        SavedataType::Sram512,
        SavedataType::Flash512,
        SavedataType::Flash1m,
        SavedataType::Eeprom,
        SavedataType::Eeprom512,
    ];
    for savedata_type in types {
        for initial in initial_variants(savedata_type) {
            let oracle = Oracle::new(&initial);
            let mut host = TestHost::new(&initial);
            let mut data = SaveData::new();
            force_both(&mut data, &mut host, &oracle, savedata_type);
            assert_all(&data, &host, &oracle);
            // Re-initializing the matching type is a no-op modulo callbacks.
            init_both(&mut data, &mut host, &oracle, savedata_type);
            assert_all(&data, &host, &oracle);
            data.reset();
            oracle.reset();
            assert_all(&data, &host, &oracle);
        }
    }
}

#[test]
fn deinit_and_reset_track_file_presence() {
    for savedata_type in [
        SavedataType::Sram,
        SavedataType::Flash512,
        SavedataType::Eeprom512,
    ] {
        let oracle = Oracle::new(&[]);
        let mut host = TestHost::new(&[]);
        let mut data = SaveData::new();
        force_both(&mut data, &mut host, &oracle, savedata_type);
        assert_all(&data, &host, &oracle);
        data.clean(&mut host, 0);
        oracle.clean(0);
        assert_all(&data, &host, &oracle);
        data.deinit();
        oracle.deinit();
        assert_all(&data, &host, &oracle);
        data.clean(&mut host, 16);
        oracle.clean(16);
        assert_all(&data, &host, &oracle);
        data.reset();
        oracle.reset();
        assert_all(&data, &host, &oracle);
    }
}

#[test]
fn flash_random_streams() {
    for savedata_type in [SavedataType::Flash512, SavedataType::Flash1m] {
        for seed in 1..=6u64 {
            let initial = eeprom_seed((seed as usize * 0x101) & 0x1FF);
            let oracle = Oracle::new(&initial);
            let mut host = TestHost::new(&initial);
            let mut data = SaveData::new();
            force_both(&mut data, &mut host, &oracle, savedata_type);
            let mut rng = Rng::new(seed * 0x9E37_79B9);
            for step in 0..1200 {
                match rng.below(100) {
                    0..=17 => flash_structured_op(&mut rng, &mut data, &mut host, &oracle),
                    18..=39 => {
                        let address = flash_address(&mut rng);
                        assert_eq!(
                            data.read_flash(&host, address),
                            oracle.read_flash(address),
                            "flash read"
                        );
                    }
                    40..=89 => {
                        let address = flash_address(&mut rng);
                        let value = flash_value(&mut rng);
                        flash_write_both(&mut data, &mut host, &oracle, address, value);
                    }
                    90..=94 => {
                        let time = (rng.next() & 0xFFFF) as i32;
                        host.time = time;
                        oracle.set_time(time);
                        host.dust = None;
                        oracle.fire_dust();
                    }
                    95..=97 => {
                        let frame = rng.next() % 200;
                        data.clean(&mut host, frame);
                        oracle.clean(frame);
                    }
                    _ => {
                        force_both(
                            &mut data,
                            &mut host,
                            &oracle,
                            if rng.below(2) == 0 {
                                SavedataType::Flash512
                            } else {
                                SavedataType::Flash1m
                            },
                        );
                    }
                }
                assert_state(&data, &host, &oracle);
                if step % 64 == 0 {
                    assert_memory(&host, &oracle);
                }
            }
            assert_all(&data, &host, &oracle);
        }
    }
}

#[test]
fn flash_bank_switch_covers_both_banks() {
    for initial in [Vec::new(), eeprom_seed(0x40), eeprom_seed(0x10000)] {
        let oracle = Oracle::new(&initial);
        let mut host = TestHost::new(&initial);
        let mut data = SaveData::new();
        force_both(&mut data, &mut host, &oracle, SavedataType::Flash512);
        assert_memory(&host, &oracle);
        for bank in [1u8, 0] {
            flash_unlock(&mut data, &mut host, &oracle);
            flash_write_both(
                &mut data,
                &mut host,
                &oracle,
                0x5555,
                FLASH_COMMAND_SWITCH_BANK,
            );
            flash_write_both(&mut data, &mut host, &oracle, 0, bank);
            assert_all(&data, &host, &oracle);
            for address in [0u16, 1, 0x100, 0x8000, 0xFFFE, 0xFFFF] {
                let value = ((address as usize + bank as usize + initial.len()) & 0xFF) as u8;
                flash_unlock(&mut data, &mut host, &oracle);
                flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_PROGRAM);
                flash_write_both(&mut data, &mut host, &oracle, address, value);
                assert_eq!(
                    data.read_flash(&host, address),
                    oracle.read_flash(address),
                    "bank read"
                );
            }
            let sector = 0x3000 + bank as u16 * 0x1000;
            flash_unlock(&mut data, &mut host, &oracle);
            flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_ERASE);
            flash_unlock(&mut data, &mut host, &oracle);
            flash_write_both(
                &mut data,
                &mut host,
                &oracle,
                sector | 0x123,
                FLASH_COMMAND_ERASE_SECTOR,
            );
            assert_all(&data, &host, &oracle);
        }
        flash_unlock(&mut data, &mut host, &oracle);
        flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_ERASE);
        flash_unlock(&mut data, &mut host, &oracle);
        flash_write_both(&mut data, &mut host, &oracle, 0x5555, 0x10);
        assert_all(&data, &host, &oracle);
    }
}

#[test]
fn eeprom_read_write_streams() {
    for savedata_type in [SavedataType::Eeprom512, SavedataType::Eeprom] {
        for seed in 1..=5u64 {
            let initial = eeprom_seed((seed as usize * 0x77) & 0x3FF);
            let oracle = Oracle::new(&initial);
            let mut host = TestHost::new(&initial);
            let mut data = SaveData::new();
            force_both(&mut data, &mut host, &oracle, savedata_type);
            let mut rng = Rng::new(seed * 0xD1B5_4A32);
            for step in 0..1000 {
                eeprom_random_op(&mut rng, &mut data, &mut host, &oracle);
                assert_state(&data, &host, &oracle);
                if step % 50 == 0 {
                    assert_memory(&host, &oracle);
                }
            }
            assert_all(&data, &host, &oracle);
        }
    }
}

#[test]
fn eeprom_write_sequence_programs_bits() {
    let oracle = Oracle::new(&[]);
    let mut host = TestHost::new(&[]);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Eeprom512);
    // Write command: 1 then 0.
    eeprom_write_both(&mut data, &mut host, &oracle, 1, 1);
    eeprom_write_both(&mut data, &mut host, &oracle, 0, 1);
    assert_eq!(data.command(), EEPROM_COMMAND_WRITE);
    // Seven address bits of ones put writeAddress at 8128 (byte 1016); the first data bit
    // promotes the 512 B part to 8 KiB.
    for _ in 0..7 {
        eeprom_write_both(&mut data, &mut host, &oracle, 1, 66);
    }
    assert_eq!(data.write_address(), 8128);
    assert_eq!(data.savedata_type(), SavedataType::Eeprom512);
    assert_all(&data, &host, &oracle);
    for (index, bit) in [1u16, 0, 1, 1, 0, 0, 1, 1, 0, 1].into_iter().enumerate() {
        eeprom_write_both(&mut data, &mut host, &oracle, bit, 2);
        if index == 0 {
            assert_eq!(data.savedata_type(), SavedataType::Eeprom);
            assert_eq!(oracle.size(), GBA_SIZE_EEPROM);
        }
        assert_state(&data, &host, &oracle);
    }
    eeprom_write_both(&mut data, &mut host, &oracle, 0, 1);
    assert_eq!(data.command(), 0);
    assert_all(&data, &host, &oracle);
}

#[test]
fn eeprom_read_sequence_reads_bits() {
    let oracle = Oracle::new(&[]);
    let mut host = TestHost::new(&[]);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Eeprom);
    eeprom_write_both(&mut data, &mut host, &oracle, 1, 1);
    eeprom_write_both(&mut data, &mut host, &oracle, 1, 1);
    assert_eq!(data.command(), EEPROM_COMMAND_READ_PENDING);
    for _ in 0..7 {
        eeprom_write_both(&mut data, &mut host, &oracle, 1, 2);
    }
    eeprom_write_both(&mut data, &mut host, &oracle, 0, 1);
    assert_eq!(data.command(), EEPROM_COMMAND_READ);
    assert_eq!(data.read_bits_remaining(), 68);
    for step in 0..68 {
        eeprom_read_both(&mut data, &mut host, &oracle);
        assert_state(&data, &host, &oracle);
        if step == 67 {
            assert_eq!(data.command(), 0);
        }
    }
    assert_memory(&host, &oracle);
}

#[test]
fn eeprom_out_of_range_read_keeps_command() {
    let oracle = Oracle::new(&eeprom_seed(GBA_SIZE_EEPROM));
    let mut host = TestHost::new(&eeprom_seed(GBA_SIZE_EEPROM));
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Eeprom);
    eeprom_write_both(&mut data, &mut host, &oracle, 1, 1);
    eeprom_write_both(&mut data, &mut host, &oracle, 1, 1);
    // 14 address bits of ones push readAddress far past the 8 KiB device.
    for _ in 0..14 {
        eeprom_write_both(&mut data, &mut host, &oracle, 1, 2);
    }
    eeprom_write_both(&mut data, &mut host, &oracle, 0, 1);
    // Keep reading past the end: the command stays in the read phase and the int8 bit counter
    // wraps exactly like the C field.
    for _ in 0..400 {
        eeprom_read_both(&mut data, &mut host, &oracle);
        assert_state(&data, &host, &oracle);
    }
}

#[test]
fn detection_from_dma_eeprom_writes() {
    // Mirrors the dma.c ROM2 arm: auto-detect to EEPROM before the first write.
    let oracle = Oracle::new(&[]);
    let mut host = TestHost::new(&[]);
    let mut data = SaveData::new();
    let mut rng = Rng::new(0x1234_5678);
    for step in 0..900 {
        if data.savedata_type() == SavedataType::AutoDetect {
            data.init_eeprom(&mut host);
            oracle.init_eeprom();
        }
        let size = match rng.below(5) {
            0 => 1,
            1 => 2,
            2 => 66,
            3 => 67,
            _ => rng.next() % 100,
        };
        eeprom_write_both(&mut data, &mut host, &oracle, rng.bit(), size);
        if rng.below(4) == 0 {
            eeprom_read_both(&mut data, &mut host, &oracle);
        }
        assert_state(&data, &host, &oracle);
        if step % 40 == 0 {
            assert_memory(&host, &oracle);
        }
    }
    assert_all(&data, &host, &oracle);
}

#[test]
fn detection_from_gamepak_writes() {
    // Mirrors the memory.c SRAM store-8 arm: flash only when the unlock base is hit.
    for &address in &[0x0E00_5555u32, 0x0E00_0000, 0x0E00_1234, 0x0F00_5555] {
        let oracle = Oracle::new(&[]);
        let mut host = TestHost::new(&[]);
        let mut data = SaveData::new();
        if data.savedata_type() == SavedataType::AutoDetect {
            if address == 0x0E00_5555 {
                data.init_flash(&mut host);
                oracle.init_flash();
            } else {
                data.init_sram(&mut host);
                oracle.init_sram();
            }
        }
        assert_all(&data, &host, &oracle);
        if data.savedata_type().is_flash() {
            flash_write_both(&mut data, &mut host, &oracle, 0x5555, 0xAA);
            flash_write_both(&mut data, &mut host, &oracle, 0x2AAA, 0x55);
            flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_PROGRAM);
            flash_write_both(&mut data, &mut host, &oracle, 0x1234, 0x5A);
        }
        assert_all(&data, &host, &oracle);
    }
}

#[test]
fn timing_deadlines_follow_the_c_constants() {
    let oracle = Oracle::new(&[]);
    let mut host = TestHost::new(&[]);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Flash512);
    host.time = 1000;
    oracle.set_time(1000);

    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_PROGRAM);
    flash_write_both(&mut data, &mut host, &oracle, 0x10, 0x33);
    assert_eq!(host.dust, Some(1000 + FLASH_PROGRAM_CYCLES));
    assert_all(&data, &host, &oracle);

    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_ERASE);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(
        &mut data,
        &mut host,
        &oracle,
        0x0200,
        FLASH_COMMAND_ERASE_SECTOR,
    );
    assert_eq!(host.dust, Some(1000 + FLASH_ERASE_CYCLES));
    assert_eq!(data.settling(), 0);
    assert_all(&data, &host, &oracle);

    host.dust = None;
    oracle.fire_dust();
    assert_eq!(data.read_flash(&host, 0x0200), oracle.read_flash(0x0200));
    assert_all(&data, &host, &oracle);
}

#[test]
fn clean_dirty_state_machine_and_sync() {
    let oracle = Oracle::new(&[]);
    let mut host = TestHost::new(&[]);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Flash512);

    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_PROGRAM);
    flash_write_both(&mut data, &mut host, &oracle, 0x40, 0x77);
    assert_eq!(data.dirty(), 1);

    for frame in 0..40u32 {
        data.clean(&mut host, frame);
        oracle.clean(frame);
        assert_state(&data, &host, &oracle);
        if frame == 0 {
            assert_eq!(data.dirty(), 2);
            assert_eq!(host.syncs, 0);
        }
        if frame > 16 {
            assert_eq!(host.syncs, 1);
            break;
        }
    }
    assert_all(&data, &host, &oracle);

    host.writeable = false;
    oracle.set_writeable(false);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_PROGRAM);
    flash_write_both(&mut data, &mut host, &oracle, 0x41, 0x88);
    for frame in 100..140u32 {
        data.clean(&mut host, frame);
        oracle.clean(frame);
        assert_state(&data, &host, &oracle);
    }
    assert_eq!(host.syncs, 1, "read-only medium must not sync");
}

#[test]
fn sram_mark_dirty_feeds_the_clean_state_machine() {
    let oracle = Oracle::new(&[]);
    let mut host = TestHost::new(&[]);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Sram);
    data.mark_dirty();
    oracle.mark_dirty();
    assert_state(&data, &host, &oracle);
    for frame in [0u32, 10, 16, 17, 40] {
        data.clean(&mut host, frame);
        oracle.clean(frame);
        assert_state(&data, &host, &oracle);
    }
    assert_eq!(data.dirty(), 0);
    assert_eq!(host.syncs, 1);
    assert_memory(&host, &oracle);
}

#[test]
fn savestate_matches_and_round_trips() {
    let mut rng = Rng::new(0xC0DE_BA5E);
    let initial = eeprom_seed(0x1234);
    let oracle = Oracle::new(&initial);
    let mut host = TestHost::new(&initial);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Flash1m);
    for _ in 0..300 {
        flash_structured_op(&mut rng, &mut data, &mut host, &oracle);
    }
    host.time = 777;
    oracle.set_time(777);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_PROGRAM);
    flash_write_both(&mut data, &mut host, &oracle, 0x55, 0x99);

    unsafe {
        oracle_serialize(oracle.handle);
    }
    let rust_state = data.serialize(&host);
    unsafe {
        assert_eq!(
            i32::from(rust_state.savedata_type.raw() as u8),
            oracle_state_type(oracle.handle)
        );
        assert_eq!(
            i32::from(rust_state.command),
            oracle_state_command(oracle.handle)
        );
        assert_eq!(
            i32::from(rust_state.flash_state.raw()),
            oracle_state_flash_state(oracle.handle)
        );
        assert_eq!(
            i32::from(rust_state.flash_bank),
            oracle_state_flash_bank(oracle.handle)
        );
        assert_eq!(
            i32::from(rust_state.read_bits_remaining),
            oracle_state_read_bits(oracle.handle)
        );
        assert_eq!(
            rust_state.read_address,
            oracle_state_read_address(oracle.handle)
        );
        assert_eq!(
            rust_state.write_address,
            oracle_state_write_address(oracle.handle)
        );
        assert_eq!(
            u32::from(rust_state.settling),
            oracle_state_settling(oracle.handle)
        );
        assert_eq!(
            rust_state.settling_dust.is_some(),
            oracle_state_dust_settling(oracle.handle) != 0
        );
        if let Some(remaining) = rust_state.settling_dust {
            assert_eq!(remaining, oracle_state_settling_dust(oracle.handle));
        }
    }

    // Round trip into a fresh, auto-detect savedata at a different clock.
    let dest_initial = eeprom_seed(0x100);
    let dest_oracle = Oracle::new(&dest_initial);
    let mut dest_host = TestHost::new(&dest_initial);
    let mut dest = SaveData::new();
    dest_host.time = 5000;
    dest_oracle.set_time(5000);
    unsafe {
        oracle_copy_state(dest_oracle.handle, oracle.handle);
        oracle_deserialize(dest_oracle.handle);
    }
    dest.deserialize(&mut dest_host, &rust_state);
    assert_all(&dest, &dest_host, &dest_oracle);
    assert_eq!(dest.savedata_type(), SavedataType::Flash1m);
    assert_eq!(dest.bank_offset(), dest_oracle.bank());
}

#[test]
fn savestate_restores_bank_and_dust_without_type_switch() {
    let initial = eeprom_seed(0x100);
    let oracle = Oracle::new(&initial);
    let mut host = TestHost::new(&initial);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Flash1m);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(
        &mut data,
        &mut host,
        &oracle,
        0x5555,
        FLASH_COMMAND_SWITCH_BANK,
    );
    flash_write_both(&mut data, &mut host, &oracle, 0, 1);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_ERASE);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(
        &mut data,
        &mut host,
        &oracle,
        0x9000,
        FLASH_COMMAND_ERASE_SECTOR,
    );
    host.time = 1234;
    oracle.set_time(1234);
    unsafe {
        oracle_serialize(oracle.handle);
    }
    let state = data.serialize(&host);
    assert!(state.flash_bank);
    assert!(state.settling_dust.is_some());

    let dest_oracle = Oracle::new(&initial);
    let mut dest_host = TestHost::new(&initial);
    let mut dest = SaveData::new();
    force_both(
        &mut dest,
        &mut dest_host,
        &dest_oracle,
        SavedataType::Flash1m,
    );
    dest_host.time = 5000;
    dest_oracle.set_time(5000);
    unsafe {
        oracle_copy_state(dest_oracle.handle, oracle.handle);
        oracle_deserialize(dest_oracle.handle);
    }
    dest.deserialize(&mut dest_host, &state);
    assert_all(&dest, &dest_host, &dest_oracle);
    assert_eq!(dest.bank_offset(), GBA_SIZE_FLASH512);
    // The savestate stores the remaining delay, not the absolute deadline.
    let expected = 5000 + FLASH_ERASE_CYCLES - 1234;
    assert_eq!(dest_host.dust, Some(expected));
    assert_eq!(dest_oracle.dust(), Some(expected as u32));
}

#[test]
fn reset_keeps_type_and_memory() {
    let initial = eeprom_seed(0x200);
    let oracle = Oracle::new(&initial);
    let mut host = TestHost::new(&initial);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Flash512);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, 0xAA);
    assert_eq!(data.flash_state(), FlashState::Start);
    data.reset();
    oracle.reset();
    assert_eq!(data.flash_state(), FlashState::Raw);
    assert_all(&data, &host, &oracle);
    assert_eq!(data.read_flash(&host, 0x10), oracle.read_flash(0x10));
}

#[test]
fn flash_id_and_data_polling() {
    let initial = eeprom_seed(0x200);
    let oracle = Oracle::new(&initial);
    let mut host = TestHost::new(&initial);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Flash512);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_ID);
    for address in [0u16, 1, 2, 0x5555] {
        assert_eq!(
            data.read_flash(&host, address),
            oracle.read_flash(address),
            "512K ID"
        );
    }
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(
        &mut data,
        &mut host,
        &oracle,
        0x5555,
        FLASH_COMMAND_TERMINATE,
    );
    assert_all(&data, &host, &oracle);

    let oracle = Oracle::new(&initial);
    let mut host = TestHost::new(&initial);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Flash1m);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_ID);
    for address in [0u16, 1, 2, 0x5555] {
        assert_eq!(
            data.read_flash(&host, address),
            oracle.read_flash(address),
            "1M ID"
        );
    }
    // Settling polling on the erased sector returns data# while the timer is armed.
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(
        &mut data,
        &mut host,
        &oracle,
        0x5555,
        FLASH_COMMAND_TERMINATE,
    );
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_ERASE);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(&mut data, &mut host, &oracle, 0, FLASH_COMMAND_ERASE_SECTOR);
    for address in [0u16, 1, 0x800] {
        assert_eq!(
            data.read_flash(&host, address),
            oracle.read_flash(address),
            "data# polling"
        );
    }
    assert_all(&data, &host, &oracle);
}

#[test]
fn flash_512k_upgrade_preserves_lower_bank() {
    let initial = Vec::new();
    let oracle = Oracle::new(&initial);
    let mut host = TestHost::new(&initial);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Flash512);
    for address in [0u16, 0x1234, 0xFFFF] {
        flash_unlock(&mut data, &mut host, &oracle);
        flash_write_both(&mut data, &mut host, &oracle, 0x5555, FLASH_COMMAND_PROGRAM);
        flash_write_both(&mut data, &mut host, &oracle, address, address as u8);
    }
    assert_memory(&host, &oracle);
    flash_unlock(&mut data, &mut host, &oracle);
    flash_write_both(
        &mut data,
        &mut host,
        &oracle,
        0x5555,
        FLASH_COMMAND_SWITCH_BANK,
    );
    flash_write_both(&mut data, &mut host, &oracle, 0, 1);
    assert_eq!(data.savedata_type(), SavedataType::Flash1m);
    assert_eq!(data.bank_offset(), GBA_SIZE_FLASH512);
    assert_eq!(host.save.len(), GBA_SIZE_FLASH1M);
    assert_all(&data, &host, &oracle);
    assert_eq!(data.read_flash(&host, 0), oracle.read_flash(0));
    assert_eq!(data.read_flash(&host, 0x1234), oracle.read_flash(0x1234));
    assert_eq!(unsafe { oracle_save_at(oracle.handle, 0x1234) }, 0x34);
    assert_eq!(unsafe { oracle_save_at(oracle.handle, 0x11234) }, 0xFF);
}

#[test]
fn no_dust_when_no_write_occurred() {
    let oracle = Oracle::new(&[]);
    let mut host = TestHost::new(&[]);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Eeprom);
    assert!(!host.dust_scheduled());
    assert_eq!(data.read_eeprom(&mut host), oracle.read_eeprom());
    assert_all(&data, &host, &oracle);
}

#[test]
fn eeprom_settle_blocks_idle_reads() {
    let oracle = Oracle::new(&[]);
    let mut host = TestHost::new(&[]);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Eeprom);
    eeprom_write_both(&mut data, &mut host, &oracle, 1, 1);
    eeprom_write_both(&mut data, &mut host, &oracle, 0, 1);
    for _ in 0..7 {
        eeprom_write_both(&mut data, &mut host, &oracle, 1, 66);
    }
    eeprom_write_both(&mut data, &mut host, &oracle, 1, 2);
    assert!(host.dust_scheduled());
    assert_eq!(data.read_eeprom(&mut host), 0);
    assert_eq!(oracle.read_eeprom(), 0);
    host.dust = None;
    oracle.fire_dust();
    assert_eq!(data.read_eeprom(&mut host), 1);
    assert_eq!(oracle.read_eeprom(), 1);
    assert_all(&data, &host, &oracle);
}

#[test]
fn eeprom_oversized_address_is_ignored_like_c() {
    let oracle = Oracle::new(&[]);
    let mut host = TestHost::new(&[]);
    let mut data = SaveData::new();
    force_both(&mut data, &mut host, &oracle, SavedataType::Eeprom);
    eeprom_write_both(&mut data, &mut host, &oracle, 1, 1);
    eeprom_write_both(&mut data, &mut host, &oracle, 0, 1);
    for _ in 0..13 {
        eeprom_write_both(&mut data, &mut host, &oracle, 1, 66);
    }
    assert!(data.write_address() >> 3 >= GBA_SIZE_EEPROM as u32);
    for bit in [0u16, 1, 1, 0] {
        eeprom_write_both(&mut data, &mut host, &oracle, bit, 2);
        assert_state(&data, &host, &oracle);
    }
    assert_memory(&host, &oracle);
}

#[test]
fn scheduler_time_is_shared() {
    let oracle = Oracle::new(&[]);
    let host = TestHost::new(&[]);
    assert_eq!(host.time, unsafe { oracle_time(oracle.handle) });
    oracle.set_time(42);
    unsafe { oracle_advance(oracle.handle, 8) };
    assert_eq!(unsafe { oracle_time(oracle.handle) }, 50);
}
