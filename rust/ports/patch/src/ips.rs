//! The IPS player, ported from `src/util/patch-ips.c`.

use crate::cursor::{Cursor, Seek};
use crate::{IPS_MAX_OUTPUT, PatchError};

/// C `loadPatchIPS`: the file starts with `PATCH` and ends with `EOF`.
pub(crate) fn detect(patch: &[u8]) -> bool {
    patch.len() >= 8 && patch.starts_with(b"PATCH") && patch.ends_with(b"EOF")
}

/// C `_IPSOutputSize`: IPS patches can grow up to 16 MiB, and the C code reports that
/// maximum regardless of the input.
pub(crate) const fn output_size() -> usize {
    IPS_MAX_OUTPUT
}

/// C `_IPSApplyPatch`. Chunks are applied in file order; `EOF` terminates the stream.
pub(crate) fn apply(patch: &[u8], input: &[u8], output: &mut [u8]) -> Result<(), PatchError> {
    let mut cursor = Cursor::new(patch);
    if cursor.seek(5, Seek::Start) != Some(5) {
        return Err(PatchError::Truncated);
    }

    let copied = input.len().min(output.len());
    output[..copied].copy_from_slice(&input[..copied]);

    loop {
        let mut raw = [0u8; 3];
        if cursor.read(&mut raw) != 3 {
            return Err(PatchError::Truncated);
        }

        // The C code loads the three bytes into a host-order u32 and checks the raw
        // bytes for "EOF" before byte-swapping them into a big-endian offset.
        if raw == *b"EOF" {
            return Ok(());
        }
        let offset = (u32::from(raw[0]) << 16) | (u32::from(raw[1]) << 8) | u32::from(raw[2]);
        let offset = offset as usize;

        let mut raw_size = [0u8; 2];
        if cursor.read(&mut raw_size) != 2 {
            return Err(PatchError::Truncated);
        }
        let size = u16::from_be_bytes(raw_size) as usize;

        if size == 0 {
            // RLE chunk: a big-endian run length followed by the fill byte.
            if cursor.read(&mut raw_size) != 2 {
                return Err(PatchError::Truncated);
            }
            let run = u16::from_be_bytes(raw_size) as usize;
            let mut fill = [0u8; 1];
            if cursor.read(&mut fill) != 1 {
                return Err(PatchError::Truncated);
            }
            let end = offset.checked_add(run).ok_or(PatchError::OutOfBounds)?;
            let target = output.get_mut(offset..end).ok_or(PatchError::OutOfBounds)?;
            target.fill(fill[0]);
        } else {
            let end = offset.checked_add(size).ok_or(PatchError::OutOfBounds)?;
            let target = output.get_mut(offset..end).ok_or(PatchError::OutOfBounds)?;
            if cursor.read(target) != size {
                return Err(PatchError::Truncated);
            }
        }
    }
}
