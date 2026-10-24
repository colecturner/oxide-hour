// Based on EA's UpdateModule.h and .cpp and GameLogic.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Update module scheduling: wake frames and `GameLogic`'s sleepy update
//! heap.
use crate::object::Object;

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

fn schedule(objects: &mut [Object], at: UpdateRef) -> &mut UpdateSchedule {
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
}

impl SleepyUpdates {
    /// `pushSleepyUpdate`: appends the module and moves it up past every
    /// parent of lower priority.
    pub fn push(&mut self, objects: &mut [Object], at: UpdateRef) {
        self.heap.push(at);
        let i = self.heap.len() - 1;
        schedule(objects, at).index_in_logic = i as i32;
        self.rebalance_parent(objects, i);
    }

    /// `rebalanceParentSleepyUpdate`.
    fn rebalance_parent(&mut self, objects: &mut [Object], mut i: usize) -> usize {
        while i > 0 {
            // The original's ((i + 1) >> 1) - 1.
            let parent = (i - 1) / 2;
            let (a, b) = (self.heap[parent], self.heap[i]);
            // isLowerPriority(parent, i): a higher value is lower priority.
            let pa = schedule(objects, a).next_call_frame_and_phase;
            if pa <= schedule(objects, b).next_call_frame_and_phase {
                break;
            }
            self.heap[i] = a;
            self.heap[parent] = b;
            schedule(objects, a).index_in_logic = i as i32;
            schedule(objects, b).index_in_logic = parent as i32;
            i = parent;
        }
        i
    }
}
