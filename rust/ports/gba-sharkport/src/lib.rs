#![forbid(unsafe_code)]
//! Rust port of mGBA's GameShark/Xploder save snapshot unit (`src/gba/sharkport.c`).
//!
//! The C original reads and writes snapshots through a `struct VFile` and mutates a live
//! `struct GBA` (`memory.rom` for the cartridge header and `memory.savedata` for the save
//! medium). This port separates the two:
//!
//! - Snapshot parsing works on a borrowed byte slice ([`sharkport_payload_size`],
//!   [`sharkport_get_payload`], [`gsv_payload_size`], [`gsv_get_payload`]). The loader never
//!   seeks, so a truncated or oversized file simply fails the same way the C `VFile` reads do.
//! - Everything that lives in the machine is behind [`SharkPortHost`]: the cartridge title and
//!   header bytes, the save hardware type and size, the save medium bytes, its optional backing
//!   file sync, and the export timestamp.
//!
//! The port covers both containers handled by the C file:
//!
//! - SharkPort (`SharkPortSave`): length-prefixed fields, a 0x1C-byte payload header, the
//!   payload itself and a trailing checksum. Both import and export are implemented.
//! - GameShark Advance SP / Xploder (`ADVSAVEG`): a 0x424-byte header with a 12-byte cartridge
//!   ident and a save-type word, then the payload at 0x430. Only import exists; the C file
//!   notes that the GSV checksum format is unknown, so its `testChecksum` argument is unused.
//!
//! Two C quirks are reproduced deliberately because snapshots in the wild depend on them:
//!
//! - An 8 KiB or 512 B payload is stored byte-swapped within each 8-byte group, and import
//!   decides this from the clamped payload size, not from the save type.
//! - The exported checksum treats the 0x1C-byte header as signed `char`, while the imported
//!   checksum treats it as `uint8_t`. A title or maker byte with the high bit set therefore
//!   produces an export that its own checksum verification rejects; the differential tests
//!   cover that asymmetry.
//!
//! One safe divergence: a GSV header whose type is unknown and whose payload size computes to a
//! negative value is rejected here. The C code feeds that negative `int` to `malloc`/`read` as
//! a huge `size_t`, which is undefined behaviour for a short file.

/// SharkPort magic string (`SHARKPORT_HEADER`), prefixed by its length.
pub const SHARKPORT_HEADER: &[u8; 13] = b"SharkPortSave";
/// Length of [`SHARKPORT_HEADER`].
pub const SHARKPORT_HEADER_LEN: usize = SHARKPORT_HEADER.len();
/// Constant word following the magic string (`0x000F0000`).
pub const SHARKPORT_CONSTANT: u32 = 0x000F_0000;
/// Size of the payload header (`0x1C`).
pub const SHARKPORT_HEADER_SIZE: usize = 0x1C;
/// Maximum timestamp text the header can hold: the 0x1C-byte header minus its length prefix.
pub const SHARKPORT_TIMESTAMP_SIZE: usize = SHARKPORT_HEADER_SIZE - 4;
/// Longest payload the C payload-size guard accepts.
pub const SHARKPORT_MAX_PAYLOAD: usize = GBA_SIZE_FLASH1M;

/// GSV magic string (`GSV_HEADER`).
pub const GSV_HEADER: &[u8; 8] = b"ADVSAVEG";
/// GSV footer that closes the 0x424-byte header (`GSV_FOOTER`).
pub const GSV_FOOTER: [u8; 4] = [b'x', b'V', b'4', 0x12];
/// GSV cartridge ident offset (`GSV_IDENT_OFFSET`).
pub const GSV_IDENT_OFFSET: usize = 0xC;
/// GSV payload offset (`GSV_PAYLOAD_OFFSET`).
pub const GSV_PAYLOAD_OFFSET: usize = 0x430;
/// Bytes of cartridge title stored as the GSV ident.
pub const GSV_IDENT_SIZE: usize = 12;
/// Size of the GSV header structure, from the ident to the footer.
pub const GSV_HEADER_SIZE: usize = GSV_PAYLOAD_OFFSET - GSV_IDENT_OFFSET;

/// Size of an SRAM save (`GBA_SIZE_SRAM`).
pub const GBA_SIZE_SRAM: usize = 0x8000;
/// Size of a 512 KiB SRAM save (`GBA_SIZE_SRAM512`).
pub const GBA_SIZE_SRAM512: usize = 0x1_0000;
/// Size of a 512 KiB Flash save (`GBA_SIZE_FLASH512`).
pub const GBA_SIZE_FLASH512: usize = 0x1_0000;
/// Size of a 1 MiB Flash save (`GBA_SIZE_FLASH1M`).
pub const GBA_SIZE_FLASH1M: usize = 0x2_0000;
/// Size of an 8 KiB EEPROM save (`GBA_SIZE_EEPROM`).
pub const GBA_SIZE_EEPROM: usize = 0x2000;
/// Size of a 512 B EEPROM save (`GBA_SIZE_EEPROM512`).
pub const GBA_SIZE_EEPROM512: usize = 0x200;

/// Save hardware type (`enum GBASavedataType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SavedataType {
    /// No type detected yet (`GBA_SAVEDATA_AUTODETECT`).
    #[default]
    AutoDetect,
    /// Save hardware explicitly disabled (`GBA_SAVEDATA_FORCE_NONE`).
    ForceNone,
    /// 32 KiB SRAM (`GBA_SAVEDATA_SRAM`).
    Sram,
    /// 64 KiB Flash (`GBA_SAVEDATA_FLASH512`).
    Flash512,
    /// 128 KiB Flash (`GBA_SAVEDATA_FLASH1M`).
    Flash1m,
    /// 8 KiB EEPROM (`GBA_SAVEDATA_EEPROM`).
    Eeprom,
    /// 512 B EEPROM (`GBA_SAVEDATA_EEPROM512`).
    Eeprom512,
    /// 64 KiB SRAM (`GBA_SAVEDATA_SRAM512`).
    Sram512,
}

impl SavedataType {
    /// Converts the C enum value (auto-detect is `-1`).
    #[must_use]
    pub const fn from_raw(value: i32) -> Self {
        match value {
            -1 => Self::AutoDetect,
            0 => Self::ForceNone,
            1 => Self::Sram,
            2 => Self::Flash512,
            3 => Self::Flash1m,
            4 => Self::Eeprom,
            5 => Self::Eeprom512,
            6 => Self::Sram512,
            _ => Self::AutoDetect,
        }
    }

    /// The C enum value.
    #[must_use]
    pub const fn raw(self) -> i32 {
        match self {
            Self::AutoDetect => -1,
            Self::ForceNone => 0,
            Self::Sram => 1,
            Self::Flash512 => 2,
            Self::Flash1m => 3,
            Self::Eeprom => 4,
            Self::Eeprom512 => 5,
            Self::Sram512 => 6,
        }
    }

    /// The fixed save size, or `None` for auto-detect and force-none (`GBASavedataSize`).
    #[must_use]
    pub const fn capacity(self) -> Option<usize> {
        match self {
            Self::Sram => Some(GBA_SIZE_SRAM),
            Self::Sram512 => Some(GBA_SIZE_SRAM512),
            Self::Flash512 => Some(GBA_SIZE_FLASH512),
            Self::Flash1m => Some(GBA_SIZE_FLASH1M),
            Self::Eeprom => Some(GBA_SIZE_EEPROM),
            Self::Eeprom512 => Some(GBA_SIZE_EEPROM512),
            Self::AutoDetect | Self::ForceNone => None,
        }
    }
}

/// The machine state `sharkport.c` reads and writes.
///
/// The C code reaches into `gba->memory.rom` for the 16 bytes at the cartridge title, the header
/// checksum and the maker code, and into `gba->memory.savedata` for its type, size, data mapping
/// and `VFile`. Implementors own those bytes; the port only asks for the pieces it needs.
pub trait SharkPortHost {
    /// The 16 bytes starting at the cartridge title: `char title[12]` followed by the 4-byte
    /// game code (`struct GBACartridge::id`). `sharkport.c` copies this region verbatim.
    fn cartridge_title_id(&self) -> [u8; 16];

    /// The cartridge header checksum (`struct GBACartridge::checksum`).
    fn cartridge_checksum(&self) -> u8;

    /// The cartridge maker code (`struct GBACartridge::maker`); only its low byte is stored.
    fn cartridge_maker(&self) -> u16;

    /// Current save hardware type (`gba->memory.savedata.type`).
    fn savedata_type(&self) -> SavedataType;

    /// Current save size (`GBASavedataSize`). Auto-detect normally reports the backing file size.
    fn savedata_size(&self) -> usize;

    /// Replaces the save hardware type (`GBASavedataForceType`).
    fn force_savedata_type(&mut self, savedata_type: SavedataType);

    /// Whether the save medium has a backing file (`gba->memory.savedata.vf != NULL`).
    fn has_savedata_backing(&self) -> bool;

    /// Reads bytes at `offset` of the save medium. The data mapping must cover
    /// [`Self::savedata_size`]; returns `false` if it does not.
    fn read_savedata(&self, offset: usize, out: &mut [u8]) -> bool;

    /// Writes bytes at `offset` of the save medium. The data mapping must cover
    /// [`Self::savedata_size`]; returns `false` if it does not.
    fn write_savedata(&mut self, offset: usize, data: &[u8]) -> bool;

    /// Flushes `size` bytes of the save medium to its backing file (`vf->sync`).
    fn sync_savedata(&mut self, size: usize);

    /// Formats the SharkPort timestamp with the C format `"%m/%d/%Y %I:%M:%S %p"` into `out`
    /// and returns its length. The C code writes at most [`SHARKPORT_TIMESTAMP_SIZE`] bytes.
    fn format_timestamp(&self, out: &mut [u8; SHARKPORT_TIMESTAMP_SIZE]) -> usize;
}

/// A parsed SharkPort payload: the 0x1C-byte header and the save bytes it carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharkPortPayload {
    /// Payload header (`title[12]`, `id`, padding, checksum, maker, and the `1` marker).
    pub header: [u8; SHARKPORT_HEADER_SIZE],
    /// Save bytes exactly as stored in the snapshot, not yet clamped to the save size.
    pub payload: Vec<u8>,
}

/// A parsed GSV payload: the 12-byte cartridge ident and the save bytes it carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GsvPayload {
    /// Cartridge title compared by [`import_gsv`].
    pub ident: [u8; GSV_IDENT_SIZE],
    /// Save bytes exactly as stored in the snapshot, not yet clamped to the save size.
    pub payload: Vec<u8>,
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_i32(data: &[u8], offset: usize) -> Option<i32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn take(data: &[u8], offset: usize, len: usize) -> Option<&[u8]> {
    data.get(offset..offset.checked_add(len)?)
}

/// Advances the SharkPort checksum with one byte, using the C expression
/// `checksum += byte << (checksum % 24)`.
fn add_checksum(checksum: u32, byte: u32) -> u32 {
    checksum.wrapping_add(byte.wrapping_shl(checksum % 24))
}

fn checksum_import(header: &[u8; SHARKPORT_HEADER_SIZE], payload: &[u8]) -> u32 {
    let mut checksum = 0;
    // The verified header is `uint8_t` in the C function.
    for &byte in header {
        checksum = add_checksum(checksum, u32::from(byte));
    }
    // The payload pointer is `int8_t*`, so the C shift sees sign-extended bytes.
    for &byte in payload {
        checksum = add_checksum(checksum, i32::from(byte as i8) as u32);
    }
    checksum
}

fn checksum_export(header: &[u8; SHARKPORT_HEADER_SIZE], payload: &[u8]) -> u32 {
    let mut checksum = 0;
    // The exported header is a `char` buffer, signed on the C targets mGBA builds for.
    for &byte in header {
        checksum = add_checksum(checksum, i32::from(byte as i8) as u32);
    }
    for &byte in payload {
        checksum = add_checksum(checksum, i32::from(byte as i8) as u32);
    }
    checksum
}

/// Parses the SharkPort field chain and returns the declared payload size and the offset of the
/// payload header.
///
/// Mirrors `GBASavedataSharkPortPayloadSize`: the four leading fields, three skipped length-
/// prefixed fields, then the payload size. A `None` here is the C return value `0`.
fn sharkport_payload_size_at(data: &[u8]) -> Option<(i32, usize)> {
    let mut offset = 0;

    let header_len = read_i32(data, offset)?;
    offset = offset.checked_add(4)?;
    if header_len != SHARKPORT_HEADER_LEN as i32 {
        return None;
    }
    if take(data, offset, SHARKPORT_HEADER_LEN)? != SHARKPORT_HEADER {
        return None;
    }
    offset = offset.checked_add(SHARKPORT_HEADER_LEN)?;

    if read_u32(data, offset)? != SHARKPORT_CONSTANT {
        return None;
    }
    offset = offset.checked_add(4)?;

    // Skip the first three length-prefixed fields. The C seeks are relative, and a negative
    // length is allowed as long as the resulting position stays non-negative, so mirror the
    // signed arithmetic instead of rejecting negative skips outright.
    for _ in 0..3 {
        let skip = read_i32(data, offset)?;
        if skip == i32::MIN {
            // `_vfmSeek` rejects `INT_MIN` explicitly to avoid negating it.
            return None;
        }
        offset = offset.checked_add(4)?;
        let position = i64::try_from(offset).ok()?.checked_add(i64::from(skip))?;
        if position < 0 {
            return None;
        }
        offset = usize::try_from(position).ok()?;
    }

    Some((read_i32(data, offset)?, offset.checked_add(4)?))
}

/// Declared SharkPort payload size, zero when the snapshot is malformed
/// (`GBASavedataSharkPortPayloadSize`).
#[must_use]
pub fn sharkport_payload_size(data: &[u8]) -> i32 {
    sharkport_payload_size_at(data).map_or(0, |(size, _)| size)
}

/// Extracts the header and save bytes from a SharkPort snapshot
/// (`GBASavedataSharkPortGetPayload`).
///
/// The C size guard accepts payload sizes in `0x1C..=GBA_SIZE_FLASH1M + 0x1C`; the returned
/// payload is that size minus the header. `test_checksum` enables the trailing checksum check.
#[must_use]
pub fn sharkport_get_payload(data: &[u8], test_checksum: bool) -> Option<SharkPortPayload> {
    let (size, offset) = sharkport_payload_size_at(data)?;
    let max_size = (SHARKPORT_MAX_PAYLOAD + SHARKPORT_HEADER_SIZE) as i32;
    if size < SHARKPORT_HEADER_SIZE as i32 || size > max_size {
        return None;
    }
    let size = size as usize;
    let payload_size = size - SHARKPORT_HEADER_SIZE;

    let header: [u8; SHARKPORT_HEADER_SIZE] =
        take(data, offset, SHARKPORT_HEADER_SIZE)?.try_into().ok()?;
    let payload = take(data, offset + SHARKPORT_HEADER_SIZE, payload_size)?.to_vec();
    let stored_checksum = read_u32(data, offset + size)?;

    if test_checksum && checksum_import(&header, &payload) != stored_checksum {
        return None;
    }

    Some(SharkPortPayload { header, payload })
}

/// Applies an already-extracted payload to the save medium (`_importSavedata`).
///
/// Handles the Flash 64 KiB to 128 KiB promotion, size clamping for the current save type, the
/// EEPROM 8-byte group byte swap, and the backing-file sync.
fn import_savedata<H: SharkPortHost + ?Sized>(host: &mut H, payload: &[u8]) -> bool {
    let mut size = payload.len();
    match host.savedata_type() {
        SavedataType::ForceNone | SavedataType::AutoDetect => return false,
        SavedataType::Flash512 => {
            if size > GBA_SIZE_FLASH512 {
                host.force_savedata_type(SavedataType::Flash1m);
            }
            // Fall through to the clamp after a promotion, like the C switch.
            if size > host.savedata_size() {
                size = host.savedata_size();
            }
        }
        _ => {
            if size > host.savedata_size() {
                size = host.savedata_size();
            }
        }
    }

    if size == GBA_SIZE_EEPROM || size == GBA_SIZE_EEPROM512 {
        let mut block = [0u8; 8];
        let mut offset = 0;
        while offset < size {
            let lo = u32::from_be_bytes(payload[offset..offset + 4].try_into().expect("4 bytes"));
            let hi =
                u32::from_be_bytes(payload[offset + 4..offset + 8].try_into().expect("4 bytes"));
            block[..4].copy_from_slice(&hi.to_le_bytes());
            block[4..].copy_from_slice(&lo.to_le_bytes());
            host.write_savedata(offset, &block);
            offset += 8;
        }
    } else {
        host.write_savedata(0, &payload[..size]);
    }

    if host.has_savedata_backing() {
        host.sync_savedata(size);
    }
    true
}

fn sharkport_header<H: SharkPortHost + ?Sized>(host: &H) -> [u8; SHARKPORT_HEADER_SIZE] {
    let mut header = [0u8; SHARKPORT_HEADER_SIZE];
    header[..16].copy_from_slice(&host.cartridge_title_id());
    header[0x12] = host.cartridge_checksum();
    header[0x13] = host.cartridge_maker() as u8;
    header[0x14] = 1;
    header
}

/// Imports a SharkPort snapshot into the save medium (`GBASavedataImportSharkPort`).
///
/// Besides the payload checksum, the 0x1C-byte header is compared against the cartridge title,
/// checksum and maker. With `test_checksum == false` only the first 0xF bytes are compared
/// (the title plus the first three game-code bytes), so the header checksum, maker and marker
/// are not checked.
pub fn import_sharkport<H: SharkPortHost + ?Sized>(
    host: &mut H,
    data: &[u8],
    test_checksum: bool,
) -> bool {
    let Some(parsed) = sharkport_get_payload(data, test_checksum) else {
        return false;
    };

    let expected = sharkport_header(host);
    let compare_len = if test_checksum { SHARKPORT_HEADER_SIZE } else { 0xF };
    if expected[..compare_len] != parsed.header[..compare_len] {
        return false;
    }

    import_savedata(host, &parsed.payload)
}

/// Exports the save medium as a SharkPort snapshot (`GBASavedataExportSharkPort`).
///
/// Returns `None` where the C function returns `false`. The output is fully deterministic for a
/// given host: the timestamp comes from [`SharkPortHost::format_timestamp`].
#[must_use]
pub fn export_sharkport<H: SharkPortHost + ?Sized>(host: &H) -> Option<Vec<u8>> {
    let savedata_size = host.savedata_size();
    if savedata_size == 0 {
        // The C code rejects a payload of exactly 0x1C bytes.
        return None;
    }

    let title_id = host.cartridge_title_id();
    let header = sharkport_header(host);
    let mut timestamp = [0u8; SHARKPORT_TIMESTAMP_SIZE];
    let timestamp_len = host
        .format_timestamp(&mut timestamp)
        .min(SHARKPORT_TIMESTAMP_SIZE);

    let capacity = 4
        + SHARKPORT_HEADER_LEN
        + 4
        + 4
        + 12
        + 4
        + timestamp_len
        + 4
        + 4
        + SHARKPORT_HEADER_SIZE
        + savedata_size
        + 4;
    let mut out = Vec::with_capacity(capacity);

    out.extend_from_slice(&(SHARKPORT_HEADER_LEN as u32).to_le_bytes());
    out.extend_from_slice(SHARKPORT_HEADER);
    out.extend_from_slice(&SHARKPORT_CONSTANT.to_le_bytes());
    out.extend_from_slice(&12u32.to_le_bytes());
    out.extend_from_slice(&title_id[..12]);
    out.extend_from_slice(&(timestamp_len as u32).to_le_bytes());
    out.extend_from_slice(&timestamp[..timestamp_len]);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&((SHARKPORT_HEADER_SIZE + savedata_size) as u32).to_le_bytes());
    out.extend_from_slice(&header);

    let payload_start = out.len();
    out.resize(payload_start + savedata_size, 0);
    let payload = &mut out[payload_start..];
    if !host.read_savedata(0, payload) {
        return None;
    }

    if host.savedata_type() == SavedataType::Eeprom {
        for group in payload.as_chunks_mut::<8>().0 {
            group.reverse();
        }
    }
    let checksum = checksum_export(&header, payload);
    out.extend_from_slice(&checksum.to_le_bytes());
    Some(out)
}

fn default_gsv_payload_size(data_len: usize) -> i32 {
    // `vf->size(vf) - GSV_PAYLOAD_OFFSET`, truncating to the C `int` return type.
    (data_len as i64 - GSV_PAYLOAD_OFFSET as i64) as i32
}

/// Declared GSV payload size, zero when the header is malformed (`GBASavedataGSVPayloadSize`).
///
/// Known type words map to fixed save sizes: 2 SRAM, 3 EEPROM512, 4 EEPROM, 5 Flash512 and
/// 6 Flash1M. Any other word falls back to the rest of the file after the header.
#[must_use]
pub fn gsv_payload_size(data: &[u8]) -> i32 {
    let Some(magic) = take(data, 0, GSV_HEADER.len()) else {
        return 0;
    };
    if magic != GSV_HEADER {
        return 0;
    }
    // Skip the unknown checksum.
    if take(data, GSV_HEADER.len(), 4).is_none() {
        return 0;
    }
    let Some(header) = take(data, GSV_IDENT_OFFSET, GSV_HEADER_SIZE) else {
        return 0;
    };
    let footer_start = GSV_HEADER_SIZE - GSV_FOOTER.len();
    if header[footer_start..] != GSV_FOOTER {
        return 0;
    }

    let save_type = read_u32(header, 0x10).expect("type word") as i32;
    match save_type {
        2 => GBA_SIZE_SRAM as i32,
        3 => GBA_SIZE_EEPROM512 as i32,
        4 => GBA_SIZE_EEPROM as i32,
        5 => GBA_SIZE_FLASH512 as i32,
        6 => GBA_SIZE_FLASH1M as i32,
        _ => default_gsv_payload_size(data.len()),
    }
}

/// Extracts the cartridge ident and save bytes from a GSV snapshot
/// (`GBASavedataGSVGetPayload`).
///
/// The C checksum argument is unused because the GSV checksum format is unknown; it is accepted
/// for API parity. Sizes outside `1..=GBA_SIZE_FLASH1M` are rejected.
#[must_use]
pub fn gsv_get_payload(data: &[u8], _test_checksum: bool) -> Option<GsvPayload> {
    let size = gsv_payload_size(data);
    if size <= 0 || size as usize > GBA_SIZE_FLASH1M {
        return None;
    }
    let ident: [u8; GSV_IDENT_SIZE] = take(data, GSV_IDENT_OFFSET, GSV_IDENT_SIZE)?
        .try_into()
        .ok()?;
    let payload = take(data, GSV_PAYLOAD_OFFSET, size as usize)?.to_vec();
    Some(GsvPayload { ident, payload })
}

/// Imports a GameShark Advance SP / Xploder snapshot (`GBASavedataImportGSV`).
///
/// The 12-byte ident must match the cartridge title; the payload then goes through the same
/// clamping and byte-swap path as SharkPort. The C `testChecksum` argument is unused.
pub fn import_gsv<H: SharkPortHost + ?Sized>(
    host: &mut H,
    data: &[u8],
    test_checksum: bool,
) -> bool {
    let Some(parsed) = gsv_get_payload(data, test_checksum) else {
        return false;
    };
    if parsed.ident != host.cartridge_title_id()[..GSV_IDENT_SIZE] {
        return false;
    }
    import_savedata(host, &parsed.payload)
}
