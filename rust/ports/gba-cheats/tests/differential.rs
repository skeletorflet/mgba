//! Differential tests against `src/gba/cheats.c`, its format parsers and the core cheat device.
//!
//! The C original is linked with a fake machine: two 64 KiB images (main memory and save media)
//! plus stubbed breakpoints/logging. The Rust side implements [`GbaCheatHost`] over the same two
//! images and records breakpoint installs. Every case compares parser acceptance, the decoded
//! operation and patch lists, decoder state (GameShark version/seeds, CodeBreaker RNG, pending
//! lines), hook reference counts, applied patch state, the unpatched-memory table, and the bytes
//! left in both memory images.

use std::ffi::{CString, c_char, c_int, c_void};
use std::ptr;

use gba_cheats::{
    Cheat, CheatPatch, CheatType, GbaCheatDevice, GbaCheatHost, GbaCheatSet, MemoryBlock,
};

const MEMORY_SIZE: usize = 0x10000;

#[allow(clippy::too_many_arguments)]
unsafe extern "C" {
    fn oracle_cheats_new(
        memory: *const c_void,
        size: usize,
        savedata: *const c_void,
        save_size: usize,
    ) -> *mut c_void;
    fn oracle_cheats_free(oracle: *mut c_void);
    fn oracle_set_count(oracle: *mut c_void) -> usize;
    fn oracle_create_set(oracle: *mut c_void, name: *const c_char) -> c_int;
    fn oracle_remove_set(oracle: *mut c_void, index: usize);
    fn oracle_clear(oracle: *mut c_void);
    fn oracle_add_line(
        oracle: *mut c_void,
        index: usize,
        line: *const c_char,
        type_: c_int,
    ) -> c_int;
    fn oracle_add_gameshark(oracle: *mut c_void, index: usize, op1: u32, op2: u32) -> c_int;
    fn oracle_add_par(oracle: *mut c_void, index: usize, op1: u32, op2: u32) -> c_int;
    fn oracle_add_codebreaker(oracle: *mut c_void, index: usize, op1: u32, op2: u16) -> c_int;
    fn oracle_add_vba(oracle: *mut c_void, index: usize, line: *const c_char) -> c_int;
    fn oracle_set_version(oracle: *mut c_void, index: usize, version: c_int);
    fn oracle_copy_properties(oracle: *mut c_void, index: usize, old_index: usize);
    fn oracle_set_enabled(oracle: *mut c_void, index: usize, enabled: c_int);
    fn oracle_cheat_count(oracle: *mut c_void, index: usize) -> usize;
    fn oracle_cheat_field(oracle: *mut c_void, index: usize, cheat: usize, field: c_int) -> i64;
    fn oracle_add_cheat(
        oracle: *mut c_void,
        index: usize,
        type_: c_int,
        width: c_int,
        address: u32,
        operand: u32,
        repeat: u32,
        negative_repeat: u32,
        address_offset: i32,
        operand_offset: i32,
    );
    fn oracle_patch_count(oracle: *mut c_void, index: usize) -> usize;
    fn oracle_patch_field(oracle: *mut c_void, index: usize, patch: usize, field: c_int) -> i64;
    fn oracle_add_patch(
        oracle: *mut c_void,
        index: usize,
        address: u32,
        segment: c_int,
        value: u32,
        width: c_int,
        applied: c_int,
        check_value: u32,
        check: c_int,
    );
    fn oracle_line_count(oracle: *mut c_void, index: usize) -> usize;
    fn oracle_line_get(
        oracle: *mut c_void,
        index: usize,
        line: usize,
        out: *mut c_char,
        capacity: usize,
    ) -> c_int;
    fn oracle_hook_present(oracle: *mut c_void, index: usize) -> c_int;
    fn oracle_hook_field(oracle: *mut c_void, index: usize, field: c_int) -> i64;
    fn oracle_decoder_field(oracle: *mut c_void, index: usize, field: c_int) -> i64;
    fn oracle_parse_directives(oracle: *mut c_void, index: usize, text: *const c_char);
    fn oracle_dump_directives(
        oracle: *mut c_void,
        index: usize,
        out: *mut c_char,
        capacity: usize,
    ) -> c_int;
    fn oracle_refresh(oracle: *mut c_void, index: usize);
    fn oracle_press_button(oracle: *mut c_void, down: c_int);
    fn oracle_memory(oracle: *mut c_void, output: *mut c_void, size: usize);
    fn oracle_savedata(oracle: *mut c_void, output: *mut c_void, size: usize);
    fn oracle_address_is_real(address: u32) -> c_int;
    fn oracle_gameshark_probability(op1: u32, op2: u32) -> c_int;
    fn oracle_par_probability(op1: u32, op2: u32) -> c_int;
    fn oracle_unpatched_count(oracle: *mut c_void) -> usize;
    fn oracle_unpatched_field(oracle: *mut c_void, index: usize, field: c_int) -> i64;
}

struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    fn new(memory: &[u8], save: &[u8]) -> Self {
        let handle = unsafe {
            oracle_cheats_new(
                memory.as_ptr().cast(),
                memory.len().min(MEMORY_SIZE),
                save.as_ptr().cast(),
                save.len().min(MEMORY_SIZE),
            )
        };
        assert!(!handle.is_null());
        Self { handle }
    }

    fn sets(&self) -> usize {
        unsafe { oracle_set_count(self.handle) }
    }

    fn create_set(&self, name: Option<&str>) -> usize {
        let name = name.map(|name| CString::new(name).unwrap());
        let index = unsafe {
            oracle_create_set(
                self.handle,
                name.as_ref().map_or(ptr::null(), |name| name.as_ptr()),
            )
        };
        usize::try_from(index).unwrap()
    }

    fn remove_set(&self, index: usize) {
        unsafe { oracle_remove_set(self.handle, index) };
    }

    fn clear(&self) {
        unsafe { oracle_clear(self.handle) };
    }

    fn add_line(&self, index: usize, line: &str, type_: i32) -> bool {
        let line = CString::new(line).unwrap();
        unsafe { oracle_add_line(self.handle, index, line.as_ptr(), type_) != 0 }
    }

    fn add_gameshark(&self, index: usize, op1: u32, op2: u32) -> bool {
        unsafe { oracle_add_gameshark(self.handle, index, op1, op2) != 0 }
    }

    fn add_par(&self, index: usize, op1: u32, op2: u32) -> bool {
        unsafe { oracle_add_par(self.handle, index, op1, op2) != 0 }
    }

    fn add_codebreaker(&self, index: usize, op1: u32, op2: u16) -> bool {
        unsafe { oracle_add_codebreaker(self.handle, index, op1, op2) != 0 }
    }

    fn add_vba(&self, index: usize, line: &str) -> bool {
        let line = CString::new(line).unwrap();
        unsafe { oracle_add_vba(self.handle, index, line.as_ptr()) != 0 }
    }

    fn set_version(&self, index: usize, version: i32) {
        unsafe { oracle_set_version(self.handle, index, version) };
    }

    fn copy_properties(&self, index: usize, old: usize) {
        unsafe { oracle_copy_properties(self.handle, index, old) };
    }

    fn set_enabled(&self, index: usize, enabled: bool) {
        unsafe { oracle_set_enabled(self.handle, index, i32::from(enabled)) };
    }

    fn add_cheat(&self, index: usize, cheat: &Cheat) {
        unsafe {
            oracle_add_cheat(
                self.handle,
                index,
                cheat.type_ as c_int,
                cheat.width,
                cheat.address,
                cheat.operand,
                cheat.repeat,
                cheat.negative_repeat,
                cheat.address_offset,
                cheat.operand_offset,
            );
        }
    }

    fn add_patch(&self, index: usize, patch: &CheatPatch) {
        unsafe {
            oracle_add_patch(
                self.handle,
                index,
                patch.address,
                patch.segment,
                patch.value,
                patch.width,
                i32::from(patch.applied),
                patch.check_value,
                i32::from(patch.check),
            );
        }
    }

    fn refresh(&self, index: usize) {
        unsafe { oracle_refresh(self.handle, index) };
    }

    fn press_button(&self, down: bool) {
        unsafe { oracle_press_button(self.handle, i32::from(down)) };
    }

    fn memory(&self) -> Vec<u8> {
        let mut memory = vec![0u8; MEMORY_SIZE];
        unsafe { oracle_memory(self.handle, memory.as_mut_ptr().cast(), memory.len()) };
        memory
    }

    fn savedata(&self) -> Vec<u8> {
        let mut save = vec![0u8; MEMORY_SIZE];
        unsafe { oracle_savedata(self.handle, save.as_mut_ptr().cast(), save.len()) };
        save
    }

    fn parse_directives(&self, index: usize, directives: &[String]) {
        let text = directives.join("\n");
        let text = CString::new(text).unwrap();
        unsafe { oracle_parse_directives(self.handle, index, text.as_ptr()) };
    }

    fn dump_directives(&self, index: usize) -> String {
        let mut buffer = [0u8; 512];
        unsafe {
            oracle_dump_directives(self.handle, index, buffer.as_mut_ptr().cast(), buffer.len());
        }
        let len = buffer.iter().position(|&byte| byte == 0).unwrap_or(0);
        String::from_utf8_lossy(&buffer[..len]).into_owned()
    }

    fn unpatched(&self) -> Vec<(u32, u32, i32, bool)> {
        let mut out = Vec::new();
        for index in 0..unsafe { oracle_unpatched_count(self.handle) } {
            let key = unsafe { oracle_unpatched_field(self.handle, index, 0) } as u32;
            let original = unsafe { oracle_unpatched_field(self.handle, index, 1) } as u32;
            let refs = unsafe { oracle_unpatched_field(self.handle, index, 2) } as i32;
            let dirty = unsafe { oracle_unpatched_field(self.handle, index, 3) } != 0;
            out.push((key, original, refs, dirty));
        }
        out.sort_unstable();
        out
    }

    fn decoder(&self, index: usize) -> [i64; 11] {
        std::array::from_fn(|field| unsafe {
            oracle_decoder_field(self.handle, index, field as c_int)
        })
    }

    fn hook(&self, index: usize) -> Option<[i64; 5]> {
        if unsafe { oracle_hook_present(self.handle, index) } == 0 {
            return None;
        }
        Some(std::array::from_fn(|field| unsafe {
            oracle_hook_field(self.handle, index, field as c_int)
        }))
    }

    fn dump_set(&self, index: usize) -> String {
        let mut out = String::new();
        let cheats = unsafe { oracle_cheat_count(self.handle, index) };
        for cheat in 0..cheats {
            let mut fields = [0i64; 8];
            for (field, value) in fields.iter_mut().enumerate() {
                *value = unsafe { oracle_cheat_field(self.handle, index, cheat, field as c_int) };
            }
            out.push_str(&format!(
                "C {} {} {} {} {} {} {} {}\n",
                fields[0],
                fields[1],
                fields[2],
                fields[3],
                fields[4],
                fields[5],
                fields[6],
                fields[7]
            ));
        }
        let patches = unsafe { oracle_patch_count(self.handle, index) };
        for patch in 0..patches {
            let mut fields = [0i64; 7];
            for (field, value) in fields.iter_mut().enumerate() {
                *value = unsafe { oracle_patch_field(self.handle, index, patch, field as c_int) };
            }
            out.push_str(&format!(
                "P {} {} {} {} {} {} {}\n",
                fields[0], fields[1], fields[2], fields[3], fields[4], fields[5], fields[6]
            ));
        }
        let lines = unsafe { oracle_line_count(self.handle, index) };
        for line in 0..lines {
            out.push_str(&format!("L {}\n", self.line(index, line)));
        }
        out.push_str(&format!("D {:?}\n", self.decoder(index)));
        out.push_str(&format!("H {:?}\n", self.hook(index)));
        out
    }

    fn line(&self, index: usize, line: usize) -> String {
        let mut buffer = [0u8; 512];
        unsafe {
            oracle_line_get(
                self.handle,
                index,
                line,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            );
        }
        let len = buffer.iter().position(|&byte| byte == 0).unwrap_or(0);
        String::from_utf8_lossy(&buffer[..len]).into_owned()
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_cheats_free(self.handle) };
    }
}

#[derive(Clone)]
struct TestHost {
    mem: Vec<u8>,
    save: Vec<u8>,
    breakpoints: Vec<(u32, i32, u32)>,
    cleared: Vec<(u32, i32, u32)>,
}

impl TestHost {
    fn new(memory: &[u8], save: &[u8]) -> Self {
        let mut mem = vec![0u8; MEMORY_SIZE];
        let len = memory.len().min(MEMORY_SIZE);
        mem[..len].copy_from_slice(&memory[..len]);
        let mut save_data = vec![0u8; MEMORY_SIZE];
        let len = save.len().min(MEMORY_SIZE);
        save_data[..len].copy_from_slice(&save[..len]);
        Self {
            mem,
            save: save_data,
            breakpoints: Vec::new(),
            cleared: Vec::new(),
        }
    }

    fn is_save(address: u32) -> bool {
        matches!(address >> 24, 0xE | 0xF)
    }

    fn index(address: u32) -> usize {
        address as usize & 0xFFFF
    }

    fn raw_index(address: u32, segment: i32) -> usize {
        address.wrapping_add((segment as u32).wrapping_mul(0x4001)) as usize & 0xFFFF
    }

    fn read_at(bytes: &[u8], address: u32, width: i32) -> i32 {
        let base = Self::index(address);
        match width {
            1 => i32::from(bytes[base]),
            2 => i32::from(bytes[base]) | (i32::from(bytes[(base + 1) & 0xFFFF]) << 8),
            4 => {
                let low = Self::read_at(bytes, address, 2) as u32;
                let high = Self::read_at(bytes, address.wrapping_add(2), 2) as u32;
                (low | (high << 16)) as i32
            }
            _ => 0,
        }
    }

    fn write_at(bytes: &mut [u8], address: u32, width: i32, value: i32) {
        let base = Self::index(address);
        match width {
            1 => bytes[base] = value as u8,
            2 => {
                bytes[base] = value as u8;
                bytes[(base + 1) & 0xFFFF] = (value >> 8) as u8;
            }
            4 => {
                Self::write_at(bytes, address, 2, value);
                Self::write_at(bytes, address.wrapping_add(2), 2, value >> 16);
            }
            _ => {}
        }
    }

    fn raw_read_at(&self, address: u32, segment: i32, width: i32) -> i32 {
        if Self::is_save(address) {
            Self::read_at(&self.save, address, width)
        } else {
            let index = Self::raw_index(address, segment);
            let byte = |offset: u32| i32::from(self.mem[(index + offset as usize) & 0xFFFF]);
            match width {
                1 => byte(0),
                2 => byte(0) | (byte(1) << 8),
                4 => byte(0) | (byte(1) << 8) | (byte(2) << 16) | (byte(3) << 24),
                _ => 0,
            }
        }
    }

    fn raw_write_at(&mut self, address: u32, segment: i32, width: i32, value: i32) {
        if Self::is_save(address) {
            Self::write_at(&mut self.save, address, width, value);
        } else {
            let index = Self::raw_index(address, segment);
            match width {
                1 => self.mem[index] = value as u8,
                2 => {
                    self.mem[index] = value as u8;
                    self.mem[(index + 1) & 0xFFFF] = (value >> 8) as u8;
                }
                4 => {
                    self.raw_write_at(address, segment, 2, value);
                    self.raw_write_at(address.wrapping_add(2), segment, 2, value >> 16);
                }
                _ => {}
            }
        }
    }
}

impl GbaCheatHost for TestHost {
    fn bus_read(&mut self, address: u32, width: i32) -> i32 {
        Self::read_at(&self.mem, address, width)
    }

    fn bus_write(&mut self, address: u32, width: i32, value: i32) {
        Self::write_at(&mut self.mem, address, width, value);
    }

    fn raw_read(&mut self, address: u32, segment: i32, width: i32) -> i32 {
        self.raw_read_at(address, segment, width)
    }

    fn raw_write(&mut self, address: u32, segment: i32, width: i32, value: i32) {
        self.raw_write_at(address, segment, width, value);
    }

    fn savedata_read(&mut self, address: u32, width: i32) -> i32 {
        Self::read_at(&self.save, address, width)
    }

    fn savedata_write(&mut self, address: u32, width: i32, value: i32) {
        Self::write_at(&mut self.save, address, width, value);
    }

    fn memory_block(&mut self, _address: u32) -> Option<MemoryBlock> {
        Some(MemoryBlock {
            start: 0,
            size: 0xFFFF_FFFF,
            max_segment: 4,
        })
    }

    fn set_breakpoint(&mut self, address: u32, mode: i32, opcode: &mut u32) {
        *opcode = 0xE120_0070 ^ address;
        self.breakpoints.push((address, mode, *opcode));
    }

    fn clear_breakpoint(&mut self, address: u32, mode: i32, opcode: u32) {
        self.cleared.push((address, mode, opcode));
    }
}

fn rust_set_dump(set: &GbaCheatSet) -> String {
    let mut out = String::new();
    for cheat in &set.data.list {
        out.push_str(&format!(
            "C {} {} {} {} {} {} {} {}\n",
            cheat.type_ as i32,
            cheat.width,
            cheat.address,
            cheat.operand,
            cheat.repeat,
            cheat.negative_repeat,
            cheat.address_offset,
            cheat.operand_offset
        ));
    }
    for patch in &set.data.rom_patches {
        out.push_str(&format!(
            "P {} {} {} {} {} {} {}\n",
            patch.address,
            patch.segment,
            patch.value,
            patch.width,
            i32::from(patch.applied),
            patch.check_value,
            i32::from(patch.check)
        ));
    }
    for line in &set.data.lines {
        out.push_str(&format!("L {line}\n"));
    }
    let decoder = &set.decoder;
    let incomplete_patch = i32::from(decoder.incomplete_patch.is_some());
    out.push_str(&format!(
        "D [{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}]\n",
        decoder.gsa_version,
        decoder.gsa_seeds[0],
        decoder.gsa_seeds[1],
        decoder.gsa_seeds[2],
        decoder.gsa_seeds[3],
        decoder.cb_rng_state,
        decoder.cb_master,
        decoder.remaining_addresses,
        decoder.incomplete_cheat as i64,
        incomplete_patch,
        decoder.current_block as i64
    ));
    let hook = decoder.hook.as_ref().map(|hook| {
        [
            i64::from(hook.address),
            i64::from(hook.mode),
            if hook.reentries.get() == 0 {
                0
            } else {
                i64::from(hook.patched_opcode.get())
            },
            hook.refs.get() as i64,
            hook.reentries.get() as i64,
        ]
    });
    out.push_str(&format!(
        "H {}\n",
        match hook {
            Some(fields) => format!(
                "Some([{}, {}, {}, {}, {}])",
                fields[0], fields[1], fields[2], fields[3], fields[4]
            ),
            None => "None".to_owned(),
        }
    ));
    out
}

fn rust_unpatched(device: &GbaCheatDevice) -> Vec<(u32, u32, i32, bool)> {
    let mut out: Vec<_> = device
        .unpatched_memory
        .iter()
        .map(|(&key, value)| (key, value.original_value, value.refs, value.dirty))
        .collect();
    out.sort_unstable();
    out
}

fn rust_dump(device: &GbaCheatDevice) -> String {
    let mut out = String::new();
    for set in &device.sets {
        out.push_str(&rust_set_dump(set));
    }
    out
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            self.next() as usize % max
        }
    }

    fn bool(&mut self) -> bool {
        self.next() & 1 != 0
    }
}

fn random_code(rng: &mut Rng, valid: bool) -> String {
    let hex = |rng: &mut Rng, digits: usize| -> String {
        (0..digits)
            .map(|_| {
                let value = rng.range(16);
                char::from_digit(value as u32, 16)
                    .unwrap()
                    .to_ascii_uppercase()
            })
            .collect()
    };
    if !valid {
        const ALPHABET: &[u8] = b"0123456789ABCDEFabcdef -:+XG[]=#!\t";
        let len = rng.range(26);
        return (0..len)
            .map(|_| ALPHABET[rng.range(ALPHABET.len())] as char)
            .collect();
    }
    match rng.range(6) {
        0 => format!("{} {}", hex(rng, 8), hex(rng, 8)),
        1 => format!("{} {}", hex(rng, 8), hex(rng, 4)),
        2 => {
            let digits = [2, 4, 6, 8][rng.range(4)];
            format!("{}:{}", hex(rng, 8), hex(rng, digits))
        }
        3 => format!("{}{}", hex(rng, 8), hex(rng, 8)),
        4 => format!("{}:{}", hex(rng, 8), hex(rng, 1)),
        _ => format!("{}:{}", hex(rng, 8), hex(rng, 3)),
    }
}

#[test]
fn single_line_parsing_matches_c() {
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    let oracle = Oracle::new(&[], &[]);
    for iteration in 0..6000 {
        let valid = rng.range(4) != 0;
        let line = random_code(&mut rng, valid);
        let type_ = if rng.range(3) == 0 {
            rng.range(8) as i32
        } else {
            rng.range(5) as i32
        };
        let c_index = oracle.create_set(None);
        let c_ok = oracle.add_line(c_index, &line, type_);
        let mut set = GbaCheatSet::new(None);
        let r_ok = set.add_line(&line, type_);
        assert_eq!(
            c_ok, r_ok,
            "accept mismatch iteration {iteration} line {line:?} type {type_}"
        );
        assert_eq!(
            oracle.dump_set(c_index),
            rust_set_dump(&set),
            "state mismatch iteration {iteration} line {line:?} type {type_}"
        );
        oracle.remove_set(c_index);
    }
}

fn random_directives(rng: &mut Rng) -> Vec<String> {
    let mut directives = Vec::new();
    for _ in 0..rng.range(4) {
        directives.push(
            match rng.range(6) {
                0 => "GSAv1",
                1 => "GSAv1 raw",
                2 => "PARv3",
                3 => "PARv3 raw",
                4 => "reset",
                _ => "unknown",
            }
            .to_owned(),
        );
    }
    directives
}

#[test]
fn multi_line_sequences_match_c() {
    let mut rng = Rng::new(0xDEAD_BEEF_CAFE_1234);
    for iteration in 0..600 {
        let oracle = Oracle::new(&[], &[]);
        let c_index = oracle.create_set(Some("seq"));
        let mut device = GbaCheatDevice::new();
        let mut host = TestHost::new(&[], &[]);
        device.add_set(&mut host, GbaCheatSet::new(Some("seq")));
        let directives = random_directives(&mut rng);
        oracle.parse_directives(c_index, &directives);
        device.sets[0].parse_directives(&directives);
        let mut lines = Vec::new();
        for _ in 0..rng.range(12) + 1 {
            let valid = rng.range(5) != 0;
            let line = random_code(&mut rng, valid);
            let type_ = rng.range(5) as i32;
            lines.push((line, type_));
        }
        for (line, type_) in &lines {
            let c_ok = oracle.add_line(c_index, line, *type_);
            let r_ok = device.sets[0].add_line(line, *type_);
            assert_eq!(
                c_ok, r_ok,
                "accept mismatch iteration {iteration} line {line:?} type {type_}"
            );
        }
        assert_eq!(
            oracle.dump_set(c_index),
            rust_set_dump(&device.sets[0]),
            "sequence mismatch iteration {iteration} lines {lines:?}"
        );
        oracle.remove_set(c_index);
        device.remove_set(&mut host, 0);
    }
}

#[test]
fn directives_and_copy_properties_match_c() {
    let mut rng = Rng::new(0x5555_AAAA_3333_CCCC);
    let oracle = Oracle::new(&[], &[]);
    let mut host = TestHost::new(&[], &[]);
    let mut device = GbaCheatDevice::new();
    let c_first = oracle.create_set(Some("first"));
    let first = device.add_set(&mut host, GbaCheatSet::new(Some("first")));
    for _ in 0..6 {
        let directives = random_directives(&mut rng);
        oracle.parse_directives(c_first, &directives);
        device.sets[first].parse_directives(&directives);
        assert_eq!(
            oracle.dump_directives(c_first),
            directives_string(&mut device.sets[first]),
            "directives {directives:?}"
        );
        assert_eq!(oracle.dump_set(c_first), rust_set_dump(&device.sets[first]));
    }

    for _ in 0..20 {
        let c_old = rng.range(oracle.sets());
        let old = rng.range(device.sets.len());
        let c_new = oracle.create_set(None);
        let new = device.add_set(&mut host, GbaCheatSet::new(None));
        oracle.copy_properties(c_new, c_old);
        device.copy_properties(new, old);
        assert_eq!(
            oracle.dump_set(c_new),
            rust_set_dump(&device.sets[new]),
            "copy {c_old} -> {c_new}"
        );
        assert_eq!(oracle.dump_set(c_old), rust_set_dump(&device.sets[old]));
    }
}

fn directives_string(set: &mut GbaCheatSet) -> String {
    let mut directives = Vec::new();
    set.dump_directives(&mut directives);
    directives.join("\n")
}

fn random_cheat(rng: &mut Rng) -> Cheat {
    let type_ = match rng.range(19) {
        0 => CheatType::Assign,
        1 => CheatType::AssignIndirect,
        2 => CheatType::And,
        3 => CheatType::Add,
        4 => CheatType::Sub,
        5 => CheatType::Or,
        6 => CheatType::IfEq,
        7 => CheatType::IfNe,
        8 => CheatType::IfLt,
        9 => CheatType::IfGt,
        10 => CheatType::IfLe,
        11 => CheatType::IfGe,
        12 => CheatType::IfUlt,
        13 => CheatType::IfUgt,
        14 => CheatType::IfAnd,
        15 => CheatType::IfLand,
        16 => CheatType::IfNand,
        17 => CheatType::IfButton,
        _ => CheatType::Never,
    };
    Cheat {
        type_,
        width: [0, 1, 2, 4][rng.range(4)],
        address: rng.next(),
        operand: rng.next(),
        repeat: rng.range(5) as u32,
        negative_repeat: rng.range(5) as u32,
        address_offset: rng.next() as i32,
        operand_offset: rng.next() as i32,
    }
}

fn random_patch(rng: &mut Rng, iteration: usize) -> CheatPatch {
    let address = match rng.range(4) {
        0 => 0x0E00_0000 | (rng.next() & 0xFFFF),
        1 => 0x0F00_0000 | (rng.next() & 0xFFFF),
        _ => rng.next(),
    };
    CheatPatch {
        address,
        segment: if rng.bool() { -1 } else { rng.range(4) as i32 },
        value: rng.next(),
        width: [1, 2, 4][rng.range(3)],
        applied: false,
        check_value: rng.next(),
        check: rng.bool() || iteration.is_multiple_of(3),
    }
}

#[test]
fn refresh_matches_c() {
    let mut rng = Rng::new(0xABCD_EF01_2345_6789);
    for iteration in 0..800 {
        let initial: Vec<u8> = (0..MEMORY_SIZE)
            .map(|i| (i * 7 + iteration) as u8)
            .collect();
        let initial_save: Vec<u8> = (0..MEMORY_SIZE)
            .map(|i| (i * 13 + iteration * 3) as u8)
            .collect();
        let oracle = Oracle::new(&initial, &initial_save);
        let mut device = GbaCheatDevice::new();
        let mut host = TestHost::new(&initial, &initial_save);
        let set_count = rng.range(4) + 1;
        let mut c_indices = Vec::new();
        for _ in 0..set_count {
            c_indices.push(oracle.create_set(None));
            device.add_set(&mut host, GbaCheatSet::new(None));
        }
        for (s, index) in c_indices.iter().enumerate() {
            let cheats = rng.range(12);
            for _ in 0..cheats {
                let cheat = random_cheat(&mut rng);
                oracle.add_cheat(*index, &cheat);
                device.sets[s].data.list.push(cheat);
            }
            let patches = rng.range(5);
            for p in 0..patches {
                let patch = random_patch(&mut rng, iteration + p);
                oracle.add_patch(*index, &patch);
                device.sets[s].data.rom_patches.push(patch);
            }
        }
        for step in 0..6 {
            let set = rng.range(set_count);
            if rng.range(5) == 0 {
                let enabled = device.sets[set].data.enabled;
                oracle.set_enabled(set, !enabled);
                device.set_enabled(set, !enabled);
            }
            let down = rng.bool();
            oracle.press_button(down);
            device.press_button(down);
            oracle.refresh(set);
            device.refresh(set, &mut host);
            assert_eq!(
                oracle.memory(),
                host.mem,
                "memory mismatch iteration {iteration} step {step} set {set}"
            );
            assert_eq!(
                oracle.savedata(),
                host.save,
                "save mismatch iteration {iteration} step {step} set {set}"
            );
            assert_eq!(
                oracle.unpatched(),
                rust_unpatched(&device),
                "patch table mismatch iteration {iteration} step {step} set {set}"
            );
            for (s, index) in c_indices.iter().enumerate() {
                assert_eq!(
                    oracle.dump_set(*index),
                    rust_set_dump(&device.sets[s]),
                    "set {s} mismatch iteration {iteration} step {step}"
                );
            }
            assert_eq!(
                oracle.hook(set),
                device.sets[set].decoder.hook.as_ref().map(|hook| {
                    [
                        i64::from(hook.address),
                        i64::from(hook.mode),
                        if hook.reentries.get() == 0 {
                            0
                        } else {
                            i64::from(hook.patched_opcode.get())
                        },
                        hook.refs.get() as i64,
                        hook.reentries.get() as i64,
                    ]
                }),
                "hook mismatch iteration {iteration} step {step}"
            );
        }
    }
}

#[test]
fn refresh_refcount_and_reenable_match_c() {
    let initial: Vec<u8> = (0..MEMORY_SIZE).map(|i| i as u8).collect();
    let oracle = Oracle::new(&initial, &[]);
    let mut device = GbaCheatDevice::new();
    let mut host = TestHost::new(&initial, &[]);
    let mut c_indices = Vec::new();
    for _ in 0..2 {
        c_indices.push(oracle.create_set(None));
        device.add_set(&mut host, GbaCheatSet::new(None));
    }
    for index in &c_indices {
        oracle.add_patch(
            *index,
            &CheatPatch {
                address: 0x0800_1230,
                segment: -1,
                value: 0xBEEF,
                width: 2,
                applied: false,
                check_value: 0,
                check: false,
            },
        );
    }
    for set in &mut device.sets {
        set.data.rom_patches.push(CheatPatch {
            address: 0x0800_1230,
            segment: -1,
            value: 0xBEEF,
            width: 2,
            applied: false,
            check_value: 0,
            check: false,
        });
    }
    for step in 0..12 {
        let set = step % 2;
        oracle.refresh(set);
        device.refresh(set, &mut host);
        assert_eq!(oracle.memory(), host.mem, "memory step {step}");
        assert_eq!(
            oracle.unpatched(),
            rust_unpatched(&device),
            "table step {step}"
        );
        if step % 3 == 2 {
            for index in &c_indices {
                oracle.set_enabled(*index, false);
            }
            for set in &mut device.sets {
                set.data.enabled = false;
            }
            for index in 0..2 {
                oracle.refresh(index);
                device.refresh(index, &mut host);
            }
            assert_eq!(oracle.memory(), initial, "original restored step {step}");
            assert_eq!(oracle.memory(), host.mem);
            for index in 0..c_indices.len() {
                oracle.set_enabled(index, true);
                device.set_enabled(index, true);
            }
        }
    }
}

#[test]
fn check_and_save_patches_match_c() {
    let initial: Vec<u8> = (0..MEMORY_SIZE).map(|i| (i * 5) as u8).collect();
    let mut initial_save = vec![0u8; MEMORY_SIZE];
    for (i, byte) in initial_save.iter_mut().enumerate() {
        *byte = (i * 0x1B) as u8;
    }
    let oracle = Oracle::new(&initial, &initial_save);
    let mut device = GbaCheatDevice::new();
    let mut host = TestHost::new(&initial, &initial_save);
    let c_index = oracle.create_set(None);
    device.add_set(&mut host, GbaCheatSet::new(None));

    let cases = [
        CheatPatch {
            address: 0x0E00_4000,
            segment: -1,
            value: 0x1234,
            width: 2,
            applied: false,
            check_value: u32::from(initial_save[0x4000]) | (u32::from(initial_save[0x4001]) << 8),
            check: true,
        },
        CheatPatch {
            address: 0x0F00_4010,
            segment: -1,
            value: 0x55,
            width: 1,
            applied: false,
            check_value: u32::from(initial_save[0x4010]),
            check: true,
        },
        CheatPatch {
            address: 0x0200_0020,
            segment: -1,
            value: 0xDEAD_BEEF,
            width: 4,
            applied: false,
            check_value: u32::from(initial[0x20])
                | (u32::from(initial[0x21]) << 8)
                | (u32::from(initial[0x22]) << 16)
                | (u32::from(initial[0x23]) << 24),
            check: true,
        },
    ];
    for patch in &cases {
        oracle.add_patch(c_index, patch);
        device.sets[0].data.rom_patches.push(*patch);
    }
    for step in 0..4 {
        oracle.refresh(c_index);
        device.refresh(0, &mut host);
        assert_eq!(oracle.memory(), host.mem, "memory step {step}");
        assert_eq!(oracle.savedata(), host.save, "save step {step}");
        assert_eq!(oracle.unpatched(), rust_unpatched(&device));
        assert_eq!(oracle.dump_set(c_index), rust_set_dump(&device.sets[0]));
        oracle.set_enabled(c_index, false);
        device.set_enabled(0, false);
        oracle.refresh(c_index);
        device.refresh(0, &mut host);
        assert_eq!(oracle.memory(), initial, "memory restore step {step}");
        assert_eq!(oracle.savedata(), initial_save, "save restore step {step}");
        oracle.set_enabled(c_index, true);
        device.set_enabled(0, true);
    }
}

#[test]
fn hook_lifecycle_matches_c() {
    let oracle = Oracle::new(&[], &[]);
    let mut device = GbaCheatDevice::new();
    let mut host = TestHost::new(&[], &[]);
    let c_index = oracle.create_set(Some("hook"));
    let index = device.add_set(&mut host, GbaCheatSet::new(Some("hook")));
    let raw = ["PARv3 raw".to_owned()];
    oracle.parse_directives(c_index, &raw);
    device.sets[index].parse_directives(&raw);
    assert!(oracle.add_line(c_index, "C4000000 00000000", 3));
    assert!(device.sets[index].add_line("C4000000 00000000", 3));
    // The hook is created after the set was added, so no breakpoint is live yet.
    assert_eq!(oracle.hook(c_index), Some([0x0800_0000, 1, 0, 1, 0]));
    assert_eq!(oracle.dump_set(c_index), rust_set_dump(&device.sets[index]));
    assert!(host.breakpoints.is_empty());

    for step in 0..3 {
        oracle.refresh(c_index);
        device.refresh(index, &mut host);
        assert_eq!(oracle.hook(c_index), device_hook(&device, index));
        assert_eq!(oracle.memory(), host.mem, "step {step}");
    }
    assert_eq!(host.breakpoints.len(), 1);
    assert_eq!(
        host.breakpoints[0],
        (0x0800_0000, 1, 0xE120_0070 ^ 0x0800_0000)
    );

    let c_copy = oracle.create_set(None);
    let copy = device.add_set(&mut host, GbaCheatSet::new(None));
    oracle.copy_properties(c_copy, c_index);
    device.copy_properties(copy, index);
    assert_eq!(oracle.dump_set(c_copy), rust_set_dump(&device.sets[copy]));
    assert_eq!(oracle.hook(c_copy).unwrap()[3], 2);
    assert_eq!(oracle.hook(c_copy).unwrap()[4], 1);

    oracle.remove_set(c_index);
    let removed = device.remove_set(&mut host, index).unwrap();
    drop(removed);
    let c_copy = c_copy - 1;
    let copy = copy - 1;
    assert_eq!(oracle.hook(c_copy).unwrap()[3], 1);
    assert_eq!(oracle.hook(c_copy), device_hook(&device, copy));
    assert_eq!(host.cleared.len(), 1);
    assert_eq!(oracle.hook(c_copy).unwrap()[4], 0);

    let c_again = oracle.create_set(None);
    let again = device.add_set(&mut host, GbaCheatSet::new(None));
    oracle.parse_directives(c_again, &raw);
    device.sets[again].parse_directives(&raw);
    assert!(oracle.add_line(c_again, "C4000000 00000000", 3));
    assert!(device.sets[again].add_line("C4000000 00000000", 3));
    assert!(!oracle.add_line(c_again, "C4000002 00000000", 3));
    assert!(!device.sets[again].add_line("C4000002 00000000", 3));
    oracle.set_enabled(c_again, false);
    device.set_enabled(again, false);
    oracle.refresh(c_again);
    device.refresh(again, &mut host);
    assert_eq!(oracle.hook(c_again), device_hook(&device, again));

    oracle.clear();
    device.clear();
    assert_eq!(oracle.sets(), 0);
    assert!(device.sets.is_empty());
    assert_eq!(rust_dump(&device), "");
}

fn device_hook(device: &GbaCheatDevice, index: usize) -> Option<[i64; 5]> {
    device.sets[index].decoder.hook.as_ref().map(|hook| {
        [
            i64::from(hook.address),
            i64::from(hook.mode),
            if hook.reentries.get() == 0 {
                0
            } else {
                i64::from(hook.patched_opcode.get())
            },
            hook.refs.get() as i64,
            hook.reentries.get() as i64,
        ]
    })
}

fn encrypted(code: u32, value: u32, seeds: &[u32; 4]) -> (u32, u32) {
    let mut op1 = code;
    let mut op2 = value;
    let mut sum: u32 = 0;
    for _ in 0..32 {
        sum = sum.wrapping_add(0x9E37_79B9);
        op1 = op1.wrapping_add(
            (op2.wrapping_shl(4).wrapping_add(seeds[0]))
                ^ op2.wrapping_add(sum)
                ^ (op2.wrapping_shr(5).wrapping_add(seeds[1])),
        );
        op2 = op2.wrapping_add(
            (op1.wrapping_shl(4).wrapping_add(seeds[2]))
                ^ op1.wrapping_add(sum)
                ^ (op1.wrapping_shr(5).wrapping_add(seeds[3])),
        );
    }
    (op1, op2)
}

const GSA_SEEDS: [u32; 4] = [0x09F4_FBBD, 0x9681_884A, 0x3520_27E9, 0xF3DE_E5A7];
const PAR_SEEDS: [u32; 4] = [0x7AA9_648F, 0x7FAE_6994, 0xC0EF_AAD5, 0x4271_2C57];

fn compare_line(oracle: &Oracle, set: &mut GbaCheatSet, index: usize, line: &str, type_: i32) {
    let c_ok = oracle.add_line(index, line, type_);
    let r_ok = set.add_line(line, type_);
    assert_eq!(c_ok, r_ok, "accept mismatch line {line:?} type {type_}");
    assert_eq!(
        oracle.dump_set(index),
        rust_set_dump(set),
        "state mismatch line {line:?} type {type_}"
    );
}

#[test]
fn raw_decrypt_paths_match_c() {
    let oracle = Oracle::new(&[], &[]);
    let c_index = oracle.create_set(None);
    let mut set = GbaCheatSet::new(None);
    let gsa_raw = ["GSAv1 raw".to_owned()];
    oracle.parse_directives(c_index, &gsa_raw);
    set.parse_directives(&gsa_raw);
    let gsa_lines = [
        "00000000 000000DE", // reseed
        "00000001 00000000", // assign 1
        "10000002 00001234", // assign 2
        "20000003 00000000", // assign 4
        "30000002 00000004", // assign list start
        "02000010 02000011", // list continuation
        "02000012 02000013",
        "60000001 12345678", // patch
        "80000000 00000000", // button unsupported
        "80100010 000000AB", // button 1
        "80200011 0000ABCD", // button 2
        "D0000010 00010005", // if eq
        "E0000010 00020005", // if range
        "F0000010 00000000", // hook
        "F0000011 00000000", // second hook rejected
        "70000000 00000000", // invalid type
        "00000000 00000000",
    ];
    for line in gsa_lines {
        compare_line(&oracle, &mut set, c_index, line, 2);
    }

    let par_raw = ["PARv3 raw".to_owned()];
    let c_par = oracle.create_set(None);
    let mut par = GbaCheatSet::new(None);
    oracle.parse_directives(c_par, &par_raw);
    par.parse_directives(&par_raw);
    let par_lines = [
        "00000000 18000010", // patch 1 with pending value
        "87654321 00000000", // pending patch value
        "00000000 80000020", // fill 1
        "00000001 00000000",
        "00000000 82000021", // fill 2
        "00000002 00000000",
        "00000000 84000022", // fill 4
        "00000004 00000000",
        "00000000 10000010", // button 1
        "00000001 00000000",
        "00000000 12000011", // button 2
        "00000002 00000000",
        "00000000 14000012", // button 4
        "00000003 00000000",
        "00000000 08000000", // slowdown
        "00000000 40000000", // endif without block
        "00000000 60000000", // else without block
        "DEADFACE 00001234", // reseed
        "C4000010 00000000", // hook
        "C4000011 00000000", // second hook rejected
        "001DC0DE 00000000",
        "04000010 00001234", // assign 1
        "02000011 00000001", // assign 1 with repeat
        "44000012 00010000", // indirect 2
        "84000013 00000005", // add 4
        "48000014 00000000", // condition eq, next two
        "88000015 00000001", // condition lt, block
        "08000016 00000001", // assignment inside block
        "00000000 40000000", // endif
        "00000000 60000000", // else
        "08000017 00000001",
        "00000000 40000000",
        "00000000 00000000",
    ];
    for line in par_lines {
        compare_line(&oracle, &mut par, c_par, line, 3);
    }

    // CodeBreaker master/seed and a few encrypted operations.
    let c_cb = oracle.create_set(None);
    let mut cb = GbaCheatSet::new(None);
    for line in ["90000000 00000123", "20000010 1234", "30000011 5678"] {
        compare_line(&oracle, &mut cb, c_cb, line, 1);
    }

    // Raw CodeBreaker: fill, fill list, special key condition and arithmetic.
    let c_cb_raw = oracle.create_set(None);
    let mut cb_raw = GbaCheatSet::new(None);
    let cb_lines = [
        "40000000 0002", // fill
        "00000010 0003", // fill parameters
        "50000001 0003", // fill list with three addresses
        "00000020 0021",
        "00000022 0023",
        "D0000020 1234", // key input condition
        "60000002 1234", // and
        "20000010 1234", // or
        "80000011 5678", // assign
        "00000012 0000", // repeat/offsets
        "90000000 0001", // reseed
        "A0000001 1234",
        "B0000001 1234",
        "C0000001 1234",
        "E0000001 1234",
        "F0000001 1234",
        "00000000 0000", // game id
        "10000000 0000", // hook
    ];
    for line in cb_lines {
        compare_line(&oracle, &mut cb_raw, c_cb_raw, line, 1);
    }

    // VBA lines in each accepted width, including ROM and save-media patches.
    let c_vba = oracle.create_set(None);
    let mut vba = GbaCheatSet::new(None);
    let vba_lines = [
        "02000000:01",
        "02000001:1234",
        "08000000:5678ABCD",
        "0E000000:01",
        "0F000001:0102",
        "08000002:010203", // width 3 is rejected
        "08000003:",       // width 0 is rejected
        "04XY0000:01",     // bad hex
    ];
    for line in vba_lines {
        compare_line(&oracle, &mut vba, c_vba, line, 4);
    }
}

#[test]
fn autodetect_encrypted_paths_match_c() {
    let oracle = Oracle::new(&[], &[]);
    let mut rng = Rng::new(0x0FED_CBA9_8765_4321);
    for iteration in 0..400 {
        let c_index = oracle.create_set(None);
        let mut set = GbaCheatSet::new(None);
        for _ in 0..6 {
            let address = 0x0200_0000 | (rng.next() & 0x00FF_FFFE);
            let value = rng.next();
            let (op1, op2) = if iteration % 2 == 0 {
                encrypted(address, value, &GSA_SEEDS)
            } else {
                encrypted(address, value, &PAR_SEEDS)
            };
            let line = format!("{op1:08X} {op2:08X}");
            compare_line(&oracle, &mut set, c_index, &line, 0);
            let raw = format!("{address:08X} {value:08X}");
            compare_line(&oracle, &mut set, c_index, &raw, 0);
        }
        oracle.remove_set(c_index);
    }
}

#[test]
fn format_specific_encrypted_paths_match_c() {
    let oracle = Oracle::new(&[], &[]);
    let mut rng = Rng::new(0x2468_ACE0_1357_9BDF);
    for (type_, seeds) in [(2, GSA_SEEDS), (3, PAR_SEEDS)] {
        let c_index = oracle.create_set(None);
        let mut set = GbaCheatSet::new(None);
        for _ in 0..40 {
            let op1 = 0x0200_0000 | (rng.next() & 0x00FF_FFF0);
            let op2 = rng.next();
            let (encrypted1, encrypted2) = encrypted(op1, op2, &seeds);
            let line = format!("{encrypted1:08X} {encrypted2:08X}");
            compare_line(&oracle, &mut set, c_index, &line, type_);
        }
        oracle.remove_set(c_index);
    }
}

#[test]
fn opcode_level_parsing_matches_c() {
    let oracle = Oracle::new(&[], &[]);
    let mut rng = Rng::new(0x0BAD_F00D_DEAD_BEEF);
    for iteration in 0..300 {
        let c_index = oracle.create_set(None);
        let mut set = GbaCheatSet::new(None);
        let version = iteration % 5;
        oracle.set_version(c_index, version);
        set.set_game_shark_version(version);
        for _ in 0..20 {
            let kind = rng.range(4);
            let op1 = rng.next();
            let op2 = rng.next();
            let (c_ok, r_ok) = match kind {
                0 => {
                    let op2 = op2 as u16;
                    (
                        oracle.add_codebreaker(c_index, op1, op2),
                        set.add_code_breaker(op1, op2),
                    )
                }
                1 => (
                    oracle.add_gameshark(c_index, op1, op2),
                    set.add_game_shark(op1, op2),
                ),
                2 => (
                    oracle.add_par(c_index, op1, op2),
                    set.add_pro_action_replay(op1, op2),
                ),
                _ => {
                    let width = [1, 2, 4, 3, 0][rng.range(5)];
                    let digits = width * 2;
                    let mask = if digits >= 8 {
                        u32::MAX
                    } else {
                        (1u32 << (digits * 4)) - 1
                    };
                    let line = format!("{:08X}:{:0width$X}", op1, op2 & mask, width = digits);
                    (oracle.add_vba(c_index, &line), set.add_vba_line(&line))
                }
            };
            assert_eq!(
                c_ok, r_ok,
                "accept mismatch iteration {iteration} kind {kind} op1 {op1:08X} op2 {op2:08X}"
            );
            assert_eq!(
                oracle.dump_set(c_index),
                rust_set_dump(&set),
                "state mismatch iteration {iteration} kind {kind} op1 {op1:08X} op2 {op2:08X}"
            );
        }
        oracle.remove_set(c_index);
    }
}

#[test]
fn address_and_probability_match_c() {
    let mut rng = Rng::new(0x1357_9BDF_2468_ACE0);
    for _ in 0..20000 {
        let address = rng.next();
        assert_eq!(
            unsafe { oracle_address_is_real(address) },
            gba_cheats::address_is_real(address)
        );
        let op1 = rng.next();
        let op2 = rng.next();
        assert_eq!(
            unsafe { oracle_gameshark_probability(op1, op2) },
            gba_cheats::game_shark_probability(op1, op2)
        );
        assert_eq!(
            unsafe { oracle_par_probability(op1, op2) },
            gba_cheats::par_probability(op1, op2)
        );
    }
    for address in [
        0,
        0x0100_0000,
        0x0200_0000,
        0x0204_0000,
        0x0204_0001,
        0x0300_0000,
        0x0300_8000,
        0x0300_8001,
        0x0400_0000,
        0x0400_0400,
        0x0500_0000,
        0x0600_0000,
        0x0601_8000,
        0x0700_0000,
        0x0800_0000,
        0x0D00_0000,
        0x0E00_0000,
        0x0E01_0000,
        0x0F00_0000,
        0xFF00_0000,
    ] {
        assert_eq!(
            unsafe { oracle_address_is_real(address) },
            gba_cheats::address_is_real(address)
        );
    }
}
