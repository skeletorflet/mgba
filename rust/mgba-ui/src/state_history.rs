//! In-memory save-state undo/redo history.
//!
//! Every accepted state-changing action (saving a slot or state file, loading one, resetting
//! the machine) pushes the machine's state before the action. [`StateHistory::undo`] and
//! [`StateHistory::redo`] swap the current state with the top of the opposite stack, so the
//! history is bounded and never grows past the configured depth. States are the same
//! serialised images the cores produce for [`crate::states`], kept only in memory.

use std::collections::VecDeque;

/// Default number of undo steps.
pub const DEFAULT_DEPTH: u32 = 8;
/// Maximum number of undo steps the settings accept.
pub const MAX_DEPTH: u32 = 32;

/// A bounded undo/redo stack of serialised machine states.
pub struct StateHistory {
    capacity: usize,
    undo: VecDeque<Vec<u8>>,
    redo: Vec<Vec<u8>>,
}

impl Default for StateHistory {
    fn default() -> Self {
        Self::new(DEFAULT_DEPTH)
    }
}

impl StateHistory {
    /// Creates an empty history holding `depth` states (clamped to 1–32).
    #[must_use]
    pub fn new(depth: u32) -> Self {
        Self {
            capacity: depth.clamp(1, MAX_DEPTH) as usize,
            undo: VecDeque::new(),
            redo: Vec::new(),
        }
    }

    /// Replaces the depth, dropping the oldest entries beyond it.
    pub fn set_depth(&mut self, depth: u32) {
        self.capacity = depth.clamp(1, MAX_DEPTH) as usize;
        while self.undo.len() > self.capacity {
            self.undo.pop_front();
        }
        while self.redo.len() > self.capacity {
            self.redo.remove(0);
        }
    }

    /// The configured depth.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.capacity
    }

    /// Records a state before a new action; a new action invalidates the redo stack.
    pub fn push(&mut self, state: Vec<u8>) {
        if state.is_empty() || self.capacity == 0 {
            return;
        }
        if self.undo.len() == self.capacity {
            self.undo.pop_front();
        }
        self.undo.push_back(state);
        self.redo.clear();
    }

    /// Swaps `current` for the newest undo state, moving `current` onto the redo stack.
    pub fn undo(&mut self, current: Vec<u8>) -> Option<Vec<u8>> {
        let previous = self.undo.pop_back()?;
        if !current.is_empty() {
            if self.redo.len() == self.capacity {
                self.redo.remove(0);
            }
            self.redo.push(current);
        }
        Some(previous)
    }

    /// Swaps `current` for the newest redo state, moving `current` back onto the undo stack.
    pub fn redo(&mut self, current: Vec<u8>) -> Option<Vec<u8>> {
        let next = self.redo.pop()?;
        if !current.is_empty() {
            if self.undo.len() == self.capacity {
                self.undo.pop_front();
            }
            self.undo.push_back(current);
        }
        Some(next)
    }

    /// Whether an undo step is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether a redo step is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Number of undo steps.
    #[must_use]
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// Drops every step, for example when a different cartridge is installed.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// A short status-bar summary.
    #[must_use]
    pub fn summary(&self) -> String {
        format!("undo: {} · redo: {}", self.undo.len(), self.redo.len())
    }
}

/// Smoke check: a deterministic byte-state round trip through push/undo/redo, including the
/// depth limit and redo invalidation.
pub fn smoke() -> Result<(), String> {
    let mut history = StateHistory::new(3);
    history.push(vec![1]);
    history.push(vec![2]);
    history.push(vec![3]);
    history.push(vec![4]);
    if history.undo_depth() != 3 {
        return Err(format!(
            "state history depth is {}, expected 3",
            history.undo_depth()
        ));
    }
    let restored = history
        .undo(vec![9])
        .ok_or_else(|| "state history had nothing to undo".to_owned())?;
    if restored != vec![4] {
        return Err(format!("undo returned {restored:?}, expected [4]"));
    }
    let redone = history
        .redo(vec![4])
        .ok_or_else(|| "state history had nothing to redo".to_owned())?;
    if redone != vec![9] {
        return Err(format!("redo returned {redone:?}, expected [9]"));
    }
    history.push(vec![5]);
    if history.can_redo() {
        return Err("a new action did not clear the redo stack".to_owned());
    }
    history.set_depth(1);
    if history.undo_depth() != 1 {
        return Err("shrinking the state history did not trim it".to_owned());
    }
    println!("state undo/redo: push/undo/redo round trip, depth limit and redo reset ok");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_respects_depth() {
        let mut history = StateHistory::new(2);
        history.push(vec![0]);
        history.push(vec![1]);
        history.push(vec![2]);
        assert_eq!(history.undo_depth(), 2);
        assert_eq!(history.undo(vec![3]), Some(vec![2]));
        assert_eq!(history.undo(vec![2]), Some(vec![1]));
        assert_eq!(history.undo(vec![1]), None);
        assert_eq!(history.redo(vec![1]), Some(vec![2]));
        assert_eq!(history.redo(vec![2]), Some(vec![3]));
        assert_eq!(history.redo(vec![3]), None);
    }

    #[test]
    fn new_action_clears_redo() {
        let mut history = StateHistory::new(4);
        history.push(vec![1]);
        assert!(history.undo(vec![2]).is_some());
        assert!(history.can_redo());
        history.push(vec![3]);
        assert!(!history.can_redo());
        history.clear();
        assert!(!history.can_undo());
    }

    #[test]
    fn depth_is_clamped() {
        assert_eq!(StateHistory::new(0).depth(), 1);
        assert_eq!(StateHistory::new(99).depth(), MAX_DEPTH as usize);
    }
}
