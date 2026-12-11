//! The UPS/BPS player, ported from `src/util/patch-ups.c`.
//!
//! UPS and BPS share the same header (`UPS1`/`BPS1`), length encoding, and output-size
//! calculation. UPS XORs runs over an initial copy of the input; BPS replays copy and
//! literal commands. Both validate the trailing patch checksum at load time.

use crate::crc;
use crate::cursor::{Cursor, Seek};
use crate::{PatchError, PatchFormat};

/// Bytes of trailer not covered by the patch checksum: input and output checksums.
const IN_CHECKSUM: usize = 12;
const OUT_CHECKSUM: usize = 8;
const PATCH_CHECKSUM: usize = 4;

/// Size of the read-ahead block used by C `_decodeLength` in apply.
const BUFFER_SIZE: usize = 128;

/// C `loadPatchUPS`: check the magic and the CRC-32 stored in the last four bytes.
///
/// `Ok(None)` means the magic is neither `UPS1` nor `BPS1`, which makes the dispatcher
/// fall through to the next format.
pub(crate) fn detect(patch: &[u8]) -> Result<Option<PatchFormat>, PatchError> {
    if patch.len() < 4 {
        return Ok(None);
    }
    let format = match &patch[..4] {
        b"UPS1" => PatchFormat::Ups,
        b"BPS1" => PatchFormat::Bps,
        _ => return Ok(None),
    };

    let trailer = patch.len() - PATCH_CHECKSUM;
    let stored = u32::from_le_bytes(
        patch[trailer..]
            .try_into()
            .map_err(|_| PatchError::Truncated)?,
    );
    if crc::do_crc32(&patch[..trailer]) != stored {
        return Err(PatchError::BadChecksum);
    }
    Ok(Some(format))
}

/// C `_UPSOutputSize`: the first length must equal the input size; the second is the
/// output size. A wrong input size yields 0, as in the original.
pub(crate) fn output_size(patch: &[u8], input_size: usize) -> usize {
    let mut cursor = Cursor::new(patch);
    let _ = cursor.seek(4, Seek::Start);
    if decode_length(&mut cursor) != input_size {
        return 0;
    }
    decode_length(&mut cursor)
}

/// C `_UPSApplyPatch` / `_BPSApplyPatch`.
pub(crate) fn apply(
    patch: &[u8],
    format: PatchFormat,
    input: &[u8],
    output: &mut [u8],
) -> Result<(), PatchError> {
    match format {
        PatchFormat::Ups => apply_ups(patch, input, output),
        PatchFormat::Bps => apply_bps(patch, input, output),
        PatchFormat::Ips => Err(PatchError::InvalidFormat),
    }
}

/// Decode a UPS/BPS variable-length number from the cursor.
///
/// The C function stops on a short read and returns whatever was accumulated so far,
/// which matters when the patch ends mid-number.
fn decode_length(cursor: &mut Cursor) -> usize {
    let mut shift: usize = 1;
    let mut value: usize = 0;
    loop {
        let mut byte = [0u8; 1];
        if cursor.read(&mut byte) != 1 {
            break;
        }
        value = value.wrapping_add(usize::from(byte[0] & 0x7f).wrapping_mul(shift));
        if byte[0] & 0x80 != 0 {
            break;
        }
        shift = shift.wrapping_shl(7);
        value = value.wrapping_add(shift);
    }
    value
}

/// Read-ahead buffer equivalent to C `mCircleBuffer` in `_decodeLength`.
///
/// The block read keeps the logical position (`_decodeLength`'s `seek(CUR)` minus the
/// remaining buffered bytes) identical to a plain byte-at-a-time cursor once the block
/// contents are consumed. Its only observable difference is that a refill failure at
/// EOF is reported as a hard zero instead of a partial value.
struct BufferedReader<'a> {
    cursor: Cursor<'a>,
    block: [u8; BUFFER_SIZE],
    index: usize,
    filled: usize,
}

impl<'a> BufferedReader<'a> {
    fn new(cursor: Cursor<'a>) -> Self {
        Self {
            cursor,
            block: [0; BUFFER_SIZE],
            index: 0,
            filled: 0,
        }
    }

    fn remaining(&self) -> usize {
        self.filled - self.index
    }

    fn logical_position(&self) -> usize {
        self.cursor.position() - self.remaining()
    }

    fn read_u8(&mut self) -> Option<u8> {
        if self.index == self.filled {
            self.index = 0;
            self.filled = self.cursor.read(&mut self.block);
            if self.filled == 0 {
                return None;
            }
        }
        let byte = self.block[self.index];
        self.index += 1;
        Some(byte)
    }

    fn into_cursor(self) -> Cursor<'a> {
        self.cursor
    }
}

fn decode_length_buffered(reader: &mut BufferedReader) -> usize {
    let mut shift: usize = 1;
    let mut value: usize = 0;
    loop {
        let Some(byte) = reader.read_u8() else {
            return 0;
        };
        value = value.wrapping_add(usize::from(byte & 0x7f).wrapping_mul(shift));
        if byte & 0x80 != 0 {
            break;
        }
        shift = shift.wrapping_shl(7);
        value = value.wrapping_add(shift);
    }
    value
}

fn apply_ups(patch: &[u8], input: &[u8], output: &mut [u8]) -> Result<(), PatchError> {
    let filesize = patch.len();
    let mut cursor = Cursor::new(patch);
    let _ = cursor.seek(4, Seek::Start);
    decode_length(&mut cursor); // Input size, discarded like the C TODO notes.
    if decode_length(&mut cursor) != output.len() {
        return Err(PatchError::SizeMismatch);
    }

    let copied = input.len().min(output.len());
    output[..copied].copy_from_slice(&input[..copied]);

    let end = filesize.wrapping_sub(IN_CHECKSUM);
    let mut offset: usize = 0;
    let mut already_read: usize = 0;
    let mut reader = BufferedReader::new(cursor);
    while already_read < end {
        offset = offset.wrapping_add(decode_length_buffered(&mut reader));
        loop {
            let Some(byte) = reader.read_u8() else {
                return Err(PatchError::Truncated);
            };
            if byte == 0 {
                break;
            }
            if offset >= output.len() {
                return Err(PatchError::OutOfBounds);
            }
            output[offset] ^= byte;
            offset += 1;
        }
        offset = offset.wrapping_add(1);
        already_read = reader.logical_position();
    }

    let mut cursor = reader.into_cursor();
    let expected = read_trailer_checksum(&mut cursor, PatchError::BadChecksum)?;
    if crc::do_crc32(output) != expected {
        return Err(PatchError::BadChecksum);
    }
    Ok(())
}

fn apply_bps(patch: &[u8], input: &[u8], output: &mut [u8]) -> Result<(), PatchError> {
    let filesize = patch.len();
    let mut cursor = Cursor::new(patch);

    // C seeks to IN_CHECKSUM and reads both checksums without checking the seek or the
    // reads; valid BPS files always have them. Report truncation instead of reading
    // stale data when the file is too small for a well-defined result.
    let _ = cursor.seek(-(IN_CHECKSUM as i64), Seek::End);
    let mut expected_input = [0u8; 4];
    if cursor.read(&mut expected_input) != 4 {
        return Err(PatchError::Truncated);
    }
    let mut expected_output = [0u8; 4];
    if cursor.read(&mut expected_output) != 4 {
        return Err(PatchError::Truncated);
    }
    let expected_input = u32::from_le_bytes(expected_input);
    let expected_output = u32::from_le_bytes(expected_output);
    if crc::do_crc32(input) != expected_input {
        return Err(PatchError::BadChecksum);
    }

    let _ = cursor.seek(4, Seek::Start);
    decode_length(&mut cursor); // Input size, discarded.
    if decode_length(&mut cursor) != output.len() {
        return Err(PatchError::SizeMismatch);
    }
    if input.len() > isize::MAX as usize || output.len() > isize::MAX as usize {
        return Err(PatchError::OutOfBounds);
    }
    let metadata_length = decode_length(&mut cursor);
    let _ = cursor.seek(metadata_length as i64, Seek::Current);

    let mut write_location: usize = 0;
    let mut read_source: i64 = 0;
    let mut read_target: i64 = 0;
    let mut output_checksum = 0u32;
    let end = filesize.wrapping_sub(IN_CHECKSUM);

    while cursor.position() < end {
        let command = decode_length(&mut cursor);
        let length = (command >> 2).wrapping_add(1);
        let Some(write_end) = write_location.checked_add(length) else {
            return Err(PatchError::OutOfBounds);
        };
        if write_end > output.len() {
            return Err(PatchError::OutOfBounds);
        }

        match command & 0x3 {
            0x0 => {
                // SourceRead: copy from the same position in the input.
                if length > input.len().saturating_sub(write_location) {
                    return Err(PatchError::OutOfBounds);
                }
                output[write_location..write_location + length]
                    .copy_from_slice(&input[write_location..write_location + length]);
                output_checksum = crc::crc32(
                    output_checksum,
                    &output[write_location..write_location + length],
                );
                write_location += length;
            }
            0x1 => {
                // TargetRead: literal bytes from the patch.
                let target = &mut output[write_location..write_location + length];
                if cursor.read(target) != length {
                    return Err(PatchError::Truncated);
                }
                output_checksum = crc::crc32(output_checksum, target);
                write_location += length;
            }
            0x2 => {
                // SourceCopy: seek within the input.
                let read_offset = decode_length(&mut cursor);
                if read_offset > isize::MAX as usize {
                    return Err(PatchError::OutOfBounds);
                }
                let delta = (read_offset >> 1) as i64;
                if read_offset & 1 != 0 {
                    read_source -= delta;
                } else {
                    read_source += delta;
                }
                if read_source < 0 || read_source as usize > input.len() {
                    return Err(PatchError::OutOfBounds);
                }
                let source = read_source as usize;
                if length > input.len() - source {
                    return Err(PatchError::OutOfBounds);
                }
                output[write_location..write_location + length]
                    .copy_from_slice(&input[source..source + length]);
                output_checksum = crc::crc32(
                    output_checksum,
                    &output[write_location..write_location + length],
                );
                write_location += length;
                read_source += length as i64;
            }
            _ => {
                // TargetCopy: seek within the output; the copy must be bytewise because
                // source and destination can overlap.
                let read_offset = decode_length(&mut cursor);
                if read_offset > isize::MAX as usize {
                    return Err(PatchError::OutOfBounds);
                }
                let delta = (read_offset >> 1) as i64;
                if read_offset & 1 != 0 {
                    read_target -= delta;
                } else {
                    read_target += delta;
                }
                if read_target < 0 || read_target as usize > output.len() {
                    return Err(PatchError::OutOfBounds);
                }
                let source = read_target as usize;
                if length > output.len() - source {
                    return Err(PatchError::OutOfBounds);
                }
                for index in 0..length {
                    output[write_location] = output[source + index];
                    write_location += 1;
                }
                output_checksum = crc::crc32(
                    output_checksum,
                    &output[write_location - length..write_location],
                );
                read_target += length as i64;
            }
        }
    }

    if output_checksum != expected_output {
        return Err(PatchError::BadChecksum);
    }
    Ok(())
}

/// Read the four-byte output checksum stored `OUT_CHECKSUM` bytes from the end.
fn read_trailer_checksum(cursor: &mut Cursor, error: PatchError) -> Result<u32, PatchError> {
    if cursor.seek(-(OUT_CHECKSUM as i64), Seek::End).is_none() {
        return Err(error);
    }
    let mut bytes = [0u8; 4];
    if cursor.read(&mut bytes) != 4 {
        return Err(error);
    }
    let _ = cursor.seek(0, Seek::Start);
    Ok(u32::from_le_bytes(bytes))
}
