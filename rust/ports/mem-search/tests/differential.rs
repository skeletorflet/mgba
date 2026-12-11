//! Differential tests for the memory search against `src/core/mem-search.c`.

use std::ffi::{CString, c_void};

use mem_search::{
    Core, MemoryBlock, SearchOp, SearchParams, SearchResults, SearchType, search, search_repeat,
};

unsafe extern "C" {
    fn oracle_mem_search_new() -> *mut c_void;
    fn oracle_mem_search_free(handle: *mut c_void);
    fn oracle_mem_search_set_block_count(handle: *mut c_void, count: usize);
    fn oracle_mem_search_set_block(
        handle: *mut c_void,
        index: usize,
        start: u32,
        end: u32,
        flags: u32,
        data: *const u8,
        len: usize,
        present: i32,
    );
    fn oracle_mem_search_clear_results(handle: *mut c_void);
    fn oracle_mem_search_reset_results(handle: *mut c_void);
    fn oracle_mem_search_search(
        handle: *mut c_void,
        memory_flags: i32,
        type_: i32,
        op: i32,
        align: i32,
        width: i32,
        value_str: *const i8,
        value_int: i32,
        limit: usize,
        clear: i32,
    );
    fn oracle_mem_search_repeat(
        handle: *mut c_void,
        memory_flags: i32,
        type_: i32,
        op: i32,
        align: i32,
        width: i32,
        value_str: *const i8,
        value_int: i32,
    );
    fn oracle_mem_search_result_size(handle: *mut c_void) -> usize;
    fn oracle_mem_search_result_capacity(handle: *mut c_void) -> usize;
    fn oracle_mem_search_result_get(handle: *mut c_void, index: usize, out: *mut u32);
}

const ALPHABET: [u8; 6] = [0x00, 0x01, 0x10, 0x20, b'A', 0xFF];

struct Rng(u64);

impl Rng {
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

struct TestCore {
    blocks: Vec<MemoryBlock>,
    memory: Vec<Option<Vec<u8>>>,
}

impl TestCore {
    fn read_raw(&self, address: u32, bytes: usize) -> u32 {
        for (block, memory) in self.blocks.iter().zip(self.memory.iter()) {
            if address < block.start || address >= block.end {
                continue;
            }
            let Some(memory) = memory else {
                return 0;
            };
            let offset = (address - block.start) as usize;
            let mut buffer = [0u8; 4];
            if let Some(tail) = memory.get(offset..) {
                let count = tail.len().min(bytes);
                buffer[..count].copy_from_slice(&tail[..count]);
            }
            return u32::from_le_bytes(buffer);
        }
        0
    }
}

impl Core for TestCore {
    fn list_memory_blocks(&self) -> &[MemoryBlock] {
        &self.blocks
    }

    fn memory_block(&self, id: usize) -> Option<&[u8]> {
        self.memory.get(id).and_then(Option::as_deref)
    }

    fn raw_read8(&self, address: u32, _segment: i32) -> u32 {
        self.read_raw(address, 1)
    }

    fn raw_read16(&self, address: u32, _segment: i32) -> u32 {
        self.read_raw(address, 2)
    }

    fn raw_read32(&self, address: u32, _segment: i32) -> u32 {
        self.read_raw(address, 4)
    }
}

fn op_from(value: usize) -> SearchOp {
    [
        SearchOp::Equal,
        SearchOp::Greater,
        SearchOp::Less,
        SearchOp::Any,
        SearchOp::Delta,
        SearchOp::DeltaPositive,
        SearchOp::DeltaNegative,
        SearchOp::DeltaAny,
    ][value]
}

fn guess_string(rng: &mut Rng) -> String {
    match rng.range(14) {
        0 => String::new(),
        1 => "0".to_owned(),
        2 => "1".to_owned(),
        3 => "255".to_owned(),
        4 => "256".to_owned(),
        5 => "65536".to_owned(),
        6 => "65537".to_owned(),
        7 => "0x100".to_owned(),
        8 => "0xFFFF".to_owned(),
        9 => "0x10000".to_owned(),
        10 => "-1".to_owned(),
        11 => "000".to_owned(),
        12 => "12x".to_owned(),
        _ => " 42".to_owned(),
    }
}

fn pattern_string(rng: &mut Rng, len: usize) -> String {
    let mut bytes = Vec::with_capacity(len);
    for _ in 0..len {
        bytes.push(b"aA0 "[rng.range(4)]);
    }
    String::from_utf8(bytes).expect("ASCII pattern")
}

fn random_int_params(rng: &mut Rng, memory_flags: u32) -> SearchParams<'static> {
    let width = [1, 2, 4, 3][rng.range(4)];
    let align = match rng.range(4) {
        0 => -1,
        1 => width,
        2 => 1,
        _ => 2,
    };
    let value_int = match rng.range(9) {
        0 => 0,
        1 => 1,
        2 => -1,
        3 => i32::MIN,
        4 => i32::MAX,
        5 => 0x100,
        6 => 0x1_0000,
        _ => rng.next() as i32,
    };
    SearchParams {
        memory_flags,
        search_type: SearchType::Int,
        op: op_from(rng.range(8)),
        align,
        width,
        value_int,
        value_str: "",
    }
}

fn random_guess_params<'a>(rng: &mut Rng, memory_flags: u32, value: &'a str) -> SearchParams<'a> {
    SearchParams {
        memory_flags,
        search_type: SearchType::Guess,
        op: op_from(rng.range(8)),
        align: -1,
        width: [-1, 1, 2, 4][rng.range(4)],
        value_int: 0,
        value_str: value,
    }
}

fn random_string_params<'a>(memory_flags: u32, value: &'a str, len: usize) -> SearchParams<'a> {
    SearchParams {
        memory_flags,
        search_type: SearchType::String,
        op: SearchOp::Equal,
        align: -1,
        width: len as i32,
        value_int: 0,
        value_str: value,
    }
}

fn c_search(oracle: *mut c_void, params: &SearchParams<'_>, limit: usize, clear: bool) {
    let value = CString::new(params.value_str.as_bytes()).expect("no NUL in value");
    unsafe {
        oracle_mem_search_search(
            oracle,
            params.memory_flags as i32,
            params.search_type as i32,
            params.op as i32,
            params.align,
            params.width,
            value.as_ptr(),
            params.value_int,
            limit,
            i32::from(clear),
        );
    }
}

fn c_repeat(oracle: *mut c_void, params: &SearchParams<'_>) {
    let value = CString::new(params.value_str.as_bytes()).expect("no NUL in value");
    unsafe {
        oracle_mem_search_repeat(
            oracle,
            params.memory_flags as i32,
            params.search_type as i32,
            params.op as i32,
            params.align,
            params.width,
            value.as_ptr(),
            params.value_int,
        );
    }
}

fn compare(oracle: *mut c_void, results: &SearchResults, context: &str) {
    let c_size = unsafe { oracle_mem_search_result_size(oracle) };
    assert_eq!(results.len(), c_size, "{context}: result count");
    let c_capacity = unsafe { oracle_mem_search_result_capacity(oracle) };
    assert_eq!(results.capacity(), c_capacity, "{context}: capacity");
    for index in 0..c_size {
        let mut out = [0u32; 7];
        unsafe { oracle_mem_search_result_get(oracle, index, out.as_mut_ptr()) };
        let rust = &results.as_slice()[index];
        assert_eq!(rust.address, out[0], "{context}: address at {index}");
        assert_eq!(rust.segment, out[1] as i32, "{context}: segment at {index}");
        assert_eq!(
            rust.search_type as i32, out[4] as i32,
            "{context}: type at {index}"
        );
        assert_eq!(rust.width, out[5] as i32, "{context}: width at {index}");
        // The C original leaves the guess fields uninitialized for string
        // results, so only the fields it actually writes are compared.
        if rust.search_type != SearchType::String {
            assert_eq!(rust.guess_divisor, out[2], "{context}: divisor at {index}");
            assert_eq!(
                rust.guess_multiplier, out[3],
                "{context}: multiplier at {index}"
            );
            assert_eq!(
                rust.old_value, out[6] as i32,
                "{context}: old value at {index}"
            );
        }
    }
}

#[test]
fn search_matches_c() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut total_results = 0usize;
    for iteration in 0..2000 {
        let oracle = unsafe { oracle_mem_search_new() };
        assert!(!oracle.is_null());
        let block_count = 1 + rng.range(3);
        unsafe { oracle_mem_search_set_block_count(oracle, block_count) };

        let mut core = TestCore {
            blocks: Vec::with_capacity(block_count),
            memory: Vec::with_capacity(block_count),
        };
        let mut min_size = usize::MAX;
        for index in 0..block_count {
            let start = rng.range(0x1_0000) as u32;
            let logical = rng.range(65);
            min_size = min_size.min(logical);
            let end = start + logical as u32;
            let flags = [0u32, 1, 2, 3, 0x10, 0x20][rng.range(6)];
            let present = rng.range(8) != 0;
            let capacity = (logical + 8) & !3;
            let mut memory = vec![0u8; capacity];
            for byte in &mut memory[..logical] {
                *byte = ALPHABET[rng.range(ALPHABET.len())];
            }
            let pointer = if present {
                memory.as_ptr()
            } else {
                std::ptr::null()
            };
            unsafe {
                oracle_mem_search_set_block(
                    oracle,
                    index,
                    start,
                    end,
                    flags,
                    pointer,
                    logical,
                    i32::from(present),
                );
            }
            core.blocks.push(MemoryBlock {
                id: index,
                start,
                end,
                flags,
            });
            core.memory.push(if present { Some(memory) } else { None });
        }

        let kind = rng.range(10);
        let memory_flags = [0u32, 1, 2, 3, 0x10][rng.range(5)];
        let value_string;
        let params = if kind < 7 {
            random_int_params(&mut rng, memory_flags)
        } else if kind < 9 {
            value_string = guess_string(&mut rng);
            random_guess_params(&mut rng, memory_flags, &value_string)
        } else {
            let len = if min_size == usize::MAX {
                0
            } else {
                rng.range(min_size.min(6) + 1)
            };
            value_string = pattern_string(&mut rng, len);
            random_string_params(memory_flags, &value_string, len)
        };
        let limit = [0usize, 1, 2, 3, 4, 5, 8, 13, 64, 1000][rng.range(10)];

        let mut results = SearchResults::new();
        c_search(oracle, &params, limit, true);
        let found = search(&core, &params, &mut results, limit);
        assert_eq!(found, results.len(), "iteration {iteration}: found count");
        total_results += results.len();
        compare(oracle, &results, &format!("iteration {iteration}, initial"));

        if rng.range(3) != 0 {
            let repeat_value;
            let repeat = if rng.range(10) < 7 {
                let mut repeat = random_int_params(&mut rng, memory_flags);
                repeat.op = op_from(rng.range(8));
                repeat
            } else {
                repeat_value = guess_string(&mut rng);
                random_guess_params(&mut rng, memory_flags, &repeat_value)
            };
            c_repeat(oracle, &repeat);
            search_repeat(&core, &repeat, &mut results);
            compare(oracle, &results, &format!("iteration {iteration}, repeat"));
        }

        if rng.range(4) == 0 {
            let extra_value;
            let extra = if rng.bool() {
                random_int_params(&mut rng, memory_flags)
            } else {
                extra_value = guess_string(&mut rng);
                random_guess_params(&mut rng, memory_flags, &extra_value)
            };
            let extra_limit = [0usize, 1, 7, 1000][rng.range(4)];
            c_search(oracle, &extra, extra_limit, false);
            search(&core, &extra, &mut results, extra_limit);
            compare(oracle, &results, &format!("iteration {iteration}, append"));
        }

        unsafe { oracle_mem_search_free(oracle) };
    }
    assert!(
        total_results > 2_000,
        "only {total_results} matches generated"
    );
}

#[test]
fn clear_and_repeat_table() {
    // A hand-built case covering all operations, widths and the guess scaling
    // for both decimal and hex values.
    let logical = 64usize;
    let mut memory = vec![0u8; (logical + 8) & !3];
    for (index, byte) in memory[..logical].iter_mut().enumerate() {
        *byte = (index as u8).wrapping_mul(7).wrapping_add(3);
    }
    let oracle = unsafe { oracle_mem_search_new() };
    unsafe {
        oracle_mem_search_set_block_count(oracle, 1);
        oracle_mem_search_set_block(
            oracle,
            0,
            0x1000,
            0x1000 + logical as u32,
            3,
            memory.as_ptr(),
            logical,
            1,
        );
    }
    let core = TestCore {
        blocks: vec![MemoryBlock {
            id: 0,
            start: 0x1000,
            end: 0x1000 + logical as u32,
            flags: 3,
        }],
        memory: vec![Some(memory)],
    };

    for (width, align) in [
        (1, -1),
        (2, -1),
        (4, -1),
        (1, 1),
        (2, 2),
        (4, 4),
        (1, 2),
        (3, 3),
    ] {
        for op in 0..8 {
            for value in [0i32, 1, -1, 0x20, 0x41, i32::MIN, i32::MAX] {
                let params = SearchParams {
                    memory_flags: 3,
                    search_type: SearchType::Int,
                    op: op_from(op),
                    align,
                    width,
                    value_int: value,
                    value_str: "",
                };
                let mut results = SearchResults::new();
                unsafe { oracle_mem_search_reset_results(oracle) };
                c_search(oracle, &params, 0, true);
                search(&core, &params, &mut results, 0);
                compare(
                    oracle,
                    &results,
                    &format!("int width={width} align={align} op={op} value={value}"),
                );

                let repeat = SearchParams {
                    op: op_from((op + 3) % 8),
                    ..params
                };
                c_repeat(oracle, &repeat);
                search_repeat(&core, &repeat, &mut results);
                compare(
                    oracle,
                    &results,
                    &format!("repeat width={width} align={align} op={op} value={value}"),
                );
            }
        }
    }

    for value in [
        "0",
        "255",
        "256",
        "65536",
        "65537",
        "1000",
        "0x100",
        "0xFFFF",
        "-1",
        "-1000",
        "-0x100",
        "0x1000",
        "1000000",
        "12x",
        "",
        "0x",
        "0X10",
        "  42",
        "+5",
        "-0x10",
        "  ",
        "9223372036854775808",
        "-9223372036854775809",
        "ffffffffffffffffff",
        "abc",
        "0xg",
        "10 ",
        "0010",
    ] {
        for width in [-1, 1, 2, 4] {
            for op in 0..8 {
                let params = SearchParams {
                    memory_flags: 3,
                    search_type: SearchType::Guess,
                    op: op_from(op),
                    align: -1,
                    width,
                    value_int: 0,
                    value_str: value,
                };
                let mut results = SearchResults::new();
                unsafe { oracle_mem_search_reset_results(oracle) };
                c_search(oracle, &params, 0, true);
                search(&core, &params, &mut results, 0);
                compare(
                    oracle,
                    &results,
                    &format!("guess value={value:?} width={width} op={op}"),
                );

                c_repeat(oracle, &params);
                search_repeat(&core, &params, &mut results);
                compare(
                    oracle,
                    &results,
                    &format!("guess repeat value={value:?} width={width} op={op}"),
                );
            }
        }
    }

    for len in 0..=4usize {
        let value = &"aA0 "[..len];
        let params = SearchParams {
            memory_flags: 3,
            search_type: SearchType::String,
            op: SearchOp::Equal,
            align: -1,
            width: len as i32,
            value_int: 0,
            value_str: value,
        };
        let mut results = SearchResults::new();
        unsafe { oracle_mem_search_reset_results(oracle) };
        c_search(oracle, &params, 0, true);
        search(&core, &params, &mut results, 0);
        compare(oracle, &results, &format!("string len={len}"));

        results.clear();
        unsafe { oracle_mem_search_clear_results(oracle) };
        c_search(oracle, &params, 0, false);
        search(&core, &params, &mut results, 0);
        compare(oracle, &results, &format!("string clear len={len}"));
    }

    unsafe { oracle_mem_search_free(oracle) };
}
