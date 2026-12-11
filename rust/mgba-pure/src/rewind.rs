//! Bounded rewind history for the Game Boy and Game Boy Advance runners.
//!
//! A snapshot is one facade savestate (`GBCore::save_state` / `GBACore::save_state`) plus what a
//! rewind needs to present the position again: the frame hash, the emulated keys held during the
//! frame that produced it, the audio sample count at that point, and the position itself (frames
//! executed since the start of the run). The ring keeps the most recent
//! `--rewind-max + 1` snapshots, so it can step back `--rewind-max` frames.
//!
//! ### Capture cadence
//!
//! Both cores capture on every frame. A Game Boy state is ~50 KiB here and a Game Boy Advance
//! state is the fixed 388 KiB `STATE_SIZE` buffer, so at the default 600 frames the ring costs
//! roughly 29 MiB and 228 MiB respectively. Capturing every frame makes rewinding an exact
//! state restore instead of a replay, so `--rewind-to` returns byte-identical savestates, and
//! the memory bound is the only cost. `--rewind-max` trades that memory for history depth.
//!
//! Rewinding discards the snapshots newer than the target: the runner resumes from the restored
//! frame, so the abandoned future can never be returned to.

use std::collections::VecDeque;

/// FNV-1a offset basis, shared by the frame hashes and the run summary.
pub const FNV_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
/// FNV-1a prime, shared by the frame hashes and the run summary.
pub const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

/// How rewind capture is configured for a run (`--rewind`, `--rewind-max`, `--rewind-to`).
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// `--rewind`: Backspace steps back one frame in a live window.
    pub interactive: bool,
    /// `--rewind-max`: frames of history the ring keeps.
    pub max_frames: usize,
    /// `--rewind-to`: position to finish the run at.
    pub target: Option<u32>,
}

/// One captured frame position.
pub struct Snapshot {
    /// Frames executed when this state was captured.
    pub position: u32,
    /// `save_state` bytes, taken after the frame's audio drain.
    pub state: Vec<u8>,
    /// Hash of the last frame drawn at this position (`F(position - 1)`); zero at position 0.
    pub hash: u64,
    /// Emulator keys held during the frame that produced this position.
    pub keys: u16,
    /// Cumulative audio frames queued at this position.
    pub audio_len: usize,
}

/// A bounded ring of [`Snapshot`]s indexed by contiguous frame positions.
pub struct Ring {
    snapshots: VecDeque<Snapshot>,
    /// Maximum number of snapshots; `max_frames + 1` so a full window can be stepped through.
    capacity: usize,
    bytes: usize,
}

impl Ring {
    /// Creates an empty ring holding at most `max_frames` frames of history.
    #[must_use]
    pub fn new(max_frames: usize) -> Self {
        Self {
            snapshots: VecDeque::new(),
            capacity: max_frames.saturating_add(1),
            bytes: 0,
        }
    }

    /// Appends a snapshot, evicting the oldest once the ring is full.
    pub fn push(&mut self, snapshot: Snapshot) {
        self.bytes += snapshot.state.len();
        self.snapshots.push_back(snapshot);
        while self.snapshots.len() > self.capacity {
            if let Some(oldest) = self.snapshots.pop_front() {
                self.bytes -= oldest.state.len();
            }
        }
    }

    /// The snapshot captured at `position`, if it is still in the ring.
    #[must_use]
    pub fn get(&self, position: u32) -> Option<&Snapshot> {
        let first = self.snapshots.front()?.position;
        if position < first {
            return None;
        }
        self.snapshots.get((position - first) as usize)
    }

    /// Drops every snapshot newer than `position`.
    pub fn truncate_after(&mut self, position: u32) {
        while self.snapshots.back().is_some_and(|newest| newest.position > position) {
            if let Some(newest) = self.snapshots.pop_back() {
                self.bytes -= newest.state.len();
            }
        }
    }

    /// Number of captured positions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    /// Bytes held by the captured savestates.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Frames of history requested by `--rewind-max`.
    #[must_use]
    pub fn max_frames(&self) -> usize {
        self.capacity.saturating_sub(1)
    }

    /// The oldest and newest positions still captured.
    #[must_use]
    pub fn span(&self) -> Option<(u32, u32)> {
        let first = self.snapshots.front()?.position;
        let last = self.snapshots.back()?.position;
        Some((first, last))
    }

    /// The one-line memory report printed by rewind runs.
    #[must_use]
    pub fn report(&self) -> String {
        format!(
            "rewind: {} states, {} bytes, {} frames of history, cadence 1 frame",
            self.len(),
            self.bytes(),
            self.max_frames()
        )
    }
}

/// Folds frame hashes into the run summary exactly like the per-frame loop did before rewind.
#[must_use]
pub fn summary(hashes: &[u64]) -> u64 {
    let mut summary = FNV_OFFSET_BASIS;
    for &hash in hashes {
        for byte in hash.to_le_bytes() {
            summary ^= u64::from(byte);
            summary = summary.wrapping_mul(FNV_PRIME);
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(position: u32, bytes: usize) -> Snapshot {
        Snapshot {
            position,
            state: vec![0; bytes],
            hash: u64::from(position),
            keys: 0,
            audio_len: 0,
        }
    }

    #[test]
    fn ring_keeps_a_contiguous_window() {
        let mut ring = Ring::new(2);
        for position in 0..6 {
            ring.push(snapshot(position, 4));
        }
        assert_eq!(ring.span(), Some((3, 5)));
        assert!(ring.get(2).is_none());
        assert_eq!(ring.get(4).map(|s| s.hash), Some(4));
        assert_eq!(ring.bytes(), 3 * 4);
    }

    #[test]
    fn truncate_drops_the_branching_future() {
        let mut ring = Ring::new(10);
        for position in 0..5 {
            ring.push(snapshot(position, 8));
        }
        ring.truncate_after(2);
        assert_eq!(ring.span(), Some((0, 2)));
        assert_eq!(ring.bytes(), 3 * 8);
        // A resumed timeline appends directly after the truncation point.
        ring.push(snapshot(3, 8));
        assert_eq!(ring.get(3).map(|s| s.hash), Some(3));
    }

    #[test]
    fn summary_is_order_sensitive() {
        assert_ne!(summary(&[1, 2]), summary(&[2, 1]));
        assert_eq!(summary(&[]), FNV_OFFSET_BASIS);
    }
}
