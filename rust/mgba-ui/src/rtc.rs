//! Game Boy MBC3 real-time-clock state, stored in the 48-byte save-file suffix mGBA writes.
//!
//! `GBMBCRTCWrite` appends a `struct GBMBCRTCSaveBuffer` past the cartridge's save RAM:
//! five latched registers (seconds, minutes, hours, days low, days high), the same five again,
//! then the Unix time of the last latch (`GBMBCRTCWrite`/`GBMBCRTCRead`). The ported Game Boy
//! core keeps that state in `GbSystem::mbc`, and the GBA core has no RTC implementation yet.
//!
//! Keeping the encoding here lets the frontend write the suffix next to the `.sav` and restore
//! it on open, exactly like the Qt frontend.

/// `sizeof(struct GBMBCRTCSaveBuffer)`: the suffix appended to an MBC3 RTC save file.
pub const SAVE_SUFFIX: usize = 48;

/// The MBC3 RTC registers and last latch time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RtcState {
    /// `rtcRegs`: seconds, minutes, hours, days low, days high (with the carry/halt bits).
    pub registers: [u8; 5],
    /// `rtcLastLatch` as Unix seconds.
    pub unix_time: i64,
}

impl RtcState {
    /// Encodes the state as the suffix mGBA appends to the save file.
    #[must_use]
    pub fn to_save_suffix(self) -> [u8; SAVE_SUFFIX] {
        let mut out = [0u8; SAVE_SUFFIX];
        for (index, &value) in self.registers.iter().enumerate() {
            let value = u32::from(value).to_le_bytes();
            out[index * 4..index * 4 + 4].copy_from_slice(&value);
            // The C buffer repeats the latched registers at 20..40.
            out[20 + index * 4..24 + index * 4].copy_from_slice(&value);
        }
        out[40..48].copy_from_slice(&(self.unix_time as u64).to_le_bytes());
        out
    }

    /// Decodes the suffix `GBMBCRTCRead` expects.
    #[must_use]
    pub fn from_save_suffix(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < SAVE_SUFFIX {
            return None;
        }
        let mut registers = [0u8; 5];
        for (index, register) in registers.iter_mut().enumerate() {
            let start = index * 4;
            let value = u32::from_le_bytes(bytes[start..start + 4].try_into().ok()?);
            *register = value as u8;
        }
        let unix_time = u64::from_le_bytes(bytes[40..48].try_into().ok()?) as i64;
        Some(Self {
            registers,
            unix_time,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffix_round_trips() {
        let state = RtcState {
            registers: [12, 34, 5, 0x34, 0x81],
            unix_time: 1_700_000_000,
        };
        assert_eq!(
            RtcState::from_save_suffix(&state.to_save_suffix()),
            Some(state)
        );
    }
}
