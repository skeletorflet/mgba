#![forbid(unsafe_code)]
//! Safe Rust port of mGBA's patch loader (`src/util/patch.c`, `patch-ips.c` and
//! `patch-ups.c`).
//!
//! [`Patch::init`] mirrors C `loadPatch`: it sniffs the format, validates the header
//! (and, for UPS/BPS, the trailing CRC-32), and keeps an owned copy of the patch bytes
//! instead of retaining a `VFile`. [`Patch::output_size`] and
//! [`Patch::apply_to_buffer`] mirror `struct Patch::outputSize` and `applyPatch`.
//!
//! A patch cannot be constructed unless it passes the same checks as the C loader. The
//! C API only reports success or failure, so the finer [`PatchError`] values describe
//! why an operation failed without changing which inputs succeed.

mod crc;
mod cursor;
mod ips;
mod ups;

/// The output size the C IPS player reports: patches may grow a ROM up to 16 MiB.
pub const IPS_MAX_OUTPUT: usize = 16 * 1024 * 1024;

/// Patch formats recognized by the C dispatcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchFormat {
    /// `PATCH` … `EOF`.
    Ips,
    /// `UPS1`, with a trailing CRC-32.
    Ups,
    /// `BPS1`, with a trailing CRC-32; shares the UPS length encoding.
    Bps,
}

/// Why loading or applying a patch failed.
///
/// The C original collapses all of these into a `false` return, so this is diagnostic
/// detail rather than a behavioural divergence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchError {
    /// The bytes start with neither `PATCH` (… `EOF`) nor `UPS1`/`BPS1`.
    InvalidFormat,
    /// A UPS/BPS trailer checksum (patch, or output in the BPS case) did not match.
    BadChecksum,
    /// The patch ended while a chunk header, payload, or checksum was still expected.
    Truncated,
    /// The requested output size does not match the size encoded in the patch.
    SizeMismatch,
    /// A chunk addressed bytes outside the input or output buffer.
    OutOfBounds,
}

/// A loaded patch, owning the patch file contents.
#[derive(Clone, Debug)]
pub struct Patch {
    bytes: Vec<u8>,
    format: PatchFormat,
}

impl Patch {
    /// Load a patch from an owned buffer, like C `loadPatch`.
    ///
    /// The format is detected as IPS first, then UPS/BPS, matching the dispatch order
    /// in `patch.c`.
    pub fn init(bytes: Vec<u8>) -> Result<Self, PatchError> {
        let format = if ips::detect(&bytes) {
            PatchFormat::Ips
        } else {
            match ups::detect(&bytes)? {
                Some(format) => format,
                None => return Err(PatchError::InvalidFormat),
            }
        };
        Ok(Self { bytes, format })
    }

    /// Load a patch from a borrowed slice, copying it.
    pub fn load(bytes: &[u8]) -> Result<Self, PatchError> {
        Self::init(bytes.to_vec())
    }

    /// Release the patch buffer eagerly. Dropping the value does the same.
    pub fn deinit(mut self) {
        self.bytes.clear();
    }

    /// The detected patch format.
    pub fn format(&self) -> PatchFormat {
        self.format
    }

    /// The raw patch bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// C `outputSize`: the size of the buffer the patch expects to write.
    ///
    /// IPS always reports [`IPS_MAX_OUTPUT`], as the C implementation does. UPS/BPS
    /// return 0 when the size encoded in the patch does not match `input_size`.
    pub fn output_size(&self, input_size: usize) -> usize {
        match self.format {
            PatchFormat::Ips => ips::output_size(),
            PatchFormat::Ups | PatchFormat::Bps => ups::output_size(&self.bytes, input_size),
        }
    }

    /// C `applyPatch`: start from `input`, apply the patch into `output`, and validate
    /// checksums. `output.len()` is the C `outSize`; a patch that would write outside it
    /// fails.
    ///
    /// `output` is left partially modified on failure, matching the C implementation.
    pub fn apply_to_buffer(&self, input: &[u8], output: &mut [u8]) -> Result<(), PatchError> {
        match self.format {
            PatchFormat::Ips => ips::apply(&self.bytes, input, output),
            PatchFormat::Ups | PatchFormat::Bps => {
                ups::apply(&self.bytes, self.format, input, output)
            }
        }
    }

    /// Apply the patch to a freshly allocated, zero-filled buffer of `output_size`
    /// bytes, matching how mGBA allocates the patched ROM with `anonymousMemoryMap`.
    ///
    /// Use [`Patch::output_size`] to pick the size.
    pub fn apply(&self, input: &[u8], output_size: usize) -> Result<Vec<u8>, PatchError> {
        let mut output = vec![0u8; output_size];
        self.apply_to_buffer(input, &mut output)?;
        Ok(output)
    }

    /// Apply the patch in place. The buffer length must equal the patch's output size,
    /// which is trivially true for UPS when the patch preserves the ROM size.
    pub fn modify(&self, buffer: &mut [u8]) -> Result<(), PatchError> {
        if self.output_size(buffer.len()) != buffer.len() {
            return Err(PatchError::SizeMismatch);
        }
        let input = buffer.to_vec();
        self.apply_to_buffer(&input, buffer)
    }
}
