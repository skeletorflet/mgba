//! Differential tests against `src/gba/sharkport.c`.
//!
//! The C original is compiled with an in-memory `VFile` (disk-like seek), a fake cartridge
//! header and one fixed 128 KiB save-medium buffer. The Rust side implements [`SharkPortHost`]
//! over the same observable state and takes snapshots as byte slices.
//!
//! Every case compares the parse result, the loaded save bytes, the save type (including the
//! Flash 64 KiB to 128 KiB promotion), the backing-file sync and, for exports, the exact
//! serialized bytes. The timestamp is frozen in C so re-serialization is reproducible.

use std::ffi::c_void;

use gba_sharkport::{
    GBA_SIZE_EEPROM, GBA_SIZE_EEPROM512, GBA_SIZE_FLASH1M, GBA_SIZE_FLASH512, GBA_SIZE_SRAM,
    GBA_SIZE_SRAM512, GSV_FOOTER, GSV_HEADER, GSV_IDENT_SIZE, GSV_PAYLOAD_OFFSET,
    SHARKPORT_CONSTANT, SHARKPORT_HEADER, SHARKPORT_HEADER_SIZE, SHARKPORT_MAX_PAYLOAD, SavedataType,
    SharkPortHost, export_sharkport, gsv_get_payload, gsv_payload_size, import_gsv,
    import_sharkport, sharkport_get_payload, sharkport_payload_size,
};

const SAVE_CAPACITY: usize = GBA_SIZE_FLASH1M;
const EXPORT_CAPACITY: usize = 0x40000;

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_set_cartridge(
        handle: *mut c_void,
        title_id: *const u8,
        checksum: u8,
        maker: u16,
    );
    fn oracle_set_savedata(handle: *mut c_void, savedata_type: i32, data: *const u8, size: usize);
    fn oracle_set_backing(handle: *mut c_void, backing: bool);
    fn oracle_type(handle: *mut c_void) -> i32;
    fn oracle_savedata_size(handle: *mut c_void) -> usize;
    fn oracle_savedata_data(handle: *mut c_void, out: *mut u8, capacity: usize) -> usize;
    fn oracle_syncs(handle: *mut c_void) -> u32;
    fn oracle_sync_size(handle: *mut c_void) -> usize;
    fn oracle_import_sharkport(
        handle: *mut c_void,
        bytes: *const u8,
        size: usize,
        test_checksum: bool,
    ) -> bool;
    fn oracle_import_gsv(
        handle: *mut c_void,
        bytes: *const u8,
        size: usize,
        test_checksum: bool,
    ) -> bool;
    fn oracle_export_sharkport(
        handle: *mut c_void,
        out: *mut u8,
        capacity: usize,
        out_size: *mut usize,
    ) -> bool;
    fn oracle_sharkport_payload_size(bytes: *const u8, size: usize) -> i32;
    fn oracle_sharkport_get_payload(
        bytes: *const u8,
        size: usize,
        test_checksum: bool,
        header_out: *mut u8,
        payload_out: *mut u8,
        payload_capacity: usize,
        payload_size: *mut usize,
    ) -> bool;
    fn oracle_gsv_payload_size(bytes: *const u8, size: usize) -> i32;
    fn oracle_gsv_get_payload(
        bytes: *const u8,
        size: usize,
        test_checksum: bool,
        ident_out: *mut u8,
        payload_out: *mut u8,
        payload_capacity: usize,
        payload_size: *mut usize,
    ) -> bool;
    fn oracle_timestamp(out: *mut u8, capacity: usize) -> usize;
}

/// A cartridge header plus a save-medium configuration.
#[derive(Clone, Copy)]
struct Cartridge {
    title_id: [u8; 16],
    checksum: u8,
    maker: u16,
}

impl Cartridge {
    fn ascii() -> Self {
        let mut title_id = [0u8; 16];
        title_id[..12].copy_from_slice(b"POKEMON EMER");
        title_id[12..].copy_from_slice(b"BPEE");
        Self {
            title_id,
            checksum: 0x5A,
            maker: 0x1234,
        }
    }

    fn high_bit() -> Self {
        let mut title_id = [0u8; 16];
        for (index, byte) in title_id.iter_mut().enumerate() {
            *byte = 0x80u8.wrapping_add(index as u8);
        }
        Self {
            title_id,
            checksum: 0xFE,
            maker: 0xABCD,
        }
    }
}

struct Machine {
    cartridge: Cartridge,
    save_type: SavedataType,
    data: Vec<u8>,
    backing: bool,
}

impl Machine {
    fn new(cartridge: Cartridge, save_type: SavedataType, data: &[u8], backing: bool) -> Self {
        let mut save = vec![0u8; SAVE_CAPACITY];
        let len = data.len().min(SAVE_CAPACITY);
        save[..len].copy_from_slice(&data[..len]);
        Self {
            cartridge,
            save_type,
            data: save,
            backing,
        }
    }

    fn host(&self, timestamp: &[u8]) -> TestHost {
        TestHost {
            title_id: self.cartridge.title_id,
            checksum: self.cartridge.checksum,
            maker: self.cartridge.maker,
            savedata_type: self.save_type,
            savedata: self.data.clone(),
            backing: self.backing,
            syncs: 0,
            sync_size: 0,
            timestamp: timestamp.to_vec(),
        }
    }

    fn oracle(&self) -> Oracle {
        Oracle::new(self.cartridge, self.save_type, &self.data, self.backing)
    }

    fn export_c(&self) -> Option<Vec<u8>> {
        let oracle = self.oracle();
        let mut buffer = vec![0u8; EXPORT_CAPACITY];
        let mut size = 0;
        let ok = unsafe {
            oracle_export_sharkport(
                oracle.0,
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut size,
            )
        };
        if ok {
            buffer.truncate(size);
            Some(buffer)
        } else {
            None
        }
    }

    /// Imports through both implementations and compares the result and the whole machine state.
    fn check_import(&self, snapshot: &[u8], test_checksum: bool) -> bool {
        let mut host = self.host(&[]);
        let oracle = self.oracle();
        let rust_result = import_sharkport(&mut host, snapshot, test_checksum);
        let c_result = unsafe {
            oracle_import_sharkport(
                oracle.0,
                snapshot.as_ptr(),
                snapshot.len(),
                test_checksum,
            )
        };
        assert_eq!(
            rust_result, c_result,
            "import result differs for type {:?}, backing {}, checksum check {}",
            self.save_type, self.backing, test_checksum
        );
        assert_same_state(&host, &oracle);
        rust_result
    }

    fn check_import_gsv(&self, snapshot: &[u8], test_checksum: bool) -> bool {
        let mut host = self.host(&[]);
        let oracle = self.oracle();
        let rust_result = import_gsv(&mut host, snapshot, test_checksum);
        let c_result = unsafe {
            oracle_import_gsv(
                oracle.0,
                snapshot.as_ptr(),
                snapshot.len(),
                test_checksum,
            )
        };
        assert_eq!(
            rust_result, c_result,
            "GSV import result differs for type {:?}, backing {}, checksum check {}",
            self.save_type, self.backing, test_checksum
        );
        assert_same_state(&host, &oracle);
        rust_result
    }
}

struct Oracle(*mut c_void);

impl Oracle {
    fn new(
        cartridge: Cartridge,
        save_type: SavedataType,
        data: &[u8],
        backing: bool,
    ) -> Self {
        let handle = unsafe { oracle_new() };
        assert!(!handle.is_null());
        unsafe {
            oracle_set_cartridge(
                handle,
                cartridge.title_id.as_ptr(),
                cartridge.checksum,
                cartridge.maker,
            );
            oracle_set_savedata(handle, save_type.raw(), data.as_ptr(), data.len());
            oracle_set_backing(handle, backing);
        }
        Self(handle)
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_free(self.0) };
    }
}

struct TestHost {
    title_id: [u8; 16],
    checksum: u8,
    maker: u16,
    savedata_type: SavedataType,
    savedata: Vec<u8>,
    backing: bool,
    syncs: u32,
    sync_size: usize,
    timestamp: Vec<u8>,
}

impl SharkPortHost for TestHost {
    fn cartridge_title_id(&self) -> [u8; 16] {
        self.title_id
    }

    fn cartridge_checksum(&self) -> u8 {
        self.checksum
    }

    fn cartridge_maker(&self) -> u16 {
        self.maker
    }

    fn savedata_type(&self) -> SavedataType {
        self.savedata_type
    }

    fn savedata_size(&self) -> usize {
        match self.savedata_type {
            SavedataType::AutoDetect => {
                if self.backing {
                    self.savedata.len()
                } else {
                    0
                }
            }
            SavedataType::ForceNone => 0,
            other => other.capacity().expect("concrete save type"),
        }
    }

    fn force_savedata_type(&mut self, savedata_type: SavedataType) {
        self.savedata_type = savedata_type;
    }

    fn has_savedata_backing(&self) -> bool {
        self.backing
    }

    fn read_savedata(&self, offset: usize, out: &mut [u8]) -> bool {
        let Some(end) = offset.checked_add(out.len()) else {
            return false;
        };
        if end > self.savedata.len() {
            return false;
        }
        out.copy_from_slice(&self.savedata[offset..end]);
        true
    }

    fn write_savedata(&mut self, offset: usize, data: &[u8]) -> bool {
        let Some(end) = offset.checked_add(data.len()) else {
            return false;
        };
        if end > self.savedata.len() {
            return false;
        }
        self.savedata[offset..end].copy_from_slice(data);
        true
    }

    fn sync_savedata(&mut self, size: usize) {
        self.syncs += 1;
        self.sync_size = size;
    }

    fn format_timestamp(&self, out: &mut [u8; SHARKPORT_HEADER_SIZE - 4]) -> usize {
        let len = self.timestamp.len().min(out.len());
        out[..len].copy_from_slice(&self.timestamp[..len]);
        len
    }
}

fn assert_same_state(host: &TestHost, oracle: &Oracle) {
    let mut data = vec![0u8; SAVE_CAPACITY];
    let copied = unsafe { oracle_savedata_data(oracle.0, data.as_mut_ptr(), data.len()) };
    assert_eq!(copied, SAVE_CAPACITY);

    assert_eq!(host.savedata_type.raw(), unsafe { oracle_type(oracle.0) });
    assert_eq!(host.savedata_size(), unsafe { oracle_savedata_size(oracle.0) });
    assert_eq!(host.syncs, unsafe { oracle_syncs(oracle.0) });
    assert_eq!(host.sync_size, unsafe { oracle_sync_size(oracle.0) });
    assert_eq!(host.savedata, data);
}

fn patterned(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|index| {
            (index as u8)
                .wrapping_mul(37)
                .wrapping_add(seed)
                .wrapping_add((index >> 7) as u8)
        })
        .collect()
}

fn snapshot_header(cartridge: Cartridge) -> [u8; SHARKPORT_HEADER_SIZE] {
    let mut header = [0u8; SHARKPORT_HEADER_SIZE];
    header[..16].copy_from_slice(&cartridge.title_id);
    header[0x12] = cartridge.checksum;
    header[0x13] = cartridge.maker as u8;
    header[0x14] = 1;
    header
}

/// The checksum `GBASavedataSharkPortGetPayload` verifies: unsigned header, signed payload.
fn import_checksum(header: &[u8; SHARKPORT_HEADER_SIZE], payload: &[u8]) -> u32 {
    fn add(checksum: u32, byte: u32) -> u32 {
        checksum.wrapping_add(byte.wrapping_shl(checksum % 24))
    }
    let mut checksum = 0;
    for &byte in header {
        checksum = add(checksum, u32::from(byte));
    }
    for &byte in payload {
        checksum = add(checksum, i32::from(byte as i8) as u32);
    }
    checksum
}

fn build_sharkport_fields(
    header: &[u8; SHARKPORT_HEADER_SIZE],
    payload: &[u8],
    fields: [&[u8]; 2],
    checksum: Option<u32>,
    declared_size: Option<u32>,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&13u32.to_le_bytes());
    out.extend_from_slice(SHARKPORT_HEADER);
    out.extend_from_slice(&SHARKPORT_CONSTANT.to_le_bytes());
    out.extend_from_slice(&12u32.to_le_bytes());
    out.extend_from_slice(&header[..12]);
    for field in fields {
        out.extend_from_slice(&(field.len() as u32).to_le_bytes());
        out.extend_from_slice(field);
    }
    let declared = declared_size.unwrap_or((SHARKPORT_HEADER_SIZE + payload.len()) as u32);
    out.extend_from_slice(&declared.to_le_bytes());
    out.extend_from_slice(header);
    out.extend_from_slice(payload);
    let checksum = checksum.unwrap_or_else(|| import_checksum(header, payload));
    out.extend_from_slice(&checksum.to_le_bytes());
    out
}

fn build_sharkport(
    header: &[u8; SHARKPORT_HEADER_SIZE],
    payload: &[u8],
    checksum: Option<u32>,
) -> Vec<u8> {
    build_sharkport_fields(header, payload, [&[], &[]], checksum, None)
}

fn build_gsv(
    save_type: u32,
    payload: &[u8],
    ident: &[u8],
    footer: [u8; 4],
) -> Vec<u8> {
    assert_eq!(ident.len(), GSV_IDENT_SIZE);
    let mut out = Vec::with_capacity(GSV_PAYLOAD_OFFSET + payload.len());
    out.extend_from_slice(GSV_HEADER);
    out.extend_from_slice(&0u32.to_le_bytes()); // unknown checksum
    out.extend_from_slice(ident);
    out.extend_from_slice(&0u32.to_le_bytes()); // padding
    out.extend_from_slice(&save_type.to_le_bytes());
    out.extend_from_slice(&[0u8; 12]); // unknown words
    out.extend_from_slice(&[0u8; 0x400]); // description
    out.extend_from_slice(&footer);
    assert_eq!(out.len(), GSV_PAYLOAD_OFFSET);
    out.extend_from_slice(payload);
    out
}

fn oracle_timestamp_bytes() -> Vec<u8> {
    let mut buffer = [0u8; 0x40];
    let len = unsafe { oracle_timestamp(buffer.as_mut_ptr(), buffer.len()) };
    buffer[..len].to_vec()
}

fn compare_sharkport_parse(snapshot: &[u8]) {
    let c_size = unsafe { oracle_sharkport_payload_size(snapshot.as_ptr(), snapshot.len()) };
    assert_eq!(
        sharkport_payload_size(snapshot),
        c_size,
        "payload size differs for {} bytes",
        snapshot.len()
    );

    for test_checksum in [false, true] {
        let mut header = [0u8; SHARKPORT_HEADER_SIZE];
        let mut payload = vec![0u8; SHARKPORT_MAX_PAYLOAD];
        let mut payload_size = 0;
        let c_ok = unsafe {
            oracle_sharkport_get_payload(
                snapshot.as_ptr(),
                snapshot.len(),
                test_checksum,
                header.as_mut_ptr(),
                payload.as_mut_ptr(),
                payload.len(),
                &mut payload_size,
            )
        };
        let rust = sharkport_get_payload(snapshot, test_checksum);
        assert_eq!(
            rust.is_some(),
            c_ok,
            "payload presence differs ({} bytes, checksum check {})",
            snapshot.len(),
            test_checksum
        );
        if let Some(parsed) = rust {
            assert_eq!(parsed.header, header);
            assert_eq!(parsed.payload.len(), payload_size);
            assert_eq!(parsed.payload.as_slice(), &payload[..payload_size]);
        }
    }
}

fn compare_gsv_parse(snapshot: &[u8]) {
    let c_size = unsafe { oracle_gsv_payload_size(snapshot.as_ptr(), snapshot.len()) };
    assert_eq!(
        gsv_payload_size(snapshot),
        c_size,
        "GSV payload size differs for {} bytes",
        snapshot.len()
    );

    for test_checksum in [false, true] {
        let mut ident = [0u8; 12];
        let mut payload = vec![0u8; SHARKPORT_MAX_PAYLOAD];
        let mut payload_size = 0;
        let c_ok = unsafe {
            oracle_gsv_get_payload(
                snapshot.as_ptr(),
                snapshot.len(),
                test_checksum,
                ident.as_mut_ptr(),
                payload.as_mut_ptr(),
                payload.len(),
                &mut payload_size,
            )
        };
        let rust = gsv_get_payload(snapshot, test_checksum);
        assert_eq!(
            rust.is_some(),
            c_ok,
            "GSV payload presence differs ({} bytes)",
            snapshot.len()
        );
        if let Some(parsed) = rust {
            assert_eq!(parsed.ident, ident);
            assert_eq!(parsed.payload.len(), payload_size);
            assert_eq!(parsed.payload.as_slice(), &payload[..payload_size]);
        }
    }
}

struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }

    fn next_byte(&mut self) -> u8 {
        self.next_u32() as u8
    }
}

const SAVE_TYPES: [(SavedataType, usize); 6] = [
    (SavedataType::Sram, GBA_SIZE_SRAM),
    (SavedataType::Sram512, GBA_SIZE_SRAM512),
    (SavedataType::Flash512, GBA_SIZE_FLASH512),
    (SavedataType::Flash1m, GBA_SIZE_FLASH1M),
    (SavedataType::Eeprom, GBA_SIZE_EEPROM),
    (SavedataType::Eeprom512, GBA_SIZE_EEPROM512),
];

const ALL_SAVE_TYPES: [SavedataType; 8] = [
    SavedataType::Sram,
    SavedataType::Sram512,
    SavedataType::Flash512,
    SavedataType::Flash1m,
    SavedataType::Eeprom,
    SavedataType::Eeprom512,
    SavedataType::ForceNone,
    SavedataType::AutoDetect,
];

#[test]
fn exports_match_c_bytes() {
    let timestamp = oracle_timestamp_bytes();
    let cartridges = [Cartridge::ascii(), Cartridge::high_bit()];

    for cartridge in cartridges {
        for (save_type, size) in SAVE_TYPES {
            for backing in [false, true] {
                let data = patterned(size, 0x91);
                let machine = Machine::new(cartridge, save_type, &data, backing);
                let host = machine.host(&timestamp);
                let c_output = machine.export_c();
                let rust_output = export_sharkport(&host);

                assert_eq!(
                    rust_output.is_some(),
                    c_output.is_some(),
                    "export result differs for {save_type:?}"
                );
                if let Some(rust) = rust_output {
                    let c = c_output.expect("C export succeeded");
                    assert_eq!(rust, c, "exported bytes differ for {save_type:?}");
                }
            }
        }
    }
}

#[test]
fn exports_reject_unsized_save_types() {
    let timestamp = oracle_timestamp_bytes();
    let cartridge = Cartridge::ascii();
    for save_type in [SavedataType::ForceNone, SavedataType::AutoDetect] {
        let machine = Machine::new(cartridge, save_type, &patterned(0x100, 1), false);
        let host = machine.host(&timestamp);
        assert_eq!(export_sharkport(&host), None);
        assert_eq!(machine.export_c(), None);
    }
}

#[test]
fn exported_payloads_round_trip_through_c() {
    let cartridge = Cartridge::ascii();
    for (save_type, size) in SAVE_TYPES {
        let data = patterned(size, 0x33);
        let machine = Machine::new(cartridge, save_type, &data, false);
        let snapshot = machine.export_c().expect("C export");
        let parsed = sharkport_get_payload(&snapshot, true).expect("valid exported snapshot");
        let expected: Vec<u8> = if save_type == SavedataType::Eeprom {
            let mut swapped = Vec::with_capacity(data.len());
            for group in data.as_chunks::<8>().0 {
                swapped.extend(group.iter().rev());
            }
            swapped
        } else {
            data.clone()
        };
        assert_eq!(parsed.payload, expected);
        assert!(
            machine.check_import(&snapshot, true),
            "exported {save_type:?} snapshot must import"
        );
    }
}

#[test]
fn exported_high_bit_titles_fail_their_own_checksum() {
    // Export sums the header as signed `char`; import sums it as `uint8_t`. A high-bit title,
    // checksum or maker byte makes an exported snapshot fail its own checksum check in both
    // implementations, while the unchecked path still accepts it.
    let cartridge = Cartridge::high_bit();
    let machine = Machine::new(cartridge, SavedataType::Sram, &patterned(GBA_SIZE_SRAM, 1), false);
    let snapshot = machine.export_c().expect("C export");
    assert!(!machine.check_import(&snapshot, true));
    assert!(machine.check_import(&snapshot, false));
}

#[test]
fn sharkport_parse_matches_c() {
    let cartridge = Cartridge::ascii();
    let header = snapshot_header(cartridge);
    let payload = patterned(0x400, 0x5A);
    let base = build_sharkport(&header, &payload, None);
    let payload_offset = base.len() - payload.len() - 4;
    let total = base.len();

    let mut corpus = Vec::new();

    // Snapshots the C exporter produced, i.e. checksums that are valid by construction.
    for (save_type, size) in SAVE_TYPES {
        let machine = Machine::new(cartridge, save_type, &patterned(size, 3), false);
        corpus.push(machine.export_c().expect("C export"));
    }
    corpus.push(base.clone());

    for &len in &[
        0usize, 1, 2, 3, 4, 8, 12, 13, 16, 17, 20, 21, 22, 24, 25, 28, 36, 37, 40, 41, 44, 45,
        48, 49, 50, 52, 53, 60, 80, 81, 82, 83, 84, 100,
    ] {
        corpus.push(base[..len.min(total)].to_vec());
    }
    for &len in &[
        payload_offset - 1,
        payload_offset,
        payload_offset + 1,
        payload_offset + payload.len() - 1,
        payload_offset + payload.len(),
        total - 5,
        total - 4,
        total - 3,
        total - 1,
        total - 1,
    ] {
        corpus.push(base[..len.min(total)].to_vec());
    }

    for &offset in &[
        0usize, 3, 4, 12, 16, 17, 20, 21, 24, 25, 36, 37, 40, 41, 44, 45, 48, 49, 52, 53, 56,
        57, 60, 80, 81, 82, 84, 100,
    ] {
        if offset < total {
            let mut mutated = base.clone();
            mutated[offset] ^= 0xFF;
            corpus.push(mutated);
        }
    }

    for &offset in &[
        payload_offset + 0x12,
        payload_offset + 0x13,
        payload_offset + 0x14,
        payload_offset + 0x15,
        payload_offset - 4,
    ] {
        if offset < total {
            let mut mutated = base.clone();
            mutated[offset] ^= 0xFF;
            corpus.push(mutated);
        }
    }

    for &length in &[0u32, 1, 12, 13, 14, 0xFFFF_FFFF] {
        let mut mutated = base.clone();
        mutated[..4].copy_from_slice(&length.to_le_bytes());
        corpus.push(mutated);
    }
    for &constant in &[0u32, 0x000F_0001, 0xFFFF_FFFF] {
        let mut mutated = base.clone();
        mutated[17..21].copy_from_slice(&constant.to_le_bytes());
        corpus.push(mutated);
    }
    for &declared in &[
        0u32, 1, 0x1B, 0x1C, 0x1D, 0x100, 0x2001B, 0x2001C, 0x2001D, 0x7FFF_FFFF, 0xFFFF_FFFF,
    ] {
        let mut mutated = base.clone();
        mutated[45..49].copy_from_slice(&declared.to_le_bytes());
        corpus.push(mutated);
    }
    for &checksum in &[0u32, 1, 0xFFFF_FFFF] {
        let mut mutated = base.clone();
        let start = total - 4;
        mutated[start..].copy_from_slice(&checksum.to_le_bytes());
        corpus.push(mutated);
    }
    let mut appended = base.clone();
    appended.extend_from_slice(&[1, 2, 3, 4]);
    corpus.push(appended);

    corpus.push(build_sharkport_fields(
        &header,
        &payload,
        [b"ABC", b"DEFG"],
        None,
        None,
    ));
    corpus.push(build_sharkport_fields(
        &header,
        &payload,
        [&[0u8; 0x40], &[0u8; 5]],
        None,
        None,
    ));
    for &declared in &[
        0x1Cu32,
        0x1D,
        (SHARKPORT_HEADER_SIZE + payload.len() - 1) as u32,
        (SHARKPORT_HEADER_SIZE + payload.len() + 1) as u32,
    ] {
        corpus.push(build_sharkport_fields(
            &header,
            &payload,
            [&[], &[]],
            None,
            Some(declared),
        ));
    }

    // Signed field skips: C seeks relative, so a negative length is valid as long as it
    // does not move before the start. This layout walks forward, back and forward again
    // before reading a real 0x40-byte payload size.
    let crafted_header = snapshot_header(cartridge);
    let crafted_payload = patterned(0x24, 0x66);
    let mut crafted = Vec::new();
    crafted.extend_from_slice(&13u32.to_le_bytes());
    crafted.extend_from_slice(SHARKPORT_HEADER);
    crafted.extend_from_slice(&SHARKPORT_CONSTANT.to_le_bytes());
    crafted.extend_from_slice(&8u32.to_le_bytes());
    crafted.extend_from_slice(&[0u8; 4]);
    crafted.extend_from_slice(&4u32.to_le_bytes());
    crafted.extend_from_slice(&(-8i32).to_le_bytes());
    crafted.extend_from_slice(&0x40u32.to_le_bytes());
    assert_eq!(crafted.len(), 41);
    crafted.extend_from_slice(&crafted_header);
    crafted.extend_from_slice(&crafted_payload);
    crafted.extend_from_slice(&import_checksum(&crafted_header, &crafted_payload).to_le_bytes());
    assert_eq!(sharkport_payload_size(&crafted), 0x40);
    assert!(sharkport_get_payload(&crafted, true).is_some());
    corpus.push(crafted);

    let mut underflow = base.clone();
    underflow[21..25].copy_from_slice(&(-4i32).to_le_bytes());
    corpus.push(underflow);

    let mut int_min = base.clone();
    int_min[21..25].copy_from_slice(&i32::MIN.to_le_bytes());
    corpus.push(int_min);

    let mut rng = Lcg::new(0x5EED_1234);
    for _ in 0..300 {
        let len = (rng.next_u32() % 400) as usize;
        let mut random = vec![0u8; len];
        for byte in &mut random {
            *byte = rng.next_byte();
        }
        corpus.push(random);
    }
    for _ in 0..100 {
        let len = 20 + (rng.next_u32() % 160) as usize;
        let mut random = vec![0u8; len];
        random[..4].copy_from_slice(&13u32.to_le_bytes());
        random[4..17].copy_from_slice(SHARKPORT_HEADER);
        for byte in &mut random[17..] {
            *byte = rng.next_byte();
        }
        corpus.push(random);
    }
    for _ in 0..80 {
        let payload_len = (rng.next_u32() % 300) as usize;
        let mut random_payload = vec![0u8; payload_len];
        for byte in &mut random_payload {
            *byte = rng.next_byte();
        }
        let mut random_header = [0u8; SHARKPORT_HEADER_SIZE];
        for byte in &mut random_header {
            *byte = rng.next_byte();
        }
        corpus.push(build_sharkport(&random_header, &random_payload, None));
    }

    for snapshot in &corpus {
        compare_sharkport_parse(snapshot);
    }

    // The unmodified snapshot must be accepted with a valid checksum.
    assert!(sharkport_get_payload(&base, true).is_some());
    unsafe {
        let mut header = [0u8; SHARKPORT_HEADER_SIZE];
        let mut payload_out = vec![0u8; SHARKPORT_MAX_PAYLOAD];
        let mut size = 0;
        assert!(oracle_sharkport_get_payload(
            base.as_ptr(),
            base.len(),
            true,
            header.as_mut_ptr(),
            payload_out.as_mut_ptr(),
            payload_out.len(),
            &mut size,
        ));
        assert_eq!(size, payload.len());
    }
}

#[test]
fn sharkport_imports_match_c_across_types() {
    let cartridges = [Cartridge::ascii(), Cartridge::high_bit()];
    let payload_sizes = [
        0usize, 1, 0x1FF, 0x200, 0x201, 0x1FFF, 0x2000, 0x2001, 0x7FFF, 0x8000, 0x8001,
        0xFFFF, 0x1_0000, 0x1_0001, 0x2_0000,
    ];

    for cartridge in cartridges {
        let header = snapshot_header(cartridge);
        for save_type in ALL_SAVE_TYPES {
            for &size in &payload_sizes {
                let payload = patterned(size, cartridge.checksum);
                let snapshot = build_sharkport(&header, &payload, None);
                let initial = patterned(SAVE_CAPACITY, 0xC7);
                for backing in [false, true] {
                    for test_checksum in [false, true] {
                        let machine =
                            Machine::new(cartridge, save_type, &initial, backing);
                        let imported = machine.check_import(&snapshot, test_checksum);
                        let expected =
                            !matches!(save_type, SavedataType::ForceNone | SavedataType::AutoDetect);
                        assert_eq!(
                            imported, expected,
                            "unexpected import result for {save_type:?}, payload {size:#x}, backing {backing}, checksum check {test_checksum}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn sharkport_import_header_checks_match_c() {
    let cartridge = Cartridge::ascii();
    let base_header = snapshot_header(cartridge);
    let payload = patterned(0x120, 0x44);
    let initial = patterned(SAVE_CAPACITY, 0x11);

    // (label, header mutation, expected with checksum check off, expected with it on)
    let mut cases: Vec<(&str, [u8; SHARKPORT_HEADER_SIZE], bool, bool)> = Vec::new();

    let mut wrong_title = base_header;
    wrong_title[0] ^= 1;
    cases.push(("title", wrong_title, false, false));

    let mut wrong_id = base_header;
    wrong_id[12] ^= 1;
    cases.push(("game code prefix", wrong_id, false, false));

    let mut wrong_id_tail = base_header;
    wrong_id_tail[15] ^= 1;
    cases.push(("game code tail", wrong_id_tail, true, false));

    let mut wrong_pad = base_header;
    wrong_pad[0x10] = 1;
    cases.push(("reserved byte", wrong_pad, true, false));

    let mut wrong_checksum_byte = base_header;
    wrong_checksum_byte[0x12] ^= 1;
    cases.push(("header checksum byte", wrong_checksum_byte, true, false));

    let mut wrong_maker = base_header;
    wrong_maker[0x13] ^= 1;
    cases.push(("maker", wrong_maker, true, false));

    let mut wrong_marker = base_header;
    wrong_marker[0x14] = 0;
    cases.push(("marker", wrong_marker, true, false));

    let mut wrong_tail = base_header;
    wrong_tail[0x1B] = 1;
    cases.push(("header tail", wrong_tail, true, false));

    for (label, header, expected_without_checksum, expected_with_checksum) in cases {
        // The payload checksum is recomputed for the mutated header, so only the header
        // comparison can reject.
        let snapshot = build_sharkport(&header, &payload, None);
        for (test_checksum, expected) in [
            (false, expected_without_checksum),
            (true, expected_with_checksum),
        ] {
            let machine = Machine::new(cartridge, SavedataType::Sram, &initial, false);
            let actual = machine.check_import(&snapshot, test_checksum);
            assert_eq!(
                actual, expected,
                "case {label} with checksum check {test_checksum}"
            );
        }
    }

    // A corrupted trailing checksum is ignored when checksum checking is off.
    let mut bad_checksum = build_sharkport(&base_header, &payload, Some(0x1234_5678));
    let checksum_offset = bad_checksum.len() - 4;
    bad_checksum[checksum_offset..].copy_from_slice(&1u32.to_le_bytes());
    for (test_checksum, expected) in [(false, true), (true, false)] {
        let machine = Machine::new(cartridge, SavedataType::Sram, &initial, false);
        assert_eq!(machine.check_import(&bad_checksum, test_checksum), expected);
    }

    // A corrupted payload byte fails only the checksum check.
    let mut bad_payload = build_sharkport(&base_header, &payload, None);
    let payload_offset = bad_payload.len() - payload.len() - 4;
    bad_payload[payload_offset] ^= 0xFF;
    for (test_checksum, expected) in [(false, true), (true, false)] {
        let machine = Machine::new(cartridge, SavedataType::Sram, &initial, false);
        assert_eq!(machine.check_import(&bad_payload, test_checksum), expected);
    }
}

#[test]
fn gsv_parse_matches_c() {
    let cartridge = Cartridge::ascii();
    let ident = &cartridge.title_id[..GSV_IDENT_SIZE];
    let mut corpus = Vec::new();

    let known_types = [
        (2u32, GBA_SIZE_SRAM),
        (3, GBA_SIZE_EEPROM512),
        (4, GBA_SIZE_EEPROM),
        (5, GBA_SIZE_FLASH512),
        (6, GBA_SIZE_FLASH1M),
    ];
    for (save_type, size) in known_types {
        let payload = patterned(size, save_type as u8);
        let valid = build_gsv(save_type, &payload, ident, GSV_FOOTER);
        assert_eq!(gsv_payload_size(&valid), size as i32);
        corpus.push(valid.clone());
        corpus.push(valid[..valid.len() - 1].to_vec());
        let mut extended = valid.clone();
        extended.extend_from_slice(&[7, 8, 9]);
        corpus.push(extended);
        // Header type replaced with an unknown word: the size becomes "rest of file".
        let mut unknown = valid.clone();
        unknown[0x1C..0x20].copy_from_slice(&0x99u32.to_le_bytes());
        corpus.push(unknown);
    }

    for &save_type in &[0u32, 1, 7, 8, 0xFFFF_FFFF] {
        for &payload_len in &[0usize, 1, 0x1FF, 0x200, 0x2000, 0x1_0000, 0x2_0000, 0x2_0001] {
            let unknown = build_gsv(
                save_type,
                &patterned(payload_len, 0x7B),
                ident,
                GSV_FOOTER,
            );
            assert_eq!(gsv_payload_size(&unknown), payload_len as i32);
            corpus.push(unknown);
        }
    }

    let valid = build_gsv(5, &patterned(GBA_SIZE_FLASH512, 9), ident, GSV_FOOTER);
    for &len in &[
        0usize, 1, 7, 8, 11, 12, 13, 0x18, 0x20, 0x100, 0x420, 0x42B, 0x42C, 0x42F, 0x430, 0x431,
        0x431 + 0x100,
    ] {
        corpus.push(valid[..len.min(valid.len())].to_vec());
    }
    for &offset in &[
        0usize, 1, 7, 8, 11, 12, 13, 23, 24, 27, 28, 29, 30, 31, 32, 0x42C, 0x42D, 0x42E, 0x42F,
        0x430, 0x431,
    ] {
        if offset < valid.len() {
            let mut mutated = valid.clone();
            mutated[offset] ^= 0xFF;
            corpus.push(mutated);
        }
    }
    corpus.push(build_gsv(5, &patterned(GBA_SIZE_FLASH512, 9), ident, *b"xV4\x13"));
    corpus.push(build_gsv(5, &patterned(GBA_SIZE_FLASH512, 9), ident, *b"XV4\x12"));

    let mut rng = Lcg::new(0xA5A5_1234);
    for _ in 0..200 {
        let len = (rng.next_u32() % 0x600) as usize;
        let mut random = vec![0u8; len];
        for byte in &mut random {
            *byte = rng.next_byte();
        }
        corpus.push(random);
    }
    for _ in 0..120 {
        let len = 0x430 + (rng.next_u32() % 0x300) as usize;
        let mut random = vec![0u8; len];
        random[..8].copy_from_slice(GSV_HEADER);
        for byte in &mut random[8..] {
            *byte = rng.next_byte();
        }
        random[0x42C..0x430].copy_from_slice(&GSV_FOOTER);
        corpus.push(random);
    }
    for _ in 0..80 {
        let mut random = valid.clone();
        for _ in 0..4 {
            let offset = (rng.next_u32() as usize) % random.len();
            random[offset] = rng.next_byte();
        }
        corpus.push(random);
    }

    for snapshot in &corpus {
        compare_gsv_parse(snapshot);
    }

    // The known-type snapshot is accepted and carries exactly the declared bytes.
    let parsed = gsv_get_payload(&valid, false).expect("valid GSV header");
    assert_eq!(&parsed.ident[..], ident);
    assert_eq!(parsed.payload.len(), GBA_SIZE_FLASH512);
}

#[test]
fn gsv_imports_match_c_across_types() {
    let cartridge = Cartridge::ascii();
    let ident = &cartridge.title_id[..GSV_IDENT_SIZE];
    let initial = patterned(SAVE_CAPACITY, 0x22);
    let known = [
        (2u32, GBA_SIZE_SRAM),
        (3, GBA_SIZE_EEPROM512),
        (4, GBA_SIZE_EEPROM),
        (5, GBA_SIZE_FLASH512),
        (6, GBA_SIZE_FLASH1M),
    ];

    for (gsv_type, size) in known {
        let snapshot = build_gsv(gsv_type, &patterned(size, gsv_type as u8), ident, GSV_FOOTER);
        for save_type in ALL_SAVE_TYPES {
            for backing in [false, true] {
                for test_checksum in [false, true] {
                    let machine = Machine::new(cartridge, save_type, &initial, backing);
                    let imported = machine.check_import_gsv(&snapshot, test_checksum);
                    let expected =
                        !matches!(save_type, SavedataType::ForceNone | SavedataType::AutoDetect);
                    assert_eq!(
                        imported, expected,
                        "GSV type {gsv_type} into {save_type:?}, backing {backing}"
                    );
                }
            }
        }
    }

    // Unknown type word: the payload is the rest of the file, so 0x2000 bytes reach the
    // EEPROM-sized byte-swap branch even for an SRAM host.
    let unknown = build_gsv(0x99, &patterned(0x2000, 0x55), ident, GSV_FOOTER);
    for save_type in [SavedataType::Sram, SavedataType::Eeprom, SavedataType::Flash512] {
        let machine = Machine::new(cartridge, save_type, &initial, true);
        assert!(machine.check_import_gsv(&unknown, false));
    }

    // Unknown type with an oversized remainder is rejected before allocating the payload.
    let oversized = build_gsv(0x99, &patterned(GBA_SIZE_FLASH1M + 1, 1), ident, GSV_FOOTER);
    let machine = Machine::new(cartridge, SavedataType::Sram, &initial, false);
    assert!(!machine.check_import_gsv(&oversized, false));

    // Ident mismatches leave the machine untouched.
    let mut other_cartridge = Cartridge::ascii();
    other_cartridge.title_id[0] ^= 1;
    let mismatched = build_gsv(
        2,
        &patterned(GBA_SIZE_SRAM, 1),
        &other_cartridge.title_id[..GSV_IDENT_SIZE],
        GSV_FOOTER,
    );
    let machine = Machine::new(cartridge, SavedataType::Sram, &initial, true);
    assert!(!machine.check_import_gsv(&mismatched, false));

    // Truncated payloads are rejected by both.
    let truncated = {
        let mut bytes = build_gsv(5, &patterned(GBA_SIZE_FLASH512, 1), ident, GSV_FOOTER);
        bytes.pop();
        bytes
    };
    let machine = Machine::new(cartridge, SavedataType::Flash512, &initial, false);
    assert!(!machine.check_import_gsv(&truncated, false));
}
