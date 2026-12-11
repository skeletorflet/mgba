//! Differential tests for the access logger against
//! `src/debugger/access-logger.c`.

use std::ffi::c_void;

use debugger_tools::access_logger::{
    AccessLogger, AccessSource, DebuggerHost, EntryInfo, EntryReason, InstructionInfo, MemoryBlock,
    MemorySource, OpenMode, Watchpoint, flags, flags_ex, region_flags,
};

unsafe extern "C" {
    fn oracle_access_new() -> *mut c_void;
    fn oracle_access_free(handle: *mut c_void);
    fn oracle_access_open(handle: *mut c_void, data: *const u8, length: usize, mode: i32) -> i32;
    fn oracle_access_start(handle: *mut c_void);
    fn oracle_access_stop(handle: *mut c_void);
    fn oracle_access_set_block(
        handle: *mut c_void,
        index: i32,
        id: usize,
        name: *const i8,
        start: u32,
        end: u32,
        size: u32,
        flags: u32,
        segment_start: u32,
    );
    fn oracle_access_watch_id(handle: *mut c_void, id: usize, flags: u64) -> i32;
    fn oracle_access_watch_name(handle: *mut c_void, name: *const i8, flags: u64) -> i32;
    fn oracle_access_file(handle: *mut c_void, out: *mut u8, capacity: usize) -> usize;
    fn oracle_access_region_count(handle: *mut c_void) -> i32;
    fn oracle_access_region_info(handle: *mut c_void, index: i32, fields: *mut u32) -> i32;
    fn oracle_access_region_byte(handle: *mut c_void, index: i32, offset: usize) -> i32;
    fn oracle_access_get_region(
        handle: *mut c_void,
        address: u32,
        segment: i32,
        offset: *mut usize,
    ) -> i32;
    fn oracle_access_entered_watchpoint(
        handle: *mut c_void,
        address: u32,
        segment: i32,
        width: i32,
        access_type: u32,
        access_source: u32,
    );
    fn oracle_access_entered_illegal(handle: *mut c_void, address: u32, segment: i32, width: i32);
    fn oracle_access_instruction(
        handle: *mut c_void,
        address: u32,
        segment: i32,
        width: u32,
        flags: *const u8,
        flags_ex: *const u16,
    );
    fn oracle_access_shadow(
        handle: *mut c_void,
        region: i32,
        fill: u8,
        out: *mut u8,
        capacity: usize,
    ) -> i32;
    fn oracle_access_counts(handle: *mut c_void, sets: *mut i32, clears: *mut i32);
    fn oracle_access_needs_callback(handle: *mut c_void) -> i32;
    fn oracle_access_paused(handle: *mut c_void) -> i32;
    fn oracle_access_set_reject(handle: *mut c_void, reject: i32);
    fn oracle_access_mode_create() -> i32;
    fn oracle_access_mode_truncate() -> i32;
}

#[derive(Default)]
struct Host {
    next: i32,
    sets: i32,
    clears: i32,
    reject: bool,
}

impl Host {
    fn new() -> Self {
        Self {
            next: 1,
            ..Self::default()
        }
    }
}

impl DebuggerHost for Host {
    fn set_watchpoint(&mut self, _watchpoint: &Watchpoint) -> Option<i32> {
        if self.reject {
            return None;
        }
        self.sets += 1;
        let id = self.next;
        self.next += 1;
        Some(id)
    }

    fn clear_watchpoint(&mut self, _id: i32) -> bool {
        self.clears += 1;
        true
    }
}

struct Source;

fn source_read(address: u32, segment: i32) -> u8 {
    (address
        .wrapping_mul(7)
        .wrapping_add((segment.wrapping_add(1) as u32).wrapping_mul(13))
        .wrapping_add(0xA5)
        .wrapping_add(address >> 8)
        & 0xFF) as u8
}

impl MemorySource for Source {
    fn raw_read8(&self, address: u32, segment: i32) -> u8 {
        source_read(address, segment)
    }
}

fn c_mode(mode: OpenMode) -> i32 {
    let mut bits = 0;
    if mode.create {
        bits |= unsafe { oracle_access_mode_create() };
    }
    if mode.truncate {
        bits |= unsafe { oracle_access_mode_truncate() };
    }
    bits
}

struct Fixture {
    oracle: *mut c_void,
    rust: AccessLogger,
    host: Host,
    blocks: Vec<MemoryBlock<'static>>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            oracle: unsafe { oracle_access_new() },
            rust: AccessLogger::new(),
            host: Host::new(),
            blocks: Vec::new(),
        }
    }

    fn open(&mut self, data: Vec<u8>, mode: OpenMode) -> bool {
        let c_ok =
            unsafe { oracle_access_open(self.oracle, data.as_ptr(), data.len(), c_mode(mode)) }
                != 0;
        let rust_ok = self.rust.open(data, mode, 0);
        assert_eq!(rust_ok, c_ok, "open result mismatch");
        // `file` is empty for a closed logger; a valid log is never empty.
        let mut byte = 0u8;
        let c_open = unsafe { oracle_access_file(self.oracle, &mut byte, 1) } != 0;
        assert_eq!(self.rust.is_open(), c_open, "open state mismatch");
        c_ok
    }

    fn open_raw(&mut self, data: Vec<u8>, mode: OpenMode) -> (bool, bool) {
        let c_ok =
            unsafe { oracle_access_open(self.oracle, data.as_ptr(), data.len(), c_mode(mode)) }
                != 0;
        let rust_ok = self.rust.open(data, mode, 0);
        (c_ok, rust_ok)
    }

    fn set_block(&mut self, block: MemoryBlock<'static>) {
        let index = self.blocks.len();
        let name = std::ffi::CString::new(block.internal_name).unwrap();
        // Leak the name through the C API? The oracle copies the name, so the
        // temporary is enough.
        unsafe {
            oracle_access_set_block(
                self.oracle,
                index as i32,
                block.id,
                name.as_ptr(),
                block.start,
                block.end,
                block.size,
                block.flags,
                block.segment_start,
            );
        }
        self.blocks.push(block);
    }

    fn watch_id(&mut self, id: usize, flags: u64) -> i32 {
        let c = unsafe { oracle_access_watch_id(self.oracle, id, flags) };
        let rust = self
            .rust
            .watch_memory_block_id(&self.blocks, id, flags, &mut self.host);
        assert_eq!(rust, c, "watch id {id} result mismatch");
        c
    }

    fn watch_name(&mut self, name: &str, flags: u64) -> i32 {
        let c_name = std::ffi::CString::new(name).unwrap();
        let c = unsafe { oracle_access_watch_name(self.oracle, c_name.as_ptr(), flags) };
        let rust = self
            .rust
            .watch_memory_block_name(&self.blocks, name, flags, &mut self.host);
        assert_eq!(rust, c, "watch name {name} result mismatch");
        c
    }

    fn start(&mut self) {
        unsafe { oracle_access_start(self.oracle) };
        self.rust.start(&mut self.host);
    }

    fn stop(&mut self) {
        unsafe { oracle_access_stop(self.oracle) };
        self.rust.stop(&mut self.host);
    }

    fn enter_watch(&mut self, info: EntryInfo) {
        unsafe {
            oracle_access_entered_watchpoint(
                self.oracle,
                info.address,
                info.segment,
                info.width,
                info.access_type,
                info.access_source as u32,
            );
        }
        self.rust.entered(EntryReason::Watchpoint, &info);
    }

    fn enter_illegal(&mut self, address: u32, segment: i32, width: i32) {
        unsafe { oracle_access_entered_illegal(self.oracle, address, segment, width) };
        self.rust.entered(
            EntryReason::IllegalOp,
            &EntryInfo {
                address,
                segment,
                width,
                ..EntryInfo::default()
            },
        );
    }

    fn instruction(&mut self, info: InstructionInfo) {
        unsafe {
            oracle_access_instruction(
                self.oracle,
                info.address,
                info.segment,
                info.width,
                info.flags.as_ptr(),
                info.flags_ex.as_ptr(),
            );
        }
        self.rust.instruction_callback(&info);
    }

    fn check_all(&self) {
        let mut c_file = vec![0u8; 0x10000];
        let c_size = unsafe { oracle_access_file(self.oracle, c_file.as_mut_ptr(), c_file.len()) };
        let rust_file = self.rust.file_data();
        if c_size == 0 {
            assert!(!self.rust.is_open(), "C file missing but Rust logger open");
        } else {
            assert_eq!(c_size, rust_file.len(), "backing file size mismatch");
            assert_eq!(&c_file[..c_size], rust_file, "backing file mismatch");
        }
        let c_count = unsafe { oracle_access_region_count(self.oracle) } as usize;
        assert_eq!(c_count, self.rust.regions().len(), "region count mismatch");
        for index in 0..c_count {
            let mut fields = [0u32; 7];
            assert_ne!(
                unsafe {
                    oracle_access_region_info(self.oracle, index as i32, fields.as_mut_ptr())
                },
                0
            );
            let region = &self.rust.regions()[index];
            assert_eq!(fields[0], region.start);
            assert_eq!(fields[1], region.end);
            assert_eq!(fields[2], region.size);
            assert_eq!(fields[3], region.segment_start);
            assert_eq!(fields[4] as i32, region.watchpoint.unwrap_or(-1));
            assert_eq!(fields[5] != 0, region.block_offset.is_some());
            assert_eq!(fields[6] != 0, region.block_ex_offset.is_some());
            for offset in 0..=region.size as usize {
                let c_byte =
                    unsafe { oracle_access_region_byte(self.oracle, index as i32, offset) };
                let rust_byte = if offset < region.size as usize {
                    let base = region.block_offset.unwrap();
                    let flags = self
                        .rust
                        .file_data()
                        .get(base + offset)
                        .copied()
                        .unwrap_or(0);
                    let ex = region
                        .block_ex_offset
                        .and_then(|ex_base| {
                            self.rust
                                .file_data()
                                .get(ex_base + offset * 2..ex_base + offset * 2 + 2)
                        })
                        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]));
                    let mut value = flags as i32;
                    match ex {
                        Some(ex) => value |= (ex as i32) << 8,
                        None => value |= 0x10000,
                    }
                    value
                } else {
                    -1
                };
                assert_eq!(rust_byte, c_byte, "region {index} byte {offset} mismatch");
            }
        }
        let mut sets = 0;
        let mut clears = 0;
        unsafe { oracle_access_counts(self.oracle, &mut sets, &mut clears) };
        assert_eq!(self.host.sets, sets, "watchpoint set count mismatch");
        assert_eq!(self.host.clears, clears, "watchpoint clear count mismatch");
        assert_eq!(
            self.rust.needs_callback,
            unsafe { oracle_access_needs_callback(self.oracle) } != 0
        );
        assert_eq!(
            self.rust.paused,
            unsafe { oracle_access_paused(self.oracle) } != 0
        );
    }

    fn check_region_queries(&self) {
        for address in [
            0u32, 0xFF, 0x100, 0x101, 0x17F, 0x180, 0x1FF, 0x200, 0x250, 0x2FF, 0x300, 0x37F,
            0x3FF, 0x400, 0x47F, 0x4FF, 0x500,
        ] {
            for segment in -1..6 {
                let mut c_offset = 0usize;
                let c_index = unsafe {
                    oracle_access_get_region(self.oracle, address, segment, &mut c_offset)
                };
                match self.rust.get_region(address, segment) {
                    Some((index, offset)) => {
                        assert_eq!(
                            c_index, index as i32,
                            "region index for {address:#x}:{segment}"
                        );
                        assert_eq!(c_offset, offset, "region offset for {address:#x}:{segment}");
                    }
                    None => {
                        assert_eq!(c_index, -1, "Rust missed region for {address:#x}:{segment}")
                    }
                }
            }
        }
    }

    fn check_shadow(&self) {
        for index in 0..self.rust.regions().len() as i32 {
            for fill in [0u8, 0x5A, 0xFF] {
                let mut c_buffer = vec![0u8; 0x10000];
                let c_size = unsafe {
                    oracle_access_shadow(
                        self.oracle,
                        index,
                        fill,
                        c_buffer.as_mut_ptr(),
                        c_buffer.len(),
                    )
                };
                let rust = self.rust.create_shadow_file(index, &Source, fill);
                match rust {
                    Some(rust) => {
                        assert_eq!(c_size, rust.len() as i32, "shadow size mismatch");
                        assert_eq!(&c_buffer[..rust.len()], rust.as_slice(), "shadow mismatch");
                    }
                    None => assert_eq!(c_size, -1, "shadow failure mismatch"),
                }
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_access_free(self.oracle) };
    }
}

const MAPPED: u32 = debugger_tools::access_logger::MEMORY_MAPPED;

fn block(
    id: usize,
    name: &'static str,
    start: u32,
    end: u32,
    size: u32,
    segment_start: u32,
) -> MemoryBlock<'static> {
    MemoryBlock {
        id,
        internal_name: name,
        start,
        end,
        size,
        flags: MAPPED,
        segment_start,
    }
}

fn open_empty(fixture: &mut Fixture) {
    assert!(fixture.open(
        Vec::new(),
        OpenMode {
            create: true,
            truncate: true
        }
    ));
}

#[test]
fn create_load_and_invalid_headers_match_c() {
    let mut fixture = Fixture::new();
    open_empty(&mut fixture);
    fixture.check_all();
    fixture.check_region_queries();
    assert_eq!(fixture.rust.version(), 1);
    assert_eq!(fixture.rust.region_capacity(), 20);
    let created = fixture.rust.file_data().to_vec();
    assert_eq!(created.len(), 0x400);
    assert_eq!(&created[..4], b"mAL\x01");
    fixture.check_all();
    drop(fixture);

    // Load a valid created file without create/truncate.
    let mut fixture = Fixture::new();
    assert!(fixture.open(created.clone(), OpenMode::default()));
    fixture.check_all();
    fixture.check_region_queries();
    fixture.check_shadow();
    drop(fixture);

    // Too short without create.
    let mut fixture = Fixture::new();
    let (c_ok, rust_ok) = fixture.open_raw(vec![0u8; 0x20], OpenMode::default());
    assert!(!c_ok && !rust_ok);
    assert!(!fixture.rust.is_open());
    drop(fixture);

    // Short with create extends and initializes.
    let mut fixture = Fixture::new();
    assert!(fixture.open(
        vec![1u8; 0x20],
        OpenMode {
            create: true,
            truncate: false
        }
    ));
    fixture.check_all();
    drop(fixture);

    // Bigger file: truncate only resets the header.
    let mut garbage = vec![0x55u8; 0x600];
    garbage[..4].copy_from_slice(b"bad!");
    let mut fixture = Fixture::new();
    assert!(fixture.open(
        garbage,
        OpenMode {
            create: true,
            truncate: true
        }
    ));
    fixture.check_all();
    assert_eq!(fixture.rust.file_data()[0x100], 0x55);
    drop(fixture);

    // Bigger file with create and no truncate: failed load then header reset.
    let mut garbage = vec![0x55u8; 0x600];
    garbage[..4].copy_from_slice(b"bad!");
    let mut fixture = Fixture::new();
    assert!(fixture.open(
        garbage,
        OpenMode {
            create: true,
            truncate: false
        }
    ));
    fixture.check_all();
    assert_eq!(fixture.rust.file_data()[0x100], 0x55);
    drop(fixture);

    for corrupt in [
        {
            let mut data = created.clone();
            data[..4].copy_from_slice(b"bad!");
            data
        },
        {
            let mut data = created.clone();
            data[4] = 2;
            data
        },
        {
            let mut data = created.clone();
            data[20] = 1; // wrong platform
            data
        },
    ] {
        let mut fixture = Fixture::new();
        let (c_ok, rust_ok) = fixture.open_raw(corrupt.clone(), OpenMode::default());
        assert!(!c_ok && !rust_ok);
        fixture.check_all();
        assert!(fixture.rust.is_open());
        assert_eq!(fixture.rust.regions().len(), 0);
        drop(fixture);
    }
}

#[test]
fn watch_blocks_entries_and_shadow_match_c() {
    let mut fixture = Fixture::new();
    open_empty(&mut fixture);
    fixture.set_block(block(1, "rom", 0x100, 0x180, 0x100, 0));
    fixture.set_block(block(2, "ram", 0x200, 0x300, 0x100, 0x200));
    fixture.set_block(MemoryBlock {
        id: 3,
        internal_name: "io",
        start: 0x300,
        end: 0x400,
        size: 0x100,
        flags: 0,
        segment_start: 0x300,
    });
    fixture.set_block(block(4, "ex", 0x400, 0x500, 0x80, 0x400));

    assert_eq!(fixture.watch_id(1, 0), 0);
    fixture.check_all();
    assert_eq!(fixture.watch_name("ram", 0), 1);
    fixture.check_all();
    assert_eq!(fixture.watch_id(3, 0), -1);
    assert_eq!(fixture.watch_name("missing", 0), -1);
    assert_eq!(fixture.watch_id(4, region_flags::HAS_EX_BLOCK), 2);
    fixture.check_all();
    assert_eq!(fixture.watch_id(1, region_flags::HAS_EX_BLOCK), 0);
    fixture.check_all();
    assert_eq!(fixture.watch_id(1, region_flags::HAS_EX_BLOCK), 0);
    fixture.check_all();
    assert_eq!(fixture.watch_id(2, 0), 1);
    fixture.check_region_queries();
    fixture.check_shadow();

    // Watchpoint failure: the region is still appended and the header updated.
    let mut fixture = Fixture::new();
    open_empty(&mut fixture);
    fixture.set_block(block(1, "failing", 0x100, 0x200, 0x100, 0x100));
    unsafe { oracle_access_set_reject(fixture.oracle, 1) };
    fixture.host.reject = true;
    assert_eq!(fixture.watch_id(1, 0), -1);
    fixture.check_all();
    assert_eq!(fixture.rust.regions().len(), 1);
    unsafe { oracle_access_set_reject(fixture.oracle, 0) };
    fixture.host.reject = false;
    fixture.start();
    fixture.check_all();
    fixture.stop();
    fixture.check_all();
    fixture.start();
    fixture.check_all();

    // Capacity limit.
    let mut fixture = Fixture::new();
    open_empty(&mut fixture);
    for index in 0..20u32 {
        fixture.set_block(block(
            index as usize,
            "block",
            0x1000 + index * 0x100,
            0x1100 + index * 0x100,
            0x100,
            0x1000 + index * 0x100,
        ));
    }
    for index in 0..20u32 {
        assert_eq!(fixture.watch_id(index as usize, 0), index as i32);
    }
    fixture.check_all();
    let extra = block(100, "extra", 0x9000, 0x9100, 0x100, 0x9000);
    fixture.set_block(extra);
    assert_eq!(fixture.watch_id(100, 0), -1);
    fixture.check_all();

    // Events.
    let mut fixture = Fixture::new();
    open_empty(&mut fixture);
    fixture.set_block(block(1, "rom", 0x100, 0x180, 0x100, 0));
    fixture.set_block(block(2, "ex", 0x200, 0x300, 0x100, 0x200));
    assert_eq!(fixture.watch_id(1, 0), 0);
    assert_eq!(fixture.watch_id(2, region_flags::HAS_EX_BLOCK), 1);
    fixture.check_all();

    for (address, width, access_type, source) in [
        (0x100, 1, 2, AccessSource::Program),
        (0x101, 2, 1, AccessSource::Dma),
        (0x110, 4, 3, AccessSource::System),
        (0x120, 8, 2, AccessSource::Decompress),
        (0x140, 1, 1, AccessSource::Copy),
        (0x150, 2, 0, AccessSource::Unknown),
        (0x160, 3, 3, AccessSource::Program),
        (0x200, 1, 2, AccessSource::Program),
        (0x210, 4, 1, AccessSource::Copy),
        (0x1000, 1, 3, AccessSource::Program),
    ] {
        fixture.enter_watch(EntryInfo {
            address,
            segment: 0,
            width,
            access_type,
            access_source: source,
        });
        fixture.check_all();
    }

    for (address, width) in [(0x100, 1), (0x102, 2), (0x104, 4), (0x200, 1), (0x1234, 1)] {
        fixture.enter_illegal(address, 0, width);
        fixture.check_all();
    }

    for (address, width, flags, flags_ex) in [
        (
            0x108,
            1,
            [flags::READ, 0, 0, 0],
            [flags_ex::ACCESS_PROGRAM, 0, 0, 0],
        ),
        (
            0x10A,
            2,
            [flags::READ, flags::WRITE, 0, 0],
            [0, flags_ex::ACCESS_DMA, 0, 0],
        ),
        (
            0x10C,
            4,
            [1, 2, 4, 8],
            [
                flags_ex::ACCESS_SYSTEM,
                flags_ex::ACCESS_DECOMPRESS,
                flags_ex::ACCESS_COPY,
                0,
            ],
        ),
        (0x200, 4, [0x0F, 0xF0, 0xAA, 0x55], [1, 2, 4, 8]),
    ] {
        fixture.instruction(InstructionInfo {
            address,
            segment: 0,
            width,
            flags,
            flags_ex,
        });
        fixture.check_all();
    }

    fixture.check_shadow();
    fixture.check_region_queries();

    // Segment-adjusted access reaches bytes beyond end - start.
    fixture.enter_watch(EntryInfo {
        address: 0x110,
        segment: 3,
        width: 4,
        access_type: 3,
        access_source: AccessSource::System,
    });
    fixture.check_all();
    fixture.check_shadow();

    fixture.stop();
    fixture.check_all();
    fixture.start();
    fixture.check_all();
}
