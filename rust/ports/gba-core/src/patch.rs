//! IPS/UPS patch application, the `loadPatch` + `GBAApplyPatch` path of `_GBACoreLoadPatch`.
//!
//! `util/patch.c` dispatches to `patch-ips.c` and `patch-ups.c`; the resulting `struct Patch`
//! reports an output size and applies to the ROM buffer. [`Patch`] is the safe-Rust equivalent:
//! [`Patch::parse`] recognises either container, [`Patch::output_size`] mirrors
//! `outputSize(inputSize)` and [`Patch::apply`] mirrors `applyPatch`.

/// A parsed patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Patch {
    /// An IPS patch (`.ips`).
    Ips(IpsPatch),
    /// A UPS patch (`.ups`).
    Ups(UpsPatch),
}

/// An IPS record.
#[derive(Clone, Debug, PartialEq, Eq)]
enum IpsRecord {
    Data { offset: u32, bytes: Vec<u8> },
    Rle { offset: u32, run: u16, value: u8 },
}

/// An IPS patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IpsPatch {
    records: Vec<IpsRecord>,
}

/// A UPS record.
#[derive(Clone, Debug, PartialEq, Eq)]
struct UpsRecord {
    offset: u64,
    xor: Vec<u8>,
}

/// A UPS patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpsPatch {
    records: Vec<UpsRecord>,
    input_size: u64,
    output_size: u64,
    input_crc: u32,
    output_crc: u32,
}

impl Patch {
    /// `loadPatch`: parses an IPS or UPS stream.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.starts_with(b"PATCH") {
            return IpsPatch::parse(data).map(Self::Ips);
        }
        if data.starts_with(b"UPS1") {
            return UpsPatch::parse(data).map(Self::Ups);
        }
        None
    }

    /// `patch->outputSize(inputSize)`.
    #[must_use]
    pub fn output_size(&self, input_size: usize) -> usize {
        match self {
            Self::Ips(patch) => patch.output_size(input_size),
            Self::Ups(patch) => patch.output_size(),
        }
    }

    /// `patch->applyPatch(input, inputSize, output, outputSize)`.
    #[must_use]
    pub fn apply(&self, input: &[u8]) -> Option<Vec<u8>> {
        match self {
            Self::Ips(patch) => patch.apply(input),
            Self::Ups(patch) => patch.apply(input),
        }
    }
}

impl IpsPatch {
    fn parse(data: &[u8]) -> Option<Self> {
        if !data.starts_with(b"PATCH") {
            return None;
        }
        let mut records = Vec::new();
        let mut index = 5;
        while index + 3 <= data.len() {
            if &data[index..index + 3] == b"EOF" {
                return Some(Self { records });
            }
            let offset = (u32::from(data[index]) << 16)
                | (u32::from(data[index + 1]) << 8)
                | u32::from(data[index + 2]);
            index += 3;
            if index + 2 > data.len() {
                return None;
            }
            let size = usize::from(data[index]) << 8 | usize::from(data[index + 1]);
            index += 2;
            if size == 0 {
                if index + 3 > data.len() {
                    return None;
                }
                let run = usize::from(data[index]) << 8 | usize::from(data[index + 1]);
                let value = data[index + 2];
                index += 3;
                records.push(IpsRecord::Rle {
                    offset,
                    run: run as u16,
                    value,
                });
            } else {
                if index + size > data.len() {
                    return None;
                }
                records.push(IpsRecord::Data {
                    offset,
                    bytes: data[index..index + size].to_vec(),
                });
                index += size;
            }
        }
        None
    }

    fn output_size(&self, _input_size: usize) -> usize {
        // `_IPSOutputSize` always reports the 16 MiB ceiling.
        16 * 1024 * 1024
    }

    fn apply(&self, input: &[u8]) -> Option<Vec<u8>> {
        let size = self.output_size(input.len());
        let mut output = vec![0u8; size];
        output[..input.len()].copy_from_slice(input);
        for record in &self.records {
            match record {
                IpsRecord::Data { offset, bytes } => {
                    let start = *offset as usize;
                    output[start..start + bytes.len()].copy_from_slice(bytes);
                }
                IpsRecord::Rle { offset, run, value } => {
                    let start = *offset as usize;
                    output[start..start + usize::from(*run)].fill(*value);
                }
            }
        }
        Some(output)
    }
}

impl UpsPatch {
    fn parse(data: &[u8]) -> Option<Self> {
        if !data.starts_with(b"UPS1") {
            return None;
        }
        let mut index = 4;
        let input_size = decode_size(data, &mut index)?;
        let output_size = decode_size(data, &mut index)?;
        let mut records = Vec::new();
        let mut offset = 0u64;
        while index < data.len() {
            let skip = decode_size(data, &mut index)?;
            offset = offset.checked_add(skip)?;
            let mut xor = Vec::new();
            loop {
                if index >= data.len() {
                    return None;
                }
                let byte = data[index];
                index += 1;
                if byte == 0 {
                    break;
                }
                xor.push(byte);
            }
            records.push(UpsRecord { offset, xor });
            offset = offset.checked_add(records.last()?.xor.len() as u64)?;
        }
        if data.len() < 16 {
            return None;
        }
        let footer = &data[data.len() - 12..];
        let input_crc = u32::from_le_bytes(footer[0..4].try_into().ok()?);
        let output_crc = u32::from_le_bytes(footer[4..8].try_into().ok()?);
        let _patch_crc = u32::from_le_bytes(footer[8..12].try_into().ok()?);
        Some(Self {
            records,
            input_size,
            output_size,
            input_crc,
            output_crc,
        })
    }

    fn output_size(&self) -> usize {
        self.output_size as usize
    }

    fn apply(&self, input: &[u8]) -> Option<Vec<u8>> {
        if input.len() as u64 != self.input_size {
            return None;
        }
        if crate::util::crc32(input) != self.input_crc {
            return None;
        }
        let mut output = vec![0u8; self.output_size as usize];
        let copy = input.len().min(output.len());
        output[..copy].copy_from_slice(&input[..copy]);
        for record in &self.records {
            let start = record.offset as usize;
            if start >= output.len() {
                return None;
            }
            let end = (start + record.xor.len()).min(output.len());
            for (byte, offset) in record.xor.iter().zip(start..end) {
                // UPS XORs the patch byte against the source; past the source the input is zero.
                output[offset] = input.get(offset).copied().unwrap_or(0) ^ byte;
            }
        }
        if crate::util::crc32(&output) != self.output_crc {
            return None;
        }
        Some(output)
    }
}

fn decode_size(data: &[u8], index: &mut usize) -> Option<u64> {
    let mut size = 0u64;
    let mut shift = 0;
    loop {
        let byte = *data.get(*index)?;
        *index += 1;
        size |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    Some(size)
}
