//! Differential tests against the C original in `src/core/serialize.c`.
//!
//! Every container/extdata operation is compared byte for byte and value for value with the C
//! implementation, which is compiled into the test binary by `build.rs`.

use std::ffi::{CStr, c_void};
use std::io::SeekFrom;
use std::ptr;
use std::slice;

use mgba_util::vfs::{MemoryFile, VFile};
use serialize::{
    CoreState, EXTDATA_CHEATS, EXTDATA_MAX, EXTDATA_META_CREATOR, EXTDATA_META_TIME,
    EXTDATA_SAVEDATA, EXTDATA_SUBSYSTEM_START, PROJECT_NAME, PROJECT_VERSION, SAVESTATE_METADATA,
    SAVESTATE_SCREENSHOT, StateExtdata, extract_extdata, extract_state, load_state_named,
    save_state_named,
};

unsafe extern "C" {
    fn oracle_extdata_new() -> *mut c_void;
    fn oracle_extdata_free(extdata: *mut c_void);
    fn oracle_extdata_clear(extdata: *mut c_void);
    fn oracle_extdata_put(extdata: *mut c_void, tag: u32, data: *const c_void, size: i32) -> i32;
    fn oracle_extdata_get(
        extdata: *mut c_void,
        tag: u32,
        data: *mut *const c_void,
        size: *mut i32,
    ) -> i32;
    fn oracle_extdata_serialize(
        extdata: *mut c_void,
        prefix: *const u8,
        prefix_len: usize,
        seek_to: i64,
        out: *mut *mut u8,
        out_len: *mut usize,
    ) -> i32;
    fn oracle_extdata_deserialize(
        extdata: *mut c_void,
        bytes: *const u8,
        len: usize,
        out_pos: *mut i64,
    ) -> i32;
    fn oracle_project_creator() -> *const i8;
    fn oracle_core_new(
        state_size: u32,
        seed: u32,
        extra_tag: u32,
        extra: *const u8,
        extra_size: i32,
        extra_present: i32,
        load_result: i32,
    ) -> *mut c_void;
    fn oracle_core_free(core: *mut c_void);
    fn oracle_core_save(
        core: *mut c_void,
        prefix: *const u8,
        prefix_len: usize,
        seek_to: i64,
        flags: i32,
        out: *mut *mut u8,
        out_len: *mut usize,
    ) -> i32;
    fn oracle_core_load(core: *mut c_void, bytes: *const u8, len: usize, flags: i32) -> i32;
    fn oracle_core_extract_state(
        core: *mut c_void,
        bytes: *const u8,
        len: usize,
        extdata: *mut c_void,
        out_state: *mut *mut u8,
        out_size: *mut usize,
    ) -> i32;
    fn oracle_core_extract_extdata(
        core: *mut c_void,
        bytes: *const u8,
        len: usize,
        extdata: *mut c_void,
    ) -> i32;
    fn oracle_core_saved_state(core: *mut c_void, size: *mut usize) -> *const u8;
    fn oracle_core_loaded_state(core: *mut c_void, size: *mut usize) -> *const u8;
    fn oracle_core_extra_loaded(core: *mut c_void, size: *mut i32) -> *const u8;
    fn oracle_core_extra_load_calls(core: *mut c_void) -> i32;
    fn oracle_free(pointer: *mut c_void);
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

    fn bytes(&mut self, max: usize) -> Vec<u8> {
        let len = self.range(max + 1);
        (0..len).map(|_| self.next() as u8).collect()
    }
}

fn take_buffer(pointer: *mut u8, len: usize) -> Vec<u8> {
    let bytes = if pointer.is_null() || len == 0 {
        Vec::new()
    } else {
        unsafe { slice::from_raw_parts(pointer, len) }.to_vec()
    };
    unsafe { oracle_free(pointer.cast()) };
    bytes
}

struct CExtdata(*mut c_void);

impl CExtdata {
    fn new() -> Self {
        Self(unsafe { oracle_extdata_new() })
    }

    fn from_ops(ops: &[(u32, Vec<u8>)]) -> Self {
        let extdata = Self::new();
        for (tag, payload) in ops {
            extdata.put(*tag, payload);
        }
        extdata
    }

    fn put(&self, tag: u32, payload: &[u8]) {
        unsafe {
            oracle_extdata_put(self.0, tag, payload.as_ptr().cast(), payload.len() as i32);
        }
    }

    fn clear(&self) {
        unsafe { oracle_extdata_clear(self.0) };
    }
}

impl Drop for CExtdata {
    fn drop(&mut self) {
        unsafe { oracle_extdata_free(self.0) };
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Slot {
    Invalid,
    Empty(i32),
    Present(Vec<u8>, i32),
}

fn c_get(extdata: *mut c_void, tag: u32) -> Slot {
    let mut data: *const c_void = ptr::null();
    let mut size: i32 = 0;
    let ok = unsafe { oracle_extdata_get(extdata, tag, &mut data, &mut size) };
    if ok == 0 {
        return Slot::Invalid;
    }
    if data.is_null() {
        return Slot::Empty(size);
    }
    let bytes = unsafe { slice::from_raw_parts(data.cast::<u8>(), size.max(0) as usize) }.to_vec();
    Slot::Present(bytes, size)
}

fn r_get(extdata: &StateExtdata, tag: u32) -> Slot {
    match extdata.get(tag) {
        None => Slot::Invalid,
        Some(item) => match item.data() {
            None => Slot::Empty(item.size()),
            Some(bytes) => Slot::Present(bytes.to_vec(), item.size()),
        },
    }
}

fn assert_maps(c: *mut c_void, r: &StateExtdata) {
    for tag in 0..=(EXTDATA_MAX as u32 + 2) {
        assert_eq!(c_get(c, tag), r_get(r, tag), "tag {tag:#x}");
    }
}

fn c_serialize(c: *mut c_void, prefix: &[u8], seek_to: u64) -> (bool, Vec<u8>) {
    let mut out: *mut u8 = ptr::null_mut();
    let mut out_len = 0usize;
    let ok = unsafe {
        oracle_extdata_serialize(
            c,
            prefix.as_ptr(),
            prefix.len(),
            seek_to as i64,
            &mut out,
            &mut out_len,
        )
    };
    (ok != 0, take_buffer(out, out_len))
}

fn r_serialize(extdata: &StateExtdata, prefix: &[u8], seek_to: u64) -> (bool, Vec<u8>) {
    let mut vf = MemoryFile::new();
    if !prefix.is_empty() {
        vf.write(prefix).unwrap();
    }
    vf.seek(SeekFrom::Start(seek_to)).unwrap();
    let ok = extdata.serialize(&mut vf);
    (ok, vf.as_slice().to_vec())
}

fn c_deserialize(extdata: *mut c_void, bytes: &[u8]) -> (bool, i64) {
    let mut position = 0i64;
    let ok =
        unsafe { oracle_extdata_deserialize(extdata, bytes.as_ptr(), bytes.len(), &mut position) };
    (ok != 0, position)
}

fn r_deserialize(extdata: &mut StateExtdata, bytes: &[u8]) -> (bool, i64) {
    let mut vf = MemoryFile::from_bytes(bytes);
    let ok = extdata.deserialize(&mut vf);
    let position = vf.seek(SeekFrom::Current(0)).unwrap() as i64;
    (ok, position)
}

fn header(tag: u32, size: i32, offset: i64) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(16);
    bytes.extend_from_slice(&tag.to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&offset.to_le_bytes());
    bytes
}

fn interesting_tags() -> [u32; 12] {
    [
        0,
        EXTDATA_CHEATS,
        EXTDATA_SAVEDATA,
        EXTDATA_SUBSYSTEM_START,
        0x7F,
        0x80,
        EXTDATA_META_TIME,
        EXTDATA_META_CREATOR,
        EXTDATA_MAX as u32 - 1,
        EXTDATA_MAX as u32,
        EXTDATA_MAX as u32 + 1,
        0xFFFF,
    ]
}

fn random_tag(rng: &mut Rng) -> u32 {
    if rng.range(3) == 0 {
        let tags = interesting_tags();
        tags[rng.range(tags.len())]
    } else {
        1 + rng.next() % (EXTDATA_MAX as u32 + 8)
    }
}

fn random_ops(rng: &mut Rng) -> Vec<(u32, Vec<u8>)> {
    let count = 1 + rng.range(9);
    let mut ops = Vec::with_capacity(count);
    for _ in 0..count {
        let max = match rng.range(8) {
            0 => 0,
            1 => 1,
            2..=6 => 24,
            _ => 300,
        };
        ops.push((random_tag(rng), rng.bytes(max)));
    }
    ops
}

fn build_container(entries: &[(u32, Vec<u8>)], position: u64) -> Vec<u8> {
    let mut container = Vec::new();
    let mut offset = position + 16 * (entries.len() as u64 + 1);
    for (tag, payload) in entries {
        container.extend_from_slice(&header(*tag, payload.len() as i32, offset as i64));
        offset += payload.len() as u64;
    }
    container.extend_from_slice(&header(0, 0, 0));
    for (_, payload) in entries {
        container.extend_from_slice(payload);
    }
    container
}

#[test]
fn extdata_initial_get_semantics() {
    let c = CExtdata::new();
    let r = StateExtdata::new();
    assert_maps(c.0, &r);
    for tag in 0..=(EXTDATA_MAX as u32 + 1) {
        let expected = if tag == 0 || tag >= EXTDATA_MAX as u32 {
            Slot::Invalid
        } else {
            Slot::Empty(0)
        };
        assert_eq!(r_get(&r, tag), expected, "tag {tag:#x}");
    }
}

#[test]
fn extdata_random_put_get() {
    let mut rng = Rng(0x1234_5678_9ABC_DEF0);
    for round in 0..25 {
        let ops = random_ops(&mut rng);
        let c = CExtdata::new();
        let mut r = StateExtdata::new();
        for (index, (tag, payload)) in ops.iter().enumerate() {
            c.put(*tag, payload);
            let stored = r.put(*tag, payload.clone());
            assert_eq!(stored, *tag != 0 && *tag < EXTDATA_MAX as u32);
            assert_maps(c.0, &r);
            if index == 3 {
                c.clear();
                r.clear();
                assert_maps(c.0, &r);
            }
            if round == 0 && index == 5 {
                break;
            }
        }
    }
}

#[test]
fn extdata_clear_resets_slots() {
    let c = CExtdata::from_ops(&[
        (EXTDATA_SAVEDATA, vec![1, 2, 3]),
        (EXTDATA_CHEATS, Vec::new()),
    ]);
    let mut r = StateExtdata::new();
    assert!(r.put(EXTDATA_SAVEDATA, vec![1, 2, 3]));
    assert!(r.put(EXTDATA_CHEATS, Vec::new()));
    assert_maps(c.0, &r);

    c.clear();
    r.clear();
    assert_maps(c.0, &r);
    assert_eq!(r_get(&r, EXTDATA_SAVEDATA), Slot::Empty(0));
    assert_eq!(r_get(&r, EXTDATA_CHEATS), Slot::Empty(0));

    // The C set is reusable after deinit and so is the Rust one.
    c.put(EXTDATA_META_TIME, &[9, 8, 7]);
    assert!(r.put(EXTDATA_META_TIME, vec![9, 8, 7]));
    assert_maps(c.0, &r);
}

#[test]
fn extdata_serialize_differential() {
    let mut rng = Rng(0x0BAD_F00D_CAFE_1234);
    for _ in 0..40 {
        let ops = random_ops(&mut rng);
        let c = CExtdata::from_ops(&ops);
        let mut r = StateExtdata::new();
        for (tag, payload) in &ops {
            r.put(*tag, payload.clone());
        }
        assert_maps(c.0, &r);

        let prefix = rng.bytes(24);
        let seek_to = rng.range(prefix.len() + 17) as u64;
        let c_result = c_serialize(c.0, &prefix, seek_to);
        let r_result = r_serialize(&r, &prefix, seek_to);
        assert_eq!(c_result.0, r_result.0);
        assert_eq!(c_result.1, r_result.1, "prefix {prefix:?} seek {seek_to}");
    }

    // An empty set writes nothing at all but still succeeds.
    let c = CExtdata::new();
    let r = StateExtdata::new();
    let c_result = c_serialize(c.0, &[0xAA; 5], 2);
    let r_result = r_serialize(&r, &[0xAA; 5], 2);
    assert_eq!(c_result, r_result);
    assert!(c_result.0);
    assert_eq!(c_result.1, [0xAA; 5]);
}

#[test]
fn extdata_deserialize_differential() {
    let mut rng = Rng(0xDEAD_BEEF_0F0F_1234);
    for _ in 0..30 {
        let ops = random_ops(&mut rng);
        let source_c = CExtdata::from_ops(&ops);
        let mut source_r = StateExtdata::new();
        for (tag, payload) in &ops {
            source_r.put(*tag, payload.clone());
        }

        let prefix = Vec::new();
        let seek_to = 0;
        let (_, bytes) = c_serialize(source_c.0, &prefix, seek_to);
        assert_eq!(bytes, r_serialize(&source_r, &prefix, seek_to).1);

        let target_c = CExtdata::new();
        let mut target_r = StateExtdata::new();
        let c_result = c_deserialize(target_c.0, &bytes);
        let r_result = r_deserialize(&mut target_r, &bytes);
        assert_eq!(c_result, r_result);
        assert_maps(target_c.0, &target_r);

        // Deserializing on top of existing items replaces them like mStateExtdataPut.
        let previous = [(EXTDATA_SAVEDATA, vec![0x55; 4]), (0x50, vec![1, 2])];
        let prefilled_c = CExtdata::from_ops(&previous);
        let mut prefilled_r = StateExtdata::new();
        for (tag, payload) in &previous {
            prefilled_r.put(*tag, payload.clone());
        }
        assert_eq!(
            c_deserialize(prefilled_c.0, &bytes),
            r_deserialize(&mut prefilled_r, &bytes)
        );
        assert_maps(prefilled_c.0, &prefilled_r);
    }
}

#[test]
fn extdata_deserialize_cross_compat() {
    let ops = [
        (EXTDATA_SAVEDATA, vec![0x10, 0x11, 0x12]),
        (0x41, vec![0x42; 7]),
        (EXTDATA_META_CREATOR, b"mGBA 0.11.0\0".to_vec()),
    ];
    let c = CExtdata::from_ops(&ops);
    let mut r = StateExtdata::new();
    for (tag, payload) in &ops {
        r.put(*tag, payload.clone());
    }

    let c_bytes = c_serialize(c.0, &[], 0).1;
    let r_bytes = r_serialize(&r, &[], 0).1;
    assert_eq!(c_bytes, r_bytes);

    let mut from_c = StateExtdata::new();
    assert!(from_c.deserialize(&mut MemoryFile::from_bytes(&c_bytes)));
    assert_maps(c.0, &from_c);

    let c_from_rust = CExtdata::new();
    let c_result = c_deserialize(c_from_rust.0, &r_bytes);
    let (_, expected_position) = r_deserialize(&mut StateExtdata::new(), &r_bytes);
    assert_eq!(c_result, (true, expected_position));
    assert_maps(c_from_rust.0, &from_c);
}

#[test]
fn extdata_deserialize_truncations() {
    let container = build_container(
        &[
            (EXTDATA_SAVEDATA, (0..37).collect()),
            (0x55, (0..5).collect()),
            (EXTDATA_META_TIME, (0..8).collect()),
        ],
        0,
    );
    for len in 0..=container.len() + 2 {
        let bytes = &container[..len.min(container.len())];
        let c = CExtdata::new();
        let mut r = StateExtdata::new();
        let c_result = c_deserialize(c.0, bytes);
        let r_result = r_deserialize(&mut r, bytes);
        assert_eq!(c_result, r_result, "len {len}");
        assert_maps(c.0, &r);
    }

    // Extra bytes after the sentinel header are ignored.
    let mut padded = container.clone();
    padded.extend_from_slice(&[0xFF; 19]);
    let c = CExtdata::new();
    let mut r = StateExtdata::new();
    assert_eq!(c_deserialize(c.0, &padded), r_deserialize(&mut r, &padded));
    assert_maps(c.0, &r);
    assert_eq!(r_deserialize(&mut r, &padded), (true, 16 + 3 * 16));
}

#[test]
fn extdata_deserialize_corrupted_headers() {
    let payload = |len: usize| (0..len).map(|i| i as u8).collect::<Vec<_>>();
    let valid = build_container(&[(EXTDATA_SAVEDATA, payload(9)), (0x41, payload(4))], 0);

    let sentinel = 2 * 16;
    let mut sentinel_corrupt = valid.clone();
    sentinel_corrupt[sentinel..sentinel + 4].copy_from_slice(&0x7777u32.to_le_bytes());

    let cases: Vec<(&str, Vec<u8>)> = vec![
        // Sentinel with nonzero size/offset still terminates the table.
        ("sentinel fields", header(0, 99, -12)),
        // Unknown tags are skipped while the table keeps parsing.
        (
            "unknown tag",
            [
                header(EXTDATA_MAX as u32 + 7, 4, 64),
                header(EXTDATA_CHEATS, 2, 32),
                header(0, 0, 0),
            ]
            .concat(),
        ),
        // A non-positive size leaves the file at the item offset (C `continue` quirk).
        (
            "zero size skips to sentinel",
            [header(EXTDATA_SAVEDATA, 0, 16), header(0, 0, 0)].concat(),
        ),
        (
            "negative size skips to sentinel",
            [header(EXTDATA_SAVEDATA, -5, 16), header(0, 0, 0)].concat(),
        ),
        // Invalid offsets fail outright.
        ("negative offset", header(EXTDATA_SAVEDATA, 4, -1)),
        // Duplicate tags: the last one wins.
        (
            "duplicate tags",
            [
                header(EXTDATA_SAVEDATA, 3, 48),
                header(EXTDATA_SAVEDATA, 2, 51),
                header(0, 0, 0),
                vec![1, 2, 3],
                vec![4, 5],
            ]
            .concat(),
        ),
        // A size that does not fit in the remaining file: read fails, entry is skipped, and
        // the next header read happens at the item offset.
        (
            "oversized item",
            [header(EXTDATA_SAVEDATA, 1000, 16), header(0, 0, 0)].concat(),
        ),
        // Offset past the end expands a memory file, then reads fail.
        ("offset past end", header(EXTDATA_SAVEDATA, 4, 1 << 20)),
        // Tag exactly at EXTDATA_MAX is out of range; EXTDATA_MAX - 1 is in range.
        (
            "tag boundary",
            [
                header(EXTDATA_MAX as u32 - 1, 3, 48),
                header(EXTDATA_MAX as u32, 3, 51),
                header(0, 0, 0),
                vec![7, 8, 9],
                vec![10, 11, 12],
            ]
            .concat(),
        ),
        // Truncated header table, including a partial header.
        ("partial header", valid[..20].to_vec()),
        ("no sentinel", valid[..32].to_vec()),
        // Corrupt the stored sentinel tag of a valid container.
        ("sentinel tag corrupt", sentinel_corrupt),
    ];

    for (name, bytes) in cases {
        let c = CExtdata::new();
        let mut r = StateExtdata::new();
        let c_result = c_deserialize(c.0, &bytes);
        let r_result = r_deserialize(&mut r, &bytes);
        assert_eq!(c_result, r_result, "{name}");
        assert_maps(c.0, &r);
    }
}

/// Finds a header field pair in a savestate container starting at `start`.
fn find_header(bytes: &[u8], start: usize, wanted: u32) -> Option<(i32, i64)> {
    let mut position = start;
    loop {
        let header = bytes.get(position..position + 16)?;
        let tag = u32::from_le_bytes(header[0..4].try_into().unwrap());
        let size = i32::from_le_bytes(header[4..8].try_into().unwrap());
        let offset = i64::from_le_bytes(header[8..16].try_into().unwrap());
        if tag == 0 {
            return None;
        }
        if tag == wanted {
            return Some((size, offset));
        }
        position += 16;
    }
}

struct FakeCore {
    state_size: usize,
    seed: u32,
    load_result: bool,
    extra_tag: u32,
    extra_save: Option<Vec<u8>>,
    saved_state: Vec<u8>,
    loaded_state: Vec<u8>,
    extra_loaded: Option<Vec<u8>>,
    extra_load_calls: usize,
}

impl FakeCore {
    fn new(state_size: usize, seed: u32, extra_tag: u32, extra_save: Option<Vec<u8>>) -> Self {
        Self {
            state_size,
            seed,
            load_result: true,
            extra_tag,
            extra_save,
            saved_state: Vec::new(),
            loaded_state: Vec::new(),
            extra_loaded: None,
            extra_load_calls: 0,
        }
    }
}

impl CoreState for FakeCore {
    fn state_size(&self) -> usize {
        self.state_size
    }

    fn save_state(&mut self, state: &mut [u8]) {
        for (index, byte) in state.iter_mut().enumerate() {
            *byte = ((index as u32).wrapping_mul(37).wrapping_add(self.seed) & 0xFF) as u8;
        }
        self.saved_state = state.to_vec();
    }

    fn load_state(&mut self, state: &[u8]) -> bool {
        self.loaded_state = state.to_vec();
        self.load_result
    }

    fn save_extra_state(&mut self, extdata: &mut StateExtdata) {
        if let Some(payload) = &self.extra_save {
            extdata.put(self.extra_tag, payload.clone());
        }
    }

    fn load_extra_state(&mut self, extdata: &StateExtdata) {
        self.extra_load_calls += 1;
        self.extra_loaded = extdata.payload(self.extra_tag).map(<[u8]>::to_vec);
    }
}

fn expected_state(state_size: usize, seed: u32) -> Vec<u8> {
    (0..state_size)
        .map(|index| ((index as u32).wrapping_mul(37).wrapping_add(seed) & 0xFF) as u8)
        .collect()
}

fn c_core_save(core: *mut c_void, prefix: &[u8], seek_to: u64, flags: i32) -> (bool, Vec<u8>) {
    let mut out: *mut u8 = ptr::null_mut();
    let mut out_len = 0usize;
    let ok = unsafe {
        oracle_core_save(
            core,
            prefix.as_ptr(),
            prefix.len(),
            seek_to as i64,
            flags,
            &mut out,
            &mut out_len,
        )
    };
    (ok != 0, take_buffer(out, out_len))
}

fn r_core_save(core: &mut FakeCore, prefix: &[u8], seek_to: u64, flags: u32) -> (bool, Vec<u8>) {
    let mut vf = MemoryFile::new();
    if !prefix.is_empty() {
        vf.write(prefix).unwrap();
    }
    vf.seek(SeekFrom::Start(seek_to)).unwrap();
    let ok = save_state_named(core, &mut vf, flags);
    (ok, vf.as_slice().to_vec())
}

#[test]
fn core_save_differential() {
    let mut rng = Rng(0xCAFE_BABE_1020_3040);
    let state_sizes = [1usize, 2, 17, 64, 257, 1000];
    let flag_values = [0u32, SAVESTATE_SCREENSHOT, 0x40, 0x4000_0000];
    for &state_size in &state_sizes {
        for seed in 0..4u32 {
            let extra_tag = if seed % 2 == 0 { 0x40 } else { 0x50 };
            let extra: Option<Vec<u8>> = match seed % 3 {
                0 => None,
                1 => Some(Vec::new()),
                _ => Some(rng.bytes(40)),
            };
            for &flags in &flag_values {
                let prefix = rng.bytes(12);
                let seek_to = rng.range(prefix.len() + 4) as u64;

                let c_core = unsafe {
                    oracle_core_new(
                        state_size as u32,
                        seed,
                        extra_tag,
                        extra.as_ref().map_or(ptr::null(), |bytes| bytes.as_ptr()),
                        extra.as_ref().map_or(0, |bytes| bytes.len() as i32),
                        i32::from(extra.is_some()),
                        1,
                    )
                };
                let mut r_core = FakeCore::new(state_size, seed, extra_tag, extra.clone());

                let c_result = c_core_save(c_core, &prefix, seek_to, flags as i32);
                let r_result = r_core_save(&mut r_core, &prefix, seek_to, flags);
                assert_eq!(
                    c_result, r_result,
                    "state {state_size} seed {seed} flags {flags}"
                );

                let mut saved_size = 0usize;
                let saved = unsafe { oracle_core_saved_state(c_core, &mut saved_size) };
                let c_saved = if saved.is_null() {
                    Vec::new()
                } else {
                    unsafe { slice::from_raw_parts(saved, saved_size) }.to_vec()
                };
                assert_eq!(c_saved, expected_state(state_size, seed));
                assert_eq!(r_core.saved_state, c_saved);
                assert_eq!(&c_result.1[..state_size], c_saved.as_slice());

                unsafe { oracle_core_free(c_core) };
            }
        }
    }
}

#[test]
fn core_save_metadata() {
    let state_size = 31usize;
    let extra_tag = 0x40;
    let extra = vec![0xEE; 5];
    let c_core = unsafe {
        oracle_core_new(
            state_size as u32,
            7,
            extra_tag,
            extra.as_ptr(),
            extra.len() as i32,
            1,
            1,
        )
    };
    let mut r_core = FakeCore::new(state_size, 7, extra_tag, Some(extra));
    let c_result = c_core_save(c_core, &[], 0, SAVESTATE_METADATA as i32);
    let r_result = r_core_save(&mut r_core, &[], 0, SAVESTATE_METADATA);
    assert!(c_result.0 && r_result.0);

    let creator = unsafe { CStr::from_ptr(oracle_project_creator()) }
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(creator, format!("{PROJECT_NAME} {PROJECT_VERSION}"));

    let (c_size, c_offset) =
        find_header(&c_result.1, state_size, EXTDATA_META_TIME).expect("C time item");
    let (r_size, r_offset) =
        find_header(&r_result.1, state_size, EXTDATA_META_TIME).expect("Rust time item");
    assert_eq!((c_size, r_size), (8, 8));
    assert_eq!(c_offset, r_offset);

    let creator_bytes =
        find_header(&c_result.1, state_size, EXTDATA_META_CREATOR).expect("C creator item");
    assert_eq!(creator_bytes.0 as usize, creator.len() + 1);
    assert_eq!(
        &c_result.1[creator_bytes.1 as usize..][..creator_bytes.0 as usize],
        [creator.as_bytes(), &[0]].concat()
    );

    let mut c_masked = c_result.1.clone();
    c_masked[c_offset as usize..c_offset as usize + 8].fill(0);
    let mut r_masked = r_result.1.clone();
    r_masked[r_offset as usize..r_offset as usize + 8].fill(0);
    assert_eq!(c_masked, r_masked);
    unsafe { oracle_core_free(c_core) };
}

#[test]
fn core_load_differential() {
    let state_size = 48usize;
    let extra_tag = 0x40;
    let extra = vec![1, 2, 3, 4, 5, 6, 7];
    let c_source = unsafe {
        oracle_core_new(
            state_size as u32,
            9,
            extra_tag,
            extra.as_ptr(),
            extra.len() as i32,
            1,
            1,
        )
    };
    let (c_saved, c_bytes) = c_core_save(c_source, &[], 0, 0);
    let mut source = FakeCore::new(state_size, 9, extra_tag, Some(extra.clone()));
    let (r_saved, r_bytes) = r_core_save(&mut source, &[], 0, 0);
    assert!(c_saved && r_saved);
    assert_eq!(c_bytes, r_bytes);
    let bytes = c_bytes;

    let mut variants: Vec<(&str, Vec<u8>)> = vec![
        ("valid", bytes.clone()),
        ("metadata saves", {
            let (_, metadata) = c_core_save(c_source, &[], 0, SAVESTATE_METADATA as i32);
            metadata
        }),
        ("state only", bytes[..state_size].to_vec()),
        ("truncated state", bytes[..state_size - 1].to_vec()),
        ("empty", Vec::new()),
        ("short extdata", bytes[..state_size + 7].to_vec()),
        ("extra trailing", {
            let mut padded = bytes.clone();
            padded.extend_from_slice(&[0x99; 11]);
            padded
        }),
    ];
    // Container malformed after a complete state: the state still loads.
    variants.push(("bad container", {
        let mut corrupt = bytes.clone();
        corrupt[state_size + 8..state_size + 16].copy_from_slice(&(-5i64).to_le_bytes());
        corrupt
    }));

    for load_result in [true, false] {
        for (name, file) in &variants {
            let c_core = unsafe {
                oracle_core_new(
                    state_size as u32,
                    9,
                    extra_tag,
                    extra.as_ptr(),
                    extra.len() as i32,
                    1,
                    i32::from(load_result),
                )
            };
            let mut r_core = FakeCore::new(state_size, 9, extra_tag, Some(extra.clone()));
            r_core.load_result = load_result;

            let mut c_file = MemoryFile::from_bytes(file);
            let c_ok = unsafe { oracle_core_load(c_core, file.as_ptr(), file.len(), 0) };
            let r_ok = load_state_named(&mut r_core, &mut c_file, 0);
            assert_eq!(c_ok != 0, r_ok, "{name} load_result {load_result}");

            let mut loaded_size = 0usize;
            let loaded = unsafe { oracle_core_loaded_state(c_core, &mut loaded_size) };
            let c_loaded = if loaded.is_null() {
                Vec::new()
            } else {
                unsafe { slice::from_raw_parts(loaded, loaded_size) }.to_vec()
            };
            assert_eq!(c_loaded, r_core.loaded_state, "{name} loaded state");
            if c_loaded.len() == state_size {
                assert_eq!(c_loaded, expected_state(state_size, 9), "{name}");
            } else {
                assert!(c_loaded.is_empty(), "{name} loaded state length");
            }

            let mut extra_size = 0i32;
            let extra_loaded = unsafe { oracle_core_extra_loaded(c_core, &mut extra_size) };
            let c_extra = if extra_loaded.is_null() {
                None
            } else {
                Some(
                    unsafe { slice::from_raw_parts(extra_loaded, extra_size.max(0) as usize) }
                        .to_vec(),
                )
            };
            assert_eq!(c_extra, r_core.extra_loaded, "{name} extra state");
            assert_eq!(
                unsafe { oracle_core_extra_load_calls(c_core) } as usize,
                r_core.extra_load_calls,
                "{name} extra load calls"
            );
            unsafe { oracle_core_free(c_core) };
        }
    }
    unsafe { oracle_core_free(c_source) };
}

#[test]
fn core_extract_state_differential() {
    let state_size = 23usize;
    let extra = [0xAB; 9];
    let c_core = unsafe {
        oracle_core_new(
            state_size as u32,
            3,
            0x41,
            extra.as_ptr(),
            extra.len() as i32,
            1,
            1,
        )
    };
    let (_, bytes) = c_core_save(c_core, &[], 0, 0);

    let variants = [
        ("valid", bytes.clone()),
        ("state only", bytes[..state_size].to_vec()),
        ("short", bytes[..state_size - 2].to_vec()),
        ("empty", Vec::new()),
        ("bad container", {
            let mut corrupt = bytes.clone();
            corrupt[state_size..state_size + 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
            corrupt
        }),
    ];
    for (name, file) in variants {
        let c_extdata = CExtdata::new();
        let mut r_extdata = StateExtdata::new();

        let mut out_state: *mut u8 = ptr::null_mut();
        let mut out_size = 0usize;
        let c_ok = unsafe {
            oracle_core_extract_state(
                c_core,
                file.as_ptr(),
                file.len(),
                c_extdata.0,
                &mut out_state,
                &mut out_size,
            )
        };
        let c_state = take_buffer(out_state, out_size);

        let mut vf = MemoryFile::from_bytes(&file);
        let core = FakeCore::new(state_size, 3, 0x41, None);
        let r_state = extract_state(&core, &mut vf, Some(&mut r_extdata));

        assert_eq!(c_ok != 0, r_state.is_some(), "{name}");
        assert_eq!(c_state, r_state.unwrap_or_default(), "{name}");
        assert_maps(c_extdata.0, &r_extdata);
    }
    unsafe { oracle_core_free(c_core) };
}

#[test]
fn core_extract_extdata_differential() {
    let state_size = 19usize;
    let extra = [0xCD; 6];
    let c_core = unsafe {
        oracle_core_new(
            state_size as u32,
            5,
            0x42,
            extra.as_ptr(),
            extra.len() as i32,
            1,
            1,
        )
    };
    let (_, bytes) = c_core_save(c_core, &[], 0, 0);

    let variants = [
        ("valid", bytes.clone()),
        ("no container", bytes[..state_size].to_vec()),
        ("truncated state", bytes[..state_size - 1].to_vec()),
        ("truncated container", bytes[..state_size + 13].to_vec()),
        ("empty", Vec::new()),
    ];
    for (name, file) in variants {
        let c_extdata = CExtdata::new();
        let mut r_extdata = StateExtdata::new();

        let c_ok =
            unsafe { oracle_core_extract_extdata(c_core, file.as_ptr(), file.len(), c_extdata.0) };
        let mut vf = MemoryFile::from_bytes(&file);
        let core = FakeCore::new(state_size, 5, 0x42, None);
        let r_ok = extract_extdata(&core, &mut vf, &mut r_extdata);
        assert_eq!(c_ok != 0, r_ok, "{name}");
        assert_maps(c_extdata.0, &r_extdata);
    }
    unsafe { oracle_core_free(c_core) };
}

#[test]
fn container_layout_is_little_endian_table() {
    let mut extdata = StateExtdata::new();
    extdata.put(EXTDATA_SAVEDATA, vec![1, 2, 3]);
    extdata.put(EXTDATA_META_CREATOR, b"x\0".to_vec());

    let mut vf = MemoryFile::new();
    vf.write(&[0xAA; 4]).unwrap();
    assert!(extdata.serialize(&mut vf));
    let bytes = vf.as_slice();

    assert_eq!(&bytes[..4], &[0xAA; 4]);
    assert_eq!(&bytes[4..8], &EXTDATA_SAVEDATA.to_le_bytes());
    assert_eq!(&bytes[8..12], &3i32.to_le_bytes());
    assert_eq!(&bytes[12..20], &(4u64 + 3 * 16).to_le_bytes());
    assert_eq!(&bytes[20..24], &EXTDATA_META_CREATOR.to_le_bytes());
    assert_eq!(&bytes[24..28], &2i32.to_le_bytes());
    assert_eq!(&bytes[28..36], &(4u64 + 3 * 16 + 3).to_le_bytes());
    assert_eq!(&bytes[36..52], &[0; 16]);
    assert_eq!(&bytes[52..], &[1, 2, 3, b'x', 0]);
}
