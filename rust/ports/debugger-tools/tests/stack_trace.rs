//! Differential tests for stack traces against `src/debugger/stack-trace.c`.

use std::ffi::{CString, c_char, c_void};

use debugger_tools::stack_trace::StackTrace;
use debugger_tools::symbols::SymbolTable;

unsafe extern "C" {
    fn oracle_symbols_new() -> *mut c_void;
    fn oracle_symbols_free(handle: *mut c_void);
    fn oracle_symbols_add(handle: *mut c_void, name: *const c_char, value: i32, segment: i32);

    fn oracle_stack_new(registers_size: usize) -> *mut c_void;
    fn oracle_stack_free(handle: *mut c_void);
    fn oracle_stack_set_formatter(handle: *mut c_void, enabled: i32);
    fn oracle_stack_depth(handle: *mut c_void) -> usize;
    fn oracle_stack_push(handle: *mut c_void, pc: u32, dest_address: u32, sp: u32, regs: *const u8);
    fn oracle_stack_push_segmented(
        handle: *mut c_void,
        pc_segment: i32,
        pc: u32,
        dest_segment: i32,
        dest_address: u32,
        sp_segment: i32,
        sp: u32,
        regs: *const u8,
    );
    fn oracle_stack_pop(handle: *mut c_void);
    fn oracle_stack_clear(handle: *mut c_void);
    fn oracle_stack_frame(
        handle: *mut c_void,
        frame: u32,
        fields: *mut u32,
        regs: *mut u8,
        regs_capacity: usize,
    ) -> i32;
    fn oracle_stack_format(
        handle: *mut c_void,
        symbols: *mut c_void,
        frame: u32,
        out: *mut c_char,
        length: *mut usize,
    );
}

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
}

struct Fixture {
    oracle_stack: *mut c_void,
    oracle_symbols: *mut c_void,
    rust_stack: StackTrace,
    rust_symbols: SymbolTable,
    registers_size: usize,
    rng: Rng,
}

impl Fixture {
    fn new(registers_size: usize, seed: u64) -> Self {
        let mut fixture = Self {
            oracle_stack: unsafe { oracle_stack_new(registers_size) },
            oracle_symbols: unsafe { oracle_symbols_new() },
            rust_stack: StackTrace::new(registers_size),
            rust_symbols: SymbolTable::new(),
            registers_size,
            rng: Rng(seed),
        };
        for (name, address, segment) in [
            (b"main".as_slice(), 0x100u32, -1i32),
            (b"helper".as_slice(), 0x200, -1),
            (b"segfn".as_slice(), 0x300, 1),
            (b"other".as_slice(), 0x400, 0),
            (b"%s".as_slice(), 0x500, -1),
        ] {
            let c_name = CString::new(name).unwrap();
            unsafe {
                oracle_symbols_add(
                    fixture.oracle_symbols,
                    c_name.as_ptr(),
                    address as i32,
                    segment,
                );
            }
            fixture
                .rust_symbols
                .add_bytes(name, address as i32, segment);
        }
        fixture
    }

    fn set_formatter(&mut self, enabled: bool) {
        unsafe { oracle_stack_set_formatter(self.oracle_stack, i32::from(enabled)) };
        self.rust_stack.format_registers = if enabled {
            Some(Box::new(|frame| {
                format!("sp={:08X}", frame.frame_base_address)
            }))
        } else {
            None
        };
    }

    fn check_depth(&self) {
        assert_eq!(self.rust_stack.depth(), unsafe {
            oracle_stack_depth(self.oracle_stack)
        });
    }

    fn check_frames(&mut self) {
        self.check_depth();
        let depth = self.rust_stack.depth();
        for frame in 0..depth + 2 {
            let mut fields = [0u32; 6];
            let mut regs = vec![0u8; self.registers_size];
            let exists = unsafe {
                oracle_stack_frame(
                    self.oracle_stack,
                    frame as u32,
                    fields.as_mut_ptr(),
                    regs.as_mut_ptr(),
                    regs.len(),
                )
            } != 0;
            match self.rust_stack.get_frame(frame) {
                Some(rust_frame) => {
                    assert!(exists, "C has no frame {frame}, Rust does");
                    assert_eq!(fields[0] as i32, rust_frame.call_segment);
                    assert_eq!(fields[1], rust_frame.call_address);
                    assert_eq!(fields[2] as i32, rust_frame.entry_segment);
                    assert_eq!(fields[3], rust_frame.entry_address);
                    assert_eq!(fields[4] as i32, rust_frame.frame_base_segment);
                    assert_eq!(fields[5], rust_frame.frame_base_address);
                    assert_eq!(regs, rust_frame.regs);
                }
                None => assert!(!exists, "Rust has no frame {frame}, C does"),
            }
        }
    }

    fn push_random(&mut self) {
        let pc_segment = [-1, 0, 1][self.rng.range(3)];
        let dest_segment = [-1, 0, 1][self.rng.range(3)];
        let sp_segment = [-1, 0, 2][self.rng.range(3)];
        let pc = (self.rng.range(0x800) as u32).wrapping_mul(4);
        let dest = [0x100u32, 0x200, 0x300, 0x400, 0x500][self.rng.range(5)];
        let sp = 0x0300_0000 + (self.rng.range(0x400) as u32);
        let regs: Vec<u8> = (0..self.registers_size)
            .map(|_| self.rng.next() as u8)
            .collect();
        if self.rng.range(2) == 0 {
            unsafe {
                oracle_stack_push_segmented(
                    self.oracle_stack,
                    pc_segment,
                    pc,
                    dest_segment,
                    dest,
                    sp_segment,
                    sp,
                    regs.as_ptr(),
                );
            }
            self.rust_stack.push_segmented(
                pc_segment,
                pc,
                dest_segment,
                dest,
                sp_segment,
                sp,
                &regs,
            );
        } else {
            unsafe {
                oracle_stack_push(self.oracle_stack, pc, dest, sp, regs.as_ptr());
            }
            self.rust_stack.push(pc, dest, sp, &regs);
        }
    }

    fn check_format(&mut self) {
        let depth = self.rust_stack.depth();
        for frame in 0..depth + 3 {
            // Find the untruncated length first. MSVC's `snprintf` reports `-1`
            // (and does not NUL-terminate) when it truncates, while this port
            // follows the C99 rule; only non-truncating buffers are compared.
            let mut full_rust = vec![0xAAu8; 4096];
            let mut full_rust_length = full_rust.len();
            self.rust_stack.format_frame(
                &self.rust_symbols,
                frame as u32,
                &mut full_rust,
                &mut full_rust_length,
            );
            let mut full_c = vec![0xAAu8; 4096];
            let mut full_c_length = full_c.len();
            unsafe {
                oracle_stack_format(
                    self.oracle_stack,
                    self.oracle_symbols,
                    frame as u32,
                    full_c.as_mut_ptr().cast(),
                    &mut full_c_length,
                );
            }
            assert_eq!(
                full_rust_length, full_c_length,
                "untruncated length mismatch for frame {frame}"
            );
            assert_eq!(
                full_rust, full_c,
                "untruncated bytes mismatch for frame {frame}"
            );

            for length in [0usize, 1, 2, 3, 7, 8, 16, 31, 32, 64, 127, 256, 1024] {
                if full_rust_length >= length {
                    continue;
                }
                let mut c_buffer = vec![0xAAu8; length.max(1)];
                let mut c_length = length;
                unsafe {
                    oracle_stack_format(
                        self.oracle_stack,
                        self.oracle_symbols,
                        frame as u32,
                        c_buffer.as_mut_ptr().cast(),
                        &mut c_length,
                    );
                }
                let mut rust_buffer = vec![0xAAu8; length];
                let mut rust_length = length;
                self.rust_stack.format_frame(
                    &self.rust_symbols,
                    frame as u32,
                    &mut rust_buffer,
                    &mut rust_length,
                );
                assert_eq!(
                    rust_length, c_length,
                    "length mismatch for frame {frame}, buffer {length}"
                );
                assert_eq!(
                    rust_buffer,
                    c_buffer[..length],
                    "bytes mismatch for frame {frame}, buffer {length}"
                );
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            oracle_stack_free(self.oracle_stack);
            oracle_symbols_free(self.oracle_symbols);
        }
    }
}

#[test]
fn frames_and_formatting_match_c() {
    for (seed, registers_size) in [
        (0x1234_5678_9ABC_DEF0u64, 8usize),
        (0x0FED_CBA9_8765_4321, 1),
        (0xDEAD_BEEF_CAFE_BABE, 16),
    ] {
        let mut fixture = Fixture::new(registers_size, seed);
        fixture.set_formatter(false);
        fixture.check_frames();
        fixture.check_format();

        for step in 0..300 {
            match fixture.rng.range(10) {
                0 | 1 => {
                    fixture.push_random();
                }
                2 => {
                    unsafe { oracle_stack_pop(fixture.oracle_stack) };
                    fixture.rust_stack.pop();
                }
                3 if step % 20 == 0 => {
                    unsafe { oracle_stack_clear(fixture.oracle_stack) };
                    fixture.rust_stack.clear();
                }
                4 => {
                    fixture.set_formatter(step % 40 == 4);
                }
                _ => {
                    fixture.push_random();
                }
            }
            if step % 7 == 0 {
                fixture.check_frames();
            }
            if step % 23 == 0 {
                fixture.check_format();
            }
        }
        fixture.check_frames();
        fixture.set_formatter(true);
        fixture.check_format();
        fixture.set_formatter(false);
        fixture.check_format();
    }
}

#[test]
fn empty_and_out_of_range_frames_match_c() {
    let mut fixture = Fixture::new(4, 1);
    fixture.check_frames();
    fixture.check_format();
    fixture.set_formatter(true);
    for frame in 0..4 {
        let mut fields = [0u32; 6];
        assert_eq!(
            unsafe {
                oracle_stack_frame(
                    fixture.oracle_stack,
                    frame,
                    fields.as_mut_ptr(),
                    std::ptr::null_mut(),
                    0,
                )
            },
            0
        );
        assert!(fixture.rust_stack.get_frame(frame as usize).is_none());
    }
    fixture.check_format();
}

#[test]
fn formatted_names_match_c_string_truncation() {
    let mut fixture = Fixture::new(2, 7);
    fixture.set_formatter(true);
    fixture.push_random();
    fixture.push_random();
    // Every frame gets a symbol; the name with printf syntax is inserted via
    // %s and must not be reinterpreted.
    fixture.rust_symbols.add_bytes(b"%s%n", 0x100, -1);
    let name = CString::new("%s%n").unwrap();
    unsafe { oracle_symbols_add(fixture.oracle_symbols, name.as_ptr(), 0x100, -1) };
    fixture.check_format();
}
