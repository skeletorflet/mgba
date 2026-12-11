//! State extdata and the savestate extdata container, from `src/core/serialize.c`.
//!
//! The format has no magic or version field: a savestate is the core's opaque state followed
//! by a table of 16-byte little-endian headers (`u32` tag, `i32` size, `i64` file offset) and a
//! zeroed sentinel header, then each item's bytes. Offsets are absolute file positions.

use std::io::SeekFrom;

use mgba_util::vfs::VFile;

/// `EXTDATA_NONE`: the sentinel tag that terminates the header table.
pub const EXTDATA_NONE: u32 = 0;
/// `EXTDATA_SCREENSHOT`.
pub const EXTDATA_SCREENSHOT: u32 = 1;
/// `EXTDATA_SAVEDATA`.
pub const EXTDATA_SAVEDATA: u32 = 2;
/// `EXTDATA_CHEATS`.
pub const EXTDATA_CHEATS: u32 = 3;
/// `EXTDATA_RTC`.
pub const EXTDATA_RTC: u32 = 4;
/// `EXTDATA_SCREENSHOT_DIMENSIONS`.
pub const EXTDATA_SCREENSHOT_DIMENSIONS: u32 = 5;
/// `EXTDATA_SUBSYSTEM_START`: the first tag reserved for core subsystems.
pub const EXTDATA_SUBSYSTEM_START: u32 = 0x40;
/// `EXTDATA_SUBSYSTEM_MAX`: the last tag reserved for core subsystems.
pub const EXTDATA_SUBSYSTEM_MAX: u32 = 0x7F;
/// `EXTDATA_META_TIME`.
pub const EXTDATA_META_TIME: u32 = 0x101;
/// `EXTDATA_META_CREATOR`.
pub const EXTDATA_META_CREATOR: u32 = 0x102;
/// `EXTDATA_MAX`: the upper bound; tags at or above it are ignored.
pub const EXTDATA_MAX: usize = 0x103;

/// Size of an `mStateExtdataHeader` in its little-endian encoding.
const HEADER_SIZE: usize = 16;

/// An owned `struct mStateExtdata`, the per-tag payloads bundled into a savestate.
///
/// The C API frees items through their `clean` callback; here each payload is an owned
/// [`Vec<u8>`] and dropping the container frees every item. The C API's item `size` field is
/// implied by the vector length.
pub struct StateExtdata {
    data: [Option<Vec<u8>>; EXTDATA_MAX],
}

impl StateExtdata {
    /// `mStateExtdataInit`: an empty extdata set.
    #[must_use]
    pub fn new() -> Self {
        Self {
            data: std::array::from_fn(|_| None),
        }
    }

    /// `mStateExtdataDeinit`: drops every item, leaving the set empty and reusable.
    pub fn clear(&mut self) {
        self.data.fill(None);
    }

    /// `mStateExtdataPut`: stores `data` under `tag`, replacing and dropping any previous item.
    ///
    /// Tags [`EXTDATA_NONE`] and at or above [`EXTDATA_MAX`] are ignored, exactly as the C
    /// function returns early for them. Returns whether the item was stored.
    pub fn put(&mut self, tag: u32, data: Vec<u8>) -> bool {
        if tag == EXTDATA_NONE || tag >= EXTDATA_MAX as u32 {
            return false;
        }
        self.data[tag as usize] = Some(data);
        true
    }

    /// `mStateExtdataGet`: looks up `tag`.
    ///
    /// The C function returns `true` for every in-range tag, including tags whose slot was
    /// never filled; those come back with a null data pointer and a zero size. The returned
    /// view reproduces that: `Some` iff the tag is in range, and [`StateExtdataItem::data`] is
    /// `None` for an unfilled slot.
    #[must_use]
    pub fn get(&self, tag: u32) -> Option<StateExtdataItem<'_>> {
        if tag == EXTDATA_NONE || tag >= EXTDATA_MAX as u32 {
            return None;
        }
        Some(StateExtdataItem {
            data: self.data[tag as usize].as_deref(),
        })
    }

    /// The raw payload stored under `tag`, or `None` when the slot is empty or the tag is out
    /// of range.
    #[must_use]
    pub fn payload(&self, tag: u32) -> Option<&[u8]> {
        self.get(tag)?.data()
    }

    /// `mStateExtdataSerialize`: writes the header table and every item at the current file
    /// position.
    ///
    /// With no items the function is a no-op that reports success, matching the C early return.
    /// The C caller ignores the result; it is reported here so corrupted or failing VFiles stay
    /// diagnosable.
    pub fn serialize(&self, vf: &mut dyn VFile) -> bool {
        let mut size = HEADER_SIZE;
        for item in &self.data[1..] {
            if item.is_some() {
                size += HEADER_SIZE;
            }
        }
        if size == HEADER_SIZE {
            return true;
        }

        let position = match vf.seek(SeekFrom::Current(0)) {
            Ok(position) => position,
            Err(_) => return false,
        };
        let mut position = position + size as u64;

        let mut header = Vec::with_capacity(size);
        for (tag, item) in self.data.iter().enumerate().skip(1) {
            let Some(data) = item else {
                continue;
            };
            header.extend_from_slice(&(tag as u32).to_le_bytes());
            header.extend_from_slice(&(data.len() as i32).to_le_bytes());
            header.extend_from_slice(&(position as i64).to_le_bytes());
            position += data.len() as u64;
        }
        // The sentinel header is all zeroes: tag EXTDATA_NONE.
        header.resize(size, 0);

        if vf.write(&header).ok() != Some(header.len()) {
            return false;
        }
        for item in self.data.iter().skip(1) {
            let Some(data) = item else {
                continue;
            };
            if vf.write(data).ok() != Some(data.len()) {
                return false;
            }
        }
        true
    }

    /// `mStateExtdataDeserialize`: reads a header table from the current position and replaces
    /// the items it names.
    ///
    /// The C control flow, including its quirks, is preserved: out-of-range tags skip to the
    /// next header, non-positive sizes leave the file positioned at the item's offset, duplicate
    /// tags replace earlier items, and an unreadable header ends the function with `false`.
    pub fn deserialize(&mut self, vf: &mut dyn VFile) -> bool {
        loop {
            let mut buffer = [0u8; HEADER_SIZE];
            if vf.read(&mut buffer).ok() != Some(HEADER_SIZE) {
                return false;
            }
            let tag = u32::from_le_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]);
            let size = i32::from_le_bytes([buffer[4], buffer[5], buffer[6], buffer[7]]);
            let offset = i64::from_le_bytes([
                buffer[8], buffer[9], buffer[10], buffer[11], buffer[12], buffer[13], buffer[14],
                buffer[15],
            ]);

            if tag == EXTDATA_NONE {
                break;
            }
            if tag >= EXTDATA_MAX as u32 {
                continue;
            }

            let position = match vf.seek(SeekFrom::Current(0)) {
                Ok(position) => position,
                Err(_) => return false,
            };
            if offset < 0 {
                return false;
            }
            if vf.seek(SeekFrom::Start(offset as u64)).is_err() {
                return false;
            }
            if size <= 0 {
                continue;
            }

            let size = size as usize;
            let mut data = Vec::new();
            if data.try_reserve_exact(size).is_err() {
                continue;
            }
            data.resize(size, 0);
            if vf.read(&mut data).ok() != Some(size) {
                continue;
            }
            self.put(tag, data);
            // The C code ignores the result of restoring the header-table position.
            let _ = vf.seek(SeekFrom::Start(position));
        }
        true
    }
}

impl Default for StateExtdata {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for StateExtdata {
    fn drop(&mut self) {
        self.clear();
    }
}

/// A borrowed `struct mStateExtdataItem`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateExtdataItem<'a> {
    data: Option<&'a [u8]>,
}

impl<'a> StateExtdataItem<'a> {
    /// The item's bytes, or `None` when the slot in the C struct holds a null data pointer.
    #[must_use]
    pub fn data(self) -> Option<&'a [u8]> {
        self.data
    }

    /// The C item size, which is zero for an unfilled slot.
    #[must_use]
    pub fn size(self) -> i32 {
        self.data.map_or(0, |data| data.len() as i32)
    }
}
