//! Differential tests against the C cheat device, GBA/GB parsers and file parsers.

use std::ffi::{CString, c_char, c_int, c_void};
use std::ptr;

use cheats::{Cheat, CheatDevice, CheatPatch, CheatType, Memory, MemoryBlock, gb, gba};

#[allow(clippy::too_many_arguments)]
unsafe extern "C" {
    fn oracle_cheats_new(platform: c_int, memory: *const c_void, size: usize) -> *mut c_void;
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
    fn oracle_set_enabled(oracle: *mut c_void, index: usize, enabled: c_int);
    fn oracle_set_enabled_value(oracle: *mut c_void, index: usize) -> c_int;
    fn oracle_set_name(
        oracle: *mut c_void,
        index: usize,
        out: *mut c_char,
        capacity: usize,
    ) -> c_int;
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
    fn oracle_parse_file(oracle: *mut c_void, data: *const c_void, size: usize) -> c_int;
    fn oracle_parse_libretro(oracle: *mut c_void, data: *const c_void, size: usize) -> c_int;
    fn oracle_parse_ezf(oracle: *mut c_void, data: *const c_void, size: usize) -> c_int;
    fn oracle_save_file(oracle: *mut c_void, output: *mut c_void, capacity: usize) -> c_int;
    fn oracle_refresh(oracle: *mut c_void, index: usize);
    fn oracle_press_button(oracle: *mut c_void, down: c_int);
    fn oracle_memory(oracle: *mut c_void, output: *mut c_void, size: usize);
}

const MEMORY_SIZE: usize = 0x10000;

struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    fn new(platform: i32, memory: &[u8]) -> Self {
        let handle = unsafe {
            oracle_cheats_new(
                platform,
                memory.as_ptr().cast(),
                memory.len().min(MEMORY_SIZE),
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
        unsafe {
            oracle_memory(self.handle, memory.as_mut_ptr().cast(), memory.len());
        }
        memory
    }

    fn parse_file(&self, data: &[u8]) -> bool {
        unsafe { oracle_parse_file(self.handle, data.as_ptr().cast(), data.len()) != 0 }
    }

    fn parse_libretro(&self, data: &[u8]) -> bool {
        unsafe { oracle_parse_libretro(self.handle, data.as_ptr().cast(), data.len()) != 0 }
    }

    fn parse_ezf(&self, data: &[u8]) -> bool {
        unsafe { oracle_parse_ezf(self.handle, data.as_ptr().cast(), data.len()) != 0 }
    }

    fn save(&self) -> Vec<u8> {
        let mut output = vec![0u8; 0x10000];
        let size =
            unsafe { oracle_save_file(self.handle, output.as_mut_ptr().cast(), output.len()) };
        output.truncate(usize::try_from(size).unwrap());
        output
    }

    fn set_name(&self, index: usize) -> String {
        let mut buffer = [0u8; 512];
        unsafe {
            oracle_set_name(self.handle, index, buffer.as_mut_ptr().cast(), buffer.len());
        }
        let len = buffer.iter().position(|&byte| byte == 0).unwrap_or(0);
        String::from_utf8_lossy(&buffer[..len]).into_owned()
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

    fn dump_set(&self, index: usize) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "name={}\nenabled={}\n",
            self.set_name(index),
            unsafe { oracle_set_enabled_value(self.handle, index) }
        ));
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
        out
    }

    fn dump(&self) -> String {
        let mut out = String::new();
        for index in 0..self.sets() {
            out.push_str(&self.dump_set(index));
        }
        out
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_cheats_free(self.handle) };
    }
}

#[derive(Clone)]
struct FakeMemory {
    mem: Vec<u8>,
}

impl FakeMemory {
    fn new(memory: &[u8]) -> Self {
        let mut mem = vec![0u8; MEMORY_SIZE];
        let len = memory.len().min(MEMORY_SIZE);
        mem[..len].copy_from_slice(&memory[..len]);
        Self { mem }
    }

    fn index(address: u32) -> usize {
        address as usize & 0xFFFF
    }

    fn raw_index(address: u32, segment: i32) -> usize {
        address.wrapping_add((segment as u32).wrapping_mul(0x4001)) as usize & 0xFFFF
    }

    fn read8_at(&self, address: u32) -> u8 {
        self.mem[Self::index(address)]
    }

    fn read16_at(&self, address: u32) -> u16 {
        u16::from(self.read8_at(address)) | (u16::from(self.read8_at(address.wrapping_add(1))) << 8)
    }

    fn read32_at(&self, address: u32) -> u32 {
        u32::from(self.read16_at(address))
            | (u32::from(self.read16_at(address.wrapping_add(2))) << 16)
    }

    fn write8_at(&mut self, address: u32, value: u8) {
        let index = Self::index(address);
        self.mem[index] = value;
    }

    fn write16_at(&mut self, address: u32, value: u16) {
        self.write8_at(address, value as u8);
        self.write8_at(address.wrapping_add(1), (value >> 8) as u8);
    }

    fn write32_at(&mut self, address: u32, value: u32) {
        self.write16_at(address, value as u16);
        self.write16_at(address.wrapping_add(2), (value >> 16) as u16);
    }
}

impl Memory for FakeMemory {
    fn read8(&mut self, address: u32) -> u8 {
        self.read8_at(address)
    }

    fn read16(&mut self, address: u32) -> u16 {
        self.read16_at(address)
    }

    fn read32(&mut self, address: u32) -> u32 {
        self.read32_at(address)
    }

    fn write8(&mut self, address: u32, value: u8) {
        self.write8_at(address, value);
    }

    fn write16(&mut self, address: u32, value: u16) {
        self.write16_at(address, value);
    }

    fn write32(&mut self, address: u32, value: u32) {
        self.write32_at(address, value);
    }

    fn raw_read8(&mut self, address: u32, segment: i32) -> u8 {
        self.mem[Self::raw_index(address, segment)]
    }

    fn raw_read16(&mut self, address: u32, segment: i32) -> u16 {
        u16::from(self.mem[Self::raw_index(address, segment)])
            | (u16::from(self.mem[Self::raw_index(address.wrapping_add(1), segment)]) << 8)
    }

    fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        u32::from(self.raw_read16(address, segment))
            | (u32::from(self.raw_read16(address.wrapping_add(2), segment)) << 16)
    }

    fn raw_write8(&mut self, address: u32, segment: i32, value: u8) {
        let index = Self::raw_index(address, segment);
        self.mem[index] = value;
    }

    fn raw_write16(&mut self, address: u32, segment: i32, value: u16) {
        self.raw_write8(address, segment, value as u8);
        self.raw_write8(address.wrapping_add(1), segment, (value >> 8) as u8);
    }

    fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        self.raw_write16(address, segment, value as u16);
        self.raw_write16(address.wrapping_add(2), segment, (value >> 16) as u16);
    }

    fn memory_block(&mut self, _address: u32) -> Option<MemoryBlock> {
        Some(MemoryBlock {
            start: 0,
            size: 0xFFFF_FFFF,
            max_segment: 4,
        })
    }
}

#[derive(Clone)]
struct TestFile {
    data: Vec<u8>,
    position: usize,
    output: Vec<u8>,
}

impl TestFile {
    fn new(data: &[u8]) -> Self {
        Self {
            data: data.to_vec(),
            position: 0,
            output: Vec::new(),
        }
    }
}

impl cheats::CheatFile for TestFile {
    fn read_line(&mut self, buffer: &mut [u8]) -> isize {
        let mut count = 0;
        while count + 1 < buffer.len() {
            if self.position >= self.data.len() {
                break;
            }
            let byte = self.data[self.position];
            self.position += 1;
            buffer[count] = byte;
            count += 1;
            if byte == b'\n' {
                break;
            }
        }
        buffer[count] = 0;
        count as isize
    }

    fn write(&mut self, data: &[u8]) {
        self.output.extend_from_slice(data);
    }

    fn seek_start(&mut self) {
        self.position = 0;
    }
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

fn rust_set_dump(device: &CheatDevice, index: usize) -> String {
    let set = &device.sets[index];
    let mut out = String::new();
    out.push_str(&format!(
        "name={}\nenabled={}\n",
        set.data.name.as_deref().unwrap_or(""),
        i32::from(set.data.enabled)
    ));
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
    out
}

fn rust_dump(device: &CheatDevice) -> String {
    let mut out = String::new();
    for index in 0..device.sets.len() {
        out.push_str(&rust_set_dump(device, index));
    }
    out
}

fn checksum_dump(dump: &str) -> String {
    // Parse/save comparisons ignore the offset fields: the C vectors only zero-initialize their
    // first four entries, and the format parsers leave the offsets unset. The fill-list
    // continuation entries likewise leave `negativeRepeat` unset, so it is only compared while
    // the cheat still lives in the zeroed part of the C vector.
    let mut out = String::new();
    let mut cheat_index = 0;
    for line in dump.lines() {
        if let Some(rest) = line.strip_prefix("C ") {
            let fields: Vec<&str> = rest.split(' ').collect();
            let negative_repeat = if cheat_index < 4 { fields[5] } else { "0" };
            out.push_str(&format!(
                "C {} {} {} {} {} {}\n",
                fields[0], fields[1], fields[2], fields[3], fields[4], negative_repeat
            ));
            cheat_index += 1;
        } else {
            if line.starts_with("name=") {
                cheat_index = 0;
            }
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn random_code(rng: &mut Rng, platform: i32, valid: bool) -> String {
    if !valid {
        const ALPHABET: &[u8] = b"0123456789ABCDEFabcdef -:+XG[]=#!\t";
        let len = rng.range(26);
        return (0..len)
            .map(|_| ALPHABET[rng.range(ALPHABET.len())] as char)
            .collect();
    }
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
    if platform == 1 {
        match rng.range(6) {
            0 => format!("{} {}", hex(rng, 8), hex(rng, 8)),
            1 => format!("{} {}", hex(rng, 8), hex(rng, 4)),
            2 => format!("{} {}", hex(rng, 8), hex(rng, 8)),
            3 => {
                let digits = [2, 4, 6, 8][rng.range(4)];
                format!("{}:{}", hex(rng, 8), hex(rng, digits))
            }
            4 => format!("{}{}", hex(rng, 8), hex(rng, 8)),
            _ => format!("{}:{}", hex(rng, 8), hex(rng, 1)),
        }
    } else {
        match rng.range(6) {
            0 => hex(rng, 8),
            1 => format!("{}-{}-{}", hex(rng, 3), hex(rng, 3), hex(rng, 3)),
            2 => format!("{}-{}", hex(rng, 3), hex(rng, 3)),
            3 => format!("{}:{}", hex(rng, 4), hex(rng, 2)),
            4 => format!("{}{}", hex(rng, 4), hex(rng, 4)),
            _ => format!("{}{}-{}", hex(rng, 4), hex(rng, 2), hex(rng, 2)),
        }
    }
}

#[test]
fn gb_parser_matches_c() {
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    let oracle = Oracle::new(0, &[]);
    for iteration in 0..4000 {
        let valid = rng.range(4) != 0;
        let line = random_code(&mut rng, 0, valid);
        let type_ = if rng.range(3) == 0 {
            rng.range(8) as i32
        } else {
            rng.range(4) as i32
        };
        let c_index = oracle.create_set(None);
        let c_ok = oracle.add_line(c_index, &line, type_);
        let mut set = gb::new(None);
        let r_ok = set.add_line(&line, type_);
        assert_eq!(
            c_ok, r_ok,
            "accept mismatch iteration {iteration} line {line:?} type {type_}"
        );
        assert_eq!(
            checksum_dump(&oracle.dump_set(c_index)),
            checksum_dump(&format!(
                "name=\nenabled=1\n{}",
                set_dump_without_offsets(&set)
            )),
            "state mismatch iteration {iteration} line {line:?} type {type_}"
        );
        oracle.remove_set(c_index);
    }
}

fn set_dump_without_offsets(set: &cheats::CheatSet) -> String {
    let mut out = String::new();
    for cheat in &set.data.list {
        out.push_str(&format!(
            "C {} {} {} {} {} {}\n",
            cheat.type_ as i32,
            cheat.width,
            cheat.address,
            cheat.operand,
            cheat.repeat,
            cheat.negative_repeat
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
    out
}

#[test]
fn gba_parser_matches_c() {
    let mut rng = Rng::new(0x0FED_CBA9_8765_4321);
    let oracle = Oracle::new(1, &[]);
    for iteration in 0..4000 {
        let valid = rng.range(4) != 0;
        let line = random_code(&mut rng, 1, valid);
        let type_ = if rng.range(3) == 0 {
            rng.range(8) as i32
        } else {
            rng.range(5) as i32
        };
        let c_index = oracle.create_set(None);
        let c_ok = oracle.add_line(c_index, &line, type_);
        let mut set = gba::new(None);
        let r_ok = set.add_line(&line, type_);
        assert_eq!(
            c_ok, r_ok,
            "accept mismatch iteration {iteration} line {line:?} type {type_}"
        );
        assert_eq!(
            checksum_dump(&oracle.dump_set(c_index)),
            checksum_dump(&format!(
                "name=\nenabled=1\n{}",
                set_dump_without_offsets(&set)
            )),
            "state mismatch iteration {iteration} line {line:?} type {type_}"
        );
        oracle.remove_set(c_index);
    }
}

fn parser_sequences(platform: i32, rng: &mut Rng) -> Vec<(String, i32)> {
    if platform == 0 {
        let mut lines = Vec::new();
        for _ in 0..rng.range(8) + 1 {
            let valid = rng.range(5) != 0;
            lines.push((random_code(rng, 0, valid), rng.range(4) as i32));
        }
        lines
    } else {
        let mut lines = Vec::new();
        for _ in 0..rng.range(10) + 1 {
            let valid = rng.range(5) != 0;
            let line = random_code(rng, 1, valid);
            let type_ = rng.range(5) as i32;
            lines.push((line, type_));
        }
        lines
    }
}

#[test]
fn parser_sequences_match_c() {
    let mut rng = Rng::new(0xDEAD_BEEF_CAFE_1234);
    for platform in 0..2 {
        let oracle = Oracle::new(platform, &[]);
        for iteration in 0..250 {
            let c_index = oracle.create_set(None);
            let mut device = if platform == 1 {
                CheatDevice::gba()
            } else {
                CheatDevice::gb()
            };
            device.add_set(if platform == 1 {
                gba::new(None)
            } else {
                gb::new(None)
            });
            let lines = parser_sequences(platform, &mut rng);
            for (line, type_) in &lines {
                let c_ok = oracle.add_line(c_index, line, *type_);
                let r_ok = device.sets[0].add_line(line, *type_);
                assert_eq!(
                    c_ok, r_ok,
                    "accept mismatch platform {platform} line {line:?} type {type_}"
                );
            }
            assert_eq!(
                checksum_dump(&oracle.dump_set(c_index)),
                checksum_dump(&rust_set_dump(&device, 0)),
                "sequence mismatch platform {platform} iteration {iteration} lines {lines:?}"
            );
            oracle.remove_set(c_index);
        }
    }
}

#[test]
fn set_management_matches_c() {
    let mut rng = Rng::new(0x5555_AAAA_3333_CCCC);
    let oracle = Oracle::new(1, &[]);
    let mut device = CheatDevice::gba();
    for iteration in 0..500 {
        let operation = rng.range(6);
        match operation {
            0 | 1 => {
                let name = if rng.range(3) == 0 {
                    None
                } else {
                    Some(format!("set {iteration}"))
                };
                let index = oracle.create_set(name.as_deref());
                let rust_index = device.sets.len();
                device.add_set(gba::new(name.as_deref()));
                assert_eq!(index, rust_index);
            }
            2 => {
                let index = rng.range(oracle.sets().max(1));
                if index < oracle.sets() {
                    let line = random_code(&mut rng, 1, true);
                    let type_ = rng.range(5) as i32;
                    let c_ok = oracle.add_line(index, &line, type_);
                    let r_ok = device.sets[index].add_line(&line, type_);
                    assert_eq!(c_ok, r_ok);
                }
            }
            3 => {
                let index = rng.range(oracle.sets().max(1));
                if index < oracle.sets() {
                    let enabled = rng.bool();
                    oracle.set_enabled(index, enabled);
                    device.set_enabled(index, enabled);
                }
            }
            4 => {
                if oracle.sets() != 0 {
                    let index = rng.range(oracle.sets());
                    oracle.remove_set(index);
                    device.remove_set(index);
                }
            }
            _ => {
                if rng.range(5) == 0 {
                    oracle.clear();
                    device.clear();
                }
            }
        }
        assert_eq!(oracle.dump(), rust_dump(&device), "iteration {iteration}");
    }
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

fn random_patch(rng: &mut Rng) -> CheatPatch {
    CheatPatch {
        address: rng.next(),
        segment: if rng.bool() { -1 } else { rng.range(4) as i32 },
        value: rng.next(),
        width: [1, 2, 4][rng.range(3)],
        applied: false,
        check_value: rng.next(),
        check: rng.bool(),
    }
}

#[test]
fn refresh_matches_c() {
    let mut rng = Rng::new(0xABCD_EF01_2345_6789);
    for iteration in 0..600 {
        let initial: Vec<u8> = (0..MEMORY_SIZE)
            .map(|i| (i * 7 + iteration) as u8)
            .collect();
        let oracle = Oracle::new(1, &initial);
        let mut device = CheatDevice::gba();
        let set_count = rng.range(4) + 1;
        let mut c_indices = Vec::new();
        for _ in 0..set_count {
            let index = oracle.create_set(None);
            device.add_set(gba::new(None));
            c_indices.push(index);
        }
        for (s, index) in c_indices.iter().enumerate() {
            let cheats = rng.range(12);
            for _ in 0..cheats {
                let cheat = random_cheat(&mut rng);
                oracle.add_cheat(*index, &cheat);
                device.sets[s].data.list.push(cheat);
            }
            let patches = rng.range(4);
            for _ in 0..patches {
                let patch = random_patch(&mut rng);
                oracle.add_patch(*index, &patch);
                device.sets[s].data.rom_patches.push(patch);
            }
        }
        let mut memory = FakeMemory::new(&initial);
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
            device.refresh(set, &mut memory);
            assert_eq!(
                oracle.memory(),
                memory.mem,
                "memory mismatch iteration {iteration} step {step} set {set}"
            );
        }
    }
}

#[test]
fn refresh_repatches_after_reenable() {
    let initial: Vec<u8> = (0..MEMORY_SIZE).map(|i| i as u8).collect();
    let oracle = Oracle::new(0, &initial);
    let mut device = CheatDevice::gb();
    let index = oracle.create_set(None);
    device.add_set(gb::new(None));
    let patch = CheatPatch {
        address: 0x1234,
        segment: -1,
        value: 0x99,
        width: 1,
        applied: false,
        check_value: u32::from(initial[0x1234]),
        check: true,
    };
    oracle.add_patch(index, &patch);
    device.sets[0].data.rom_patches.push(patch);
    let mut memory = FakeMemory::new(&initial);
    for _ in 0..3 {
        oracle.refresh(index);
        device.refresh(0, &mut memory);
        assert_eq!(oracle.memory(), memory.mem);
        oracle.set_enabled(index, false);
        device.set_enabled(0, false);
        oracle.refresh(index);
        device.refresh(0, &mut memory);
        assert_eq!(oracle.memory(), memory.mem);
        assert_eq!(oracle.memory(), initial);
        oracle.set_enabled(index, true);
        device.set_enabled(0, true);
    }
}

fn compare_file_case(platform: i32, data: &[u8], kind: u8) {
    let oracle = Oracle::new(platform, &[]);
    let mut device = if platform == 1 {
        CheatDevice::gba()
    } else {
        CheatDevice::gb()
    };
    let (c_ok, r_ok) = match kind {
        1 => (
            oracle.parse_libretro(data),
            device.parse_libretro_file(&mut TestFile::new(data)),
        ),
        2 => (
            oracle.parse_ezf(data),
            device.parse_ezf_file(&mut TestFile::new(data)),
        ),
        _ => (
            oracle.parse_file(data),
            device.parse_file(&mut TestFile::new(data)),
        ),
    };
    assert_eq!(
        c_ok,
        r_ok,
        "parse result mismatch for {:?}",
        String::from_utf8_lossy(data)
    );
    assert_eq!(
        checksum_dump(&oracle.dump()),
        checksum_dump(&rust_dump(&device)),
        "state mismatch for {:?}",
        String::from_utf8_lossy(data)
    );
    let mut c_file = TestFile::new(&[]);
    assert!(device.save_file(&mut c_file));
    assert_eq!(
        oracle.save(),
        c_file.output,
        "save mismatch for {:?}",
        String::from_utf8_lossy(data)
    );
}

#[test]
fn generic_file_parse_and_save_matches_c() {
    let cases: &[&[u8]] = &[
        b"\n\n\n",
        b"# one\n01234567:01\n# two\n!disabled\n01234568:02\n",
        b"  # spaced name  \n  01234567:01\n",
        b"# with directives\n!GSAv1\n01234567 89ABCDEF\n!GSAv1 raw\n11111111 22222222\n",
        b"# a\n!reset\n!PARv3\n00000000 00000000\n# b\n",
        b"!disabled\n# disabled set\n01234567:01\n# enabled set\n!disabled\n01234568:02\n",
        b"# empty codes\nnot a code\n\n",
        b"# weird\n!unknown-directive\n01234567:01020304\n",
        b"# crlf\r\n01234567:01\r\n",
    ];
    for case in cases {
        compare_file_case(1, case, 0);
    }
    let gb_cases: &[&[u8]] = &[
        b"# gb\n0123:45\n",
        b"# gb game genie\n001-234-567\n",
        b"# gb gameshark\n01234567\n",
        b"# gb codebreaker\n0123-45\n",
    ];
    for case in gb_cases {
        compare_file_case(0, case, 0);
    }
}

#[test]
fn libretro_file_parse_and_save_matches_c() {
    let cases: &[&[u8]] = &[
        b"cheats = 1\ncheat0_desc = \"One\"\ncheat0_enable = true\ncheat0_code = \"AAAAAAAA:01\"\n",
        b"cheats = 2\ncheat0_desc = \"One\"\ncheat0_enable = true\ncheat0_code = \"AAAAAAAA:01+BBBBBBBB:02\"\ncheat1_desc = \"Two\"\ncheat1_enable = false\ncheat1_code = \"CCCCCCCC:03\"\n",
        b"cheats = 2\ncheat0_desc = \"Escaped \\\"name\\\"\"\ncheat0_enable = true\ncheat0_code = \"AAAAAAAA:01\"\n",
        b"cheats = 3\n",
        b"cheats = 1\ncheat0_enable = false\ncheat0_code = \"\"\n",
        b"cheats = 1\n",
        b"nope\n",
        b"cheats = 1001\n",
        b"cheats = 1\ncheat1_code = \"AAAAAAAA:01\"\n",
        b"cheats = 1\ncheatx_code = \"AAAAAAAA:01\"\n",
    ];
    for case in cases {
        let oracle = Oracle::new(1, &[]);
        let mut device = CheatDevice::gba();
        let c_ok = oracle.parse_libretro(case);
        let r_ok = device.parse_libretro_file(&mut TestFile::new(case));
        assert_eq!(c_ok, r_ok, "result for {:?}", String::from_utf8_lossy(case));
        assert_eq!(
            checksum_dump(&oracle.dump()),
            checksum_dump(&rust_dump(&device)),
            "state for {:?}",
            String::from_utf8_lossy(case)
        );
        let mut file = TestFile::new(&[]);
        assert!(device.save_file(&mut file));
        assert_eq!(
            oracle.save(),
            file.output,
            "save for {:?}",
            String::from_utf8_lossy(case)
        );
    }
}

#[test]
fn ezf_file_parse_and_save_matches_c() {
    let cases: &[&[u8]] = &[
        b"[GameInfo]\r\n",
        b"[Normal]\r\n[Cheat]\r\nON=0100,FF;0200,01;\r\n[GameInfo]\r\n",
        b"[Normal]\r\n[Cheat]\r\nOther=0100,FF\r\n[GameInfo]\r\n",
        b"[Normal]\r\n[Cheat]\r\nON=0100,FF,02,03;0300,04\r\n[GameInfo]\r\n",
        b"[Normal]\r\n[Cheat]\r\nON=0000,01;40000,02;\r\n[GameInfo]\r\n",
        b"[Normal]\r\n[Cheat]\r\nON=0100,100;\r\n[GameInfo]\r\n",
        b"[Normal]\r\n[Cheat]\r\nON=0100,FF;\r\n[GameInfo]",
        b"[Normal]\r\n[Cheat]\r\nON=0100,GG;\r\n[GameInfo]\r\n",
        b"[Normal]\r\n[Cheat]",
    ];
    for case in cases {
        compare_file_case(1, case, 2);
    }
}

#[test]
fn autosave_respects_flag() {
    let mut device = CheatDevice::gb();
    device.add_set(gb::new(Some("set")));
    let mut file = TestFile::new(&[]);
    device.autosave(&mut file);
    assert!(file.output.is_empty());

    device.autosave = true;
    device.autosave(&mut file);
    assert_eq!(file.output, b"# set\n");
}

#[test]
fn file_parse_dispatch_matches_c() {
    let data =
        b"cheats = 1\ncheat0_desc = \"Lib\"\ncheat0_enable = true\ncheat0_code = \"AAAAAAAA:01\"\n";
    compare_file_case(1, data, 0);
    let ezf = b"[GameInfo]\r\n[Normal]\r\n[Cheat]\r\nON=0100,FF;\r\n[GameInfo]\r\n";
    // A file whose first line already looks like EZF is dispatched by the generic parser.
    compare_file_case(1, ezf, 0);
}
