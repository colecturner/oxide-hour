// Based on EA's UpdateModule.h and .cpp and GameLogic.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Update module scheduling: wake frames and `GameLogic`'s sleepy update
//! heap.

/// `UPDATE_SLEEP_NONE`: wake as soon as possible, the next frame.
pub const UPDATE_SLEEP_NONE: u32 = 1;

/// `UPDATE_SLEEP_FOREVER`, also the latest frame a module can sleep to.
pub const UPDATE_SLEEP_FOREVER: u32 = 0x3fff_ffff;

/// `SleepyUpdatePhase`: within a frame, every module of a phase updates
/// before any of the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    Initial = 0,
    Physics = 1,
    Normal = 2,
    Final = 3,
}

/// An update module's place in the schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateSchedule {
    /// `m_nextCallFrameAndPhase`: the frame shifted up two bits, with
    /// the phase below; also the module's priority, lower first.
    pub next_call_frame_and_phase: u32,
    /// `m_indexInLogic`: the module's index in the heap, -1 outside it.
    pub index_in_logic: i32,
}

impl Default for UpdateSchedule {
    fn default() -> Self {
        Self {
            next_call_frame_and_phase: 0,
            index_in_logic: -1,
        }
    }
}

impl UpdateSchedule {
    pub fn next_call_frame(&self) -> u32 {
        self.next_call_frame_and_phase >> 2
    }

    pub fn phase(&self) -> u32 {
        self.next_call_frame_and_phase & 3
    }

    /// `friend_setNextCallFrame`, with the phase of the class whose code
    /// calls it: a base class constructor sets its own phase, not that of
    /// the module being made.
    pub fn set_next_call_frame(&mut self, frame: u32, phase: Phase) {
        let frame = frame.min(UPDATE_SLEEP_FOREVER);
        self.next_call_frame_and_phase = (frame << 2) | phase as u32;
    }

    /// `setWakeFrame` for a module whose object is not in the object list
    /// yet (`friend_awakenUpdateModule`'s case for objects being made):
    /// nothing happens when the frame does not change, or when an awake
    /// module is asked to wake next frame.
    pub fn set_wake_frame_unlisted(&mut self, now: u32, delay: u32, phase: Phase) {
        let when = now.wrapping_add(delay);
        let next = self.next_call_frame();
        if when == next || (now > 0 && next == now && when == now.wrapping_add(1)) {
            return;
        }
        self.set_next_call_frame(when, phase);
    }
}

/// Where a sleepy update module lives: an object's index in the object
/// list and the module's index in its modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UpdateRef {
    pub object: usize,
    pub module: usize,
}

#[inline]
fn schedule(objects: &mut crate::object_slots::ObjectSlots, at: UpdateRef) -> &mut UpdateSchedule {
    objects[at.object].modules[at.module]
        .update
        .as_mut()
        .expect("an update module")
}

/// `m_sleepyUpdates`: a binary heap, the soonest module (lowest frame and
/// phase) at the front, kept as the original keeps it so that equal
/// priorities come out in the same order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SleepyUpdates {
    pub heap: Vec<UpdateRef>,
    /// `m_curUpdateModule`: the module whose `update` the sleepy loop is
    /// running, if any.
    pub current: Option<UpdateRef>,
    /// Each listed module's `m_nextCallFrameAndPhase`, by its place in the
    /// heap, so the heap compares priorities without reading the modules.
    /// A listed module's priority changes only before the heap rebalances
    /// it ([`Self::rebalance`], [`Self::set_wake_frame`]), which takes the
    /// copy afresh.
    priorities: Vec<u32>,
}

impl SleepyUpdates {
    /// `pushSleepyUpdate`: appends the module and moves it up past every
    /// parent of lower priority.
    pub fn push(&mut self, objects: &mut crate::object_slots::ObjectSlots, at: UpdateRef) {
        self.heap.push(at);
        let i = self.heap.len() - 1;
        let update = schedule(objects, at);
        update.index_in_logic = i as i32;
        self.priorities.push(update.next_call_frame_and_phase);
        self.rebalance_parent(objects, i);
    }

    /// The heap's copies of its modules' priorities taken afresh (after a
    /// load sets the heap and the modules).
    pub fn refresh_all(&mut self, objects: &mut crate::object_slots::ObjectSlots) {
        self.priorities = self
            .heap
            .iter()
            .map(|&at| schedule(objects, at).next_call_frame_and_phase)
            .collect();
    }

    /// The listed module at `i`'s priority, as its module holds it.
    #[inline]
    fn priority(&self, objects: &mut crate::object_slots::ObjectSlots, i: usize) -> u32 {
        let p = self.priorities[i];
        debug_assert_eq!(
            p,
            schedule(objects, self.heap[i]).next_call_frame_and_phase,
            "the heap's copy of a priority"
        );
        p
    }

    /// `setWakeFrame` (`friend_awakenUpdateModule`): ignored for the module
    /// whose update is running, since its return value decides its sleep;
    /// otherwise as for a module not yet listed, and a listed module's new
    /// priority then rebalances the heap, up and then down. `phase` is the
    /// module's own.
    pub fn set_wake_frame(
        &mut self,
        objects: &mut crate::object_slots::ObjectSlots,
        at: UpdateRef,
        now: u32,
        delay: u32,
        phase: Phase,
    ) {
        // The original returns before anything else when `u ==
        // m_curUpdateModule` (`reference/ea-GameLogic.cpp:2989`). Applying
        // it would move the module down from the front of the heap, where
        // the loop then gives it its sleep without rebalancing it.
        if self.current == Some(at) {
            return;
        }
        let update = schedule(objects, at);
        let index = update.index_in_logic;
        let when = now.wrapping_add(delay);
        let next = update.next_call_frame();
        if index < 0 {
            update.set_wake_frame_unlisted(now, delay, phase);
            return;
        }
        if when == next || (now > 0 && next == now && when == now.wrapping_add(1)) {
            return;
        }
        update.set_next_call_frame(when, phase);
        self.priorities[index as usize] = update.next_call_frame_and_phase;
        let i = self.rebalance_parent(objects, index as usize);
        self.rebalance_child(objects, i);
    }

    /// `eraseSleepyUpdate`: the final module takes the place of the one
    /// erased, and the heap rebalances from there.
    pub fn erase(&mut self, objects: &mut crate::object_slots::ObjectSlots, at: UpdateRef) {
        let i = schedule(objects, at).index_in_logic as usize;
        schedule(objects, at).index_in_logic = -1;
        let last = self.heap.pop().expect("a listed module");
        let last_priority = self.priorities.pop().expect("a listed module's priority");
        if i < self.heap.len() {
            self.heap[i] = last;
            self.priorities[i] = last_priority;
            schedule(objects, last).index_in_logic = i as i32;
            self.rebalance(objects, i);
        }
    }

    /// `rebalanceSleepyUpdate`: up, then down. The module at `i` is the
    /// one whose priority changed, so the heap takes its copy afresh.
    pub fn rebalance(&mut self, objects: &mut crate::object_slots::ObjectSlots, i: usize) {
        self.priorities[i] = schedule(objects, self.heap[i]).next_call_frame_and_phase;
        let i = self.rebalance_parent(objects, i);
        self.rebalance_child(objects, i);
    }

    /// `rebalanceChildSleepyUpdate`: moves a module down past its children
    /// while the higher priority child (the first, on a tie) is of higher
    /// priority.
    fn rebalance_child(
        &mut self,
        objects: &mut crate::object_slots::ObjectSlots,
        mut i: usize,
    ) -> usize {
        let len = self.heap.len();
        // The module moving down is the one at `i` throughout, and nothing
        // here changes its priority, so it is read once; its index is the
        // last one it is swapped to.
        let moving = self.heap[i];
        let moving_priority = self.priority(objects, i);
        let start = i;
        let mut child = 2 * i + 1;
        while child < len {
            if child + 1 < len && self.priority(objects, child) > self.priority(objects, child + 1)
            {
                child += 1;
            }
            let a = self.heap[child];
            let pa = self.priority(objects, child);
            if moving_priority <= pa {
                break;
            }
            self.heap[i] = a;
            self.heap[child] = moving;
            self.priorities[i] = pa;
            self.priorities[child] = moving_priority;
            schedule(objects, a).index_in_logic = i as i32;
            i = child;
            child = 2 * i + 1;
        }
        if i != start {
            schedule(objects, moving).index_in_logic = i as i32;
        }
        i
    }

    /// `rebalanceParentSleepyUpdate`.
    fn rebalance_parent(
        &mut self,
        objects: &mut crate::object_slots::ObjectSlots,
        mut i: usize,
    ) -> usize {
        // As in `rebalance_child`, the moving module is read once.
        let moving = self.heap[i];
        let moving_priority = self.priority(objects, i);
        let start = i;
        while i > 0 {
            // The original's ((i + 1) >> 1) - 1.
            let parent = (i - 1) / 2;
            let a = self.heap[parent];
            // isLowerPriority(parent, i): a higher value is lower priority.
            let pa = self.priority(objects, parent);
            if pa <= moving_priority {
                break;
            }
            self.heap[i] = a;
            self.heap[parent] = moving;
            self.priorities[i] = pa;
            self.priorities[parent] = moving_priority;
            schedule(objects, a).index_in_logic = i as i32;
            i = parent;
        }
        if i != start {
            schedule(objects, moving).index_in_logic = i as i32;
        }
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `friend_setNextCallFrame` stores anything past `UPDATE_SLEEP_FOREVER`
    /// as forever (`reference/ea-UpdateModule.h:205-212`), so a module whose
    /// update returns forever at frame `now` (`GameLogic::update`'s
    /// `friend_setNextCallFrame(now + sleepLen)`, `reference/ea-GameLogic.cpp:3759`)
    /// wakes at 0x3fffffff, not `now + 0x3fffffff`.
    #[test]
    fn a_forever_sleep_is_stored_as_forever_at_any_frame() {
        for now in [0, 1, 31_130, 127_800] {
            let mut schedule = UpdateSchedule::default();
            schedule.set_next_call_frame(now + UPDATE_SLEEP_FOREVER, Phase::Normal);
            assert_eq!(schedule.next_call_frame(), UPDATE_SLEEP_FOREVER);
            assert_eq!(schedule.phase(), Phase::Normal as u32);
            let mut unlisted = UpdateSchedule::default();
            unlisted.set_wake_frame_unlisted(now, UPDATE_SLEEP_FOREVER, Phase::Final);
            assert_eq!(unlisted.next_call_frame(), UPDATE_SLEEP_FOREVER);
        }
    }

    /// Forever sleepers share one frame, so they order by phase alone
    /// (`isLowerPriority` compares `m_nextCallFrameAndPhase`), and all come
    /// after the latest finite wake of any phase.
    #[test]
    fn forever_sleepers_order_by_phase_after_every_finite_wake() {
        let at = |frame: u32, phase: Phase| {
            let mut schedule = UpdateSchedule::default();
            schedule.set_next_call_frame(frame, phase);
            schedule.next_call_frame_and_phase
        };
        let latest = at(UPDATE_SLEEP_FOREVER - 1, Phase::Final);
        let initial = at(5 + UPDATE_SLEEP_FOREVER, Phase::Initial);
        let normal = at(9 + UPDATE_SLEEP_FOREVER, Phase::Normal);
        let final_ = at(UPDATE_SLEEP_FOREVER, Phase::Final);
        assert!(latest < initial && initial < normal && normal < final_);
        assert_eq!(final_, u32::MAX);
        // Two forever sleepers of a phase tie whatever frame they slept on.
        assert_eq!(normal, at(1 + UPDATE_SLEEP_FOREVER, Phase::Normal));
    }
}
