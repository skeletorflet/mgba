//! Per-frame rewind history for the GUI.
//!
//! A snapshot is one facade savestate plus what the GUI needs to present the position again:
//! the framebuffer that was on screen, its hash, and the cumulative native audio frames. Both
//! cores are captured once per emulated frame, so a rewind is an exact state restore rather
//! than a replay from an older checkpoint. The ring keeps `max_frames + 1` snapshots, the extra
//! one being the position it was seeded at, which lets it step back `max_frames` frames.
//!
//! ### Restoring the frame
//!
//! Restoring a state restores the machine's video registers, but not necessarily the rasterizer's
//! internal scanline/window state: the Game Boy core re-initialises its renderer during a state
//! load, so replaying the frame from the previous state is not guaranteed to produce the same
//! pixels (the `mgba-pure` runner's replay works for the GBA rasterizer, which is only reset via
//! display-register writes). The ring therefore keeps the presented framebuffer alongside each
//! state and puts it back after loading. That is both exact and cheap enough at the default
//! depth; the framebuffer is row-packed, so the saved stride is the visible width.
//!
//! Rewinding discards the snapshots newer than the target: the frontend resumes from the
//! restored position, so the abandoned future can never be returned to. The live audio queue is
//! dropped for the same reason (see [`crate::audio::Output::rewind`]).

use std::collections::VecDeque;

use crate::emulator::Emulator;

/// FNV-1a offset basis, matching `mgba-pure`'s frame hashes.
pub const FNV_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
/// FNV-1a prime, matching `mgba-pure`'s frame hashes.
pub const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

/// One captured frame position.
struct Snapshot {
    /// Frames executed when this state was captured.
    position: u32,
    /// Savestate bytes taken after the frame's audio drain.
    state: Vec<u8>,
    /// Hash of the framebuffer this position presented.
    hash: u64,
    /// Cumulative native audio frames produced when this position was captured.
    audio_frames: u64,
    /// Visible framebuffer row width; also the packed pixel stride.
    width: usize,
    /// The presented framebuffer, `width * height` pixels.
    frame: Vec<u32>,
}

impl Snapshot {
    fn bytes(&self) -> usize {
        self.state.len() + self.frame.len() * std::mem::size_of::<u32>()
    }
}

/// What a successful restore reports back to the frontend.
#[derive(Clone, Copy, Debug)]
pub struct Restored {
    /// The position the machine was restored to.
    pub position: u32,
    /// Hash of the framebuffer now on screen.
    pub hash: u64,
    /// Cumulative native audio frames at that position.
    pub audio_frames: u64,
}

/// A bounded ring of snapshots indexed by contiguous frame positions.
pub struct Rewind {
    snapshots: VecDeque<Snapshot>,
    /// Maximum number of snapshots; `max_frames + 1` so a full window can be stepped through.
    capacity: usize,
    bytes: usize,
}

impl Rewind {
    /// Creates an empty ring holding at most `max_frames` frames of history.
    #[must_use]
    pub fn new(max_frames: usize) -> Self {
        Self {
            snapshots: VecDeque::new(),
            capacity: max_frames.saturating_add(1),
            bytes: 0,
        }
    }

    /// Frames of history this ring keeps.
    #[must_use]
    pub fn max_frames(&self) -> usize {
        self.capacity.saturating_sub(1)
    }

    /// Whether rewind capture is enabled.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.max_frames() > 0
    }

    /// Clears the history and captures `position` and its framebuffer.
    pub fn reset(&mut self, emulator: &mut Emulator, position: u32) {
        self.snapshots.clear();
        self.bytes = 0;
        let (width, frame) = capture_frame(emulator);
        let hash = emulator.screen_hash();
        let state = emulator.save_state();
        self.push(Snapshot {
            position,
            state,
            hash,
            audio_frames: 0,
            width,
            frame,
        });
    }

    /// Captures the state and framebuffer after `position` frames.
    pub fn capture(&mut self, emulator: &mut Emulator, position: u32, audio_frames: u64) {
        if !self.is_enabled() {
            return;
        }
        let hash = emulator.screen_hash();
        let state = emulator.save_state();
        if state.is_empty() {
            return;
        }
        let (width, frame) = capture_frame(emulator);
        self.push(Snapshot {
            position,
            state,
            hash,
            audio_frames,
            width,
            frame,
        });
    }

    fn push(&mut self, snapshot: Snapshot) {
        self.bytes += snapshot.bytes();
        self.snapshots.push_back(snapshot);
        while self.snapshots.len() > self.capacity {
            if let Some(oldest) = self.snapshots.pop_front() {
                self.bytes -= oldest.bytes();
            }
        }
    }

    fn get(&self, position: u32) -> Option<&Snapshot> {
        let first = self.snapshots.front()?.position;
        if position < first {
            return None;
        }
        self.snapshots.get((position - first) as usize)
    }

    /// Drops every snapshot newer than `position`.
    fn truncate_after(&mut self, position: u32) {
        while self
            .snapshots
            .back()
            .is_some_and(|newest| newest.position > position)
        {
            if let Some(newest) = self.snapshots.pop_back() {
                self.bytes -= newest.bytes();
            }
        }
    }

    /// Restores the machine to `target` and puts its framebuffer back on screen.
    pub fn restore(&mut self, emulator: &mut Emulator, target: u32) -> Result<Restored, String> {
        let Some(snapshot) = self.get(target) else {
            return Err(format!(
                "frame {target} is no longer in the rewind history ({})",
                self.describe_span()
            ));
        };
        if !emulator.load_state(&snapshot.state) {
            return Err("the core rejected the rewound state".to_owned());
        }
        emulator.restore_pixels(snapshot.width, &snapshot.frame);
        let restored = Restored {
            position: target,
            hash: snapshot.hash,
            audio_frames: snapshot.audio_frames,
        };
        self.truncate_after(target);
        Ok(restored)
    }

    /// Steps one frame back from `position`.
    pub fn rewind_one(
        &mut self,
        emulator: &mut Emulator,
        position: u32,
    ) -> Result<Restored, String> {
        if !self.is_enabled() {
            return Err("rewind is disabled (Emulation > Rewind depth)".to_owned());
        }
        let target = position
            .checked_sub(1)
            .ok_or_else(|| "already at the first frame".to_owned())?;
        self.restore(emulator, target)
    }

    /// The oldest and newest positions still captured.
    #[must_use]
    pub fn span(&self) -> Option<(u32, u32)> {
        Some((
            self.snapshots.front()?.position,
            self.snapshots.back()?.position,
        ))
    }

    /// Bytes held by the captured states and framebuffers.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Number of captured positions, including the seed position.
    #[must_use]
    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    /// Whether no position is captured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    fn describe_span(&self) -> String {
        self.span().map_or_else(
            || "nothing captured".to_owned(),
            |(first, last)| format!("frames {first}..={last}"),
        )
    }
}

/// Copies the visible framebuffer into a packed `width * height` buffer.
fn capture_frame(emulator: &Emulator) -> (usize, Vec<u32>) {
    let (width, height) = emulator.screen_size();
    let mut frame = vec![0u32; width * height];
    if !emulator.copy_screen(&mut frame, width, height) {
        frame.clear();
    }
    (width, frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(position: u32, width: usize, height: usize) -> Snapshot {
        Snapshot {
            position,
            state: vec![0; 4],
            hash: u64::from(position),
            audio_frames: 0,
            width,
            frame: vec![0; width * height],
        }
    }

    #[test]
    fn ring_keeps_a_contiguous_window() {
        let mut ring = Rewind::new(2);
        assert_eq!(ring.max_frames(), 2);
        // Capacity is max + 1; seed three positions as `reset` plus two captures would.
        for position in 0..6 {
            ring.push(snapshot(position, 2, 2));
        }
        assert_eq!(ring.span(), Some((3, 5)));
        assert!(ring.get(2).is_none());
        assert_eq!(ring.get(4).map(|snapshot| snapshot.hash), Some(4));
        // State plus framebuffer bytes for the three retained snapshots.
        assert_eq!(ring.bytes(), 3 * (4 + 2 * 2 * 4));
    }

    #[test]
    fn truncate_drops_the_branching_future() {
        let mut ring = Rewind::new(10);
        for position in 0..5 {
            ring.push(snapshot(position, 1, 1));
        }
        ring.truncate_after(2);
        assert_eq!(ring.span(), Some((0, 2)));
        assert_eq!(ring.bytes(), 3 * (4 + 4));
        // A resumed timeline appends directly after the truncation point.
        ring.push(snapshot(3, 1, 1));
        assert_eq!(ring.get(3).map(|snapshot| snapshot.hash), Some(3));
    }
}
