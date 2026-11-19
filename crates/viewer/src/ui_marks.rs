//! The logic's `ControlBar::markUIDirty` calls that do not depend on the
//! selection, seen by comparing one frame's state with the last.
//!
//! The selection-dependent calls (a selected object's promotion, rally
//! point, disguise or upgrade cameo) show in the bar's own contents, which
//! `tooltip_ui_dirty` hashes. These are the rest:
//!
//! - `Player::onStructureConstructionComplete` (Player.cpp:1693): any
//!   player's structure finishing;
//! - `Player::addScience` (Player.cpp:2576): any player gaining a science,
//!   a rank's grants included;
//! - `Object::onCapture` (Object.cpp:4559): any object changing owner by
//!   capture;
//! - `Player::addUpgrade` / `removeUpgrade` (Player.cpp:3075, 3141): the
//!   local player's upgrade list changing, a queued one included;
//! - `GameLogic::destroyObject` (GameLogic.cpp:4002): a destroyed object
//!   with a special power that the local player controlled.

use std::collections::{HashMap, HashSet};

/// One frame's state, as the marks compare it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiState {
    /// Each player's science count.
    pub sciences: Vec<usize>,
    /// Each live object's owner.
    pub owners: HashMap<u32, usize>,
    /// The local player's in-progress and completed upgrade masks.
    pub upgrades: (u128, u128),
    /// The live objects with a special power that the local player controls.
    pub powers: HashSet<u32>,
    /// Structures that finished construction since the last state.
    pub constructions_completed: u32,
}

/// The last state seen, or none before the first.
#[derive(Default)]
pub struct UiMarkWatch {
    last: Option<UiState>,
}

impl UiMarkWatch {
    /// How many `markUIDirty` calls lie between the last state and `now`.
    /// The first state only primes the watch (apart from its completions).
    pub fn marks(&mut self, now: UiState) -> u32 {
        let mut marks = now.constructions_completed;
        if let Some(last) = &self.last {
            for (player, &count) in now.sciences.iter().enumerate() {
                let before = last.sciences.get(player).copied().unwrap_or(0);
                marks += count.saturating_sub(before) as u32;
            }
            marks += now
                .owners
                .iter()
                .filter(|(id, owner)| last.owners.get(id).is_some_and(|o| o != *owner))
                .count() as u32;
            marks += u32::from(now.upgrades != last.upgrades);
            marks += last.powers.difference(&now.powers).count() as u32;
        }
        self.last = Some(now);
        marks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> UiState {
        UiState {
            sciences: vec![0, 1, 2],
            owners: [(5, 1), (6, 2)].into_iter().collect(),
            upgrades: (0, 0),
            powers: [5].into_iter().collect(),
            constructions_completed: 0,
        }
    }

    #[test]
    fn the_first_state_primes_and_an_unchanged_one_marks_nothing() {
        let mut watch = UiMarkWatch::default();
        assert_eq!(watch.marks(state()), 0);
        assert_eq!(watch.marks(state()), 0);
    }

    #[test]
    fn each_source_marks_the_bar_dirty() {
        let mut watch = UiMarkWatch::default();
        watch.marks(state());
        // An enemy's rank grants a science.
        let mut s = state();
        s.sciences[2] = 3;
        assert_eq!(watch.marks(s), 1);
        // A capture.
        let mut s = state();
        s.sciences[2] = 3;
        s.owners.insert(6, 1);
        assert_eq!(watch.marks(s.clone()), 1);
        // The local player queues an upgrade.
        s.upgrades.0 = 4;
        assert_eq!(watch.marks(s.clone()), 1);
        // A local special-power object dies; a new one alone marks nothing.
        s.powers = [9].into_iter().collect();
        assert_eq!(watch.marks(s.clone()), 1);
        s.powers.insert(10);
        assert_eq!(watch.marks(s.clone()), 0);
        // A completion.
        s.constructions_completed = 2;
        assert_eq!(watch.marks(s), 2);
    }
}
