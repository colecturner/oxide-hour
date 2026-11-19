// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! What `GameLogic::startNewGame` tells its load screen: the progress it
//! reports at each stage (`updateLoadProgress`) and, once
//! `populateRandomSideAndColor` and `populateRandomStartPosition` have run,
//! the game with its random sides, colours and start spots resolved (the
//! `TheGameInfo` that `LoadScreen::init` reads).
//!
//! A client drawing the load screen sets a listener for the thread that
//! starts the game; without one nothing is reported. The logic never reads
//! any of this.

use iron_dunes_formats::game_info::{GameInfo, MAX_SLOTS};
use std::cell::RefCell;

/// The `LOAD_PROGRESS_*` stages of `GameLogic.cpp` (`:156-179`).
pub mod stage {
    use super::MAX_SLOTS;
    pub const START: i32 = 0;
    pub const POST_PARTICLE_INI_LOAD: i32 = START + 1;
    pub const POST_LOAD_MAP: i32 = POST_PARTICLE_INI_LOAD + 1;
    pub const SIDE_POPULATION: i32 = POST_LOAD_MAP + 1;
    pub const POST_SIDE_LIST_INIT: i32 = SIDE_POPULATION + 1 + MAX_SLOTS as i32;
    pub const POST_PLAYER_LIST_RESET: i32 = POST_SIDE_LIST_INIT + 1;
    pub const POST_SCRIPT_ENGINE_NEW_MAP: i32 = POST_PLAYER_LIST_RESET + 1;
    pub const POST_VICTORY_CONDITION_SETUP: i32 = POST_SCRIPT_ENGINE_NEW_MAP + 2;
    pub const POST_VICTORY_CONDITION_SET_VICTORY_CONDITION: i32 = POST_VICTORY_CONDITION_SETUP + 1;
    pub const POST_GHOST_OBJECT_MANAGER_RESET: i32 =
        POST_VICTORY_CONDITION_SET_VICTORY_CONDITION + 1;
    pub const POST_TERRAIN_LOGIC_NEW_MAP: i32 = POST_GHOST_OBJECT_MANAGER_RESET + 1;
    pub const POST_BRIDGE_LOAD: i32 = POST_TERRAIN_LOGIC_NEW_MAP + 1;
    pub const POST_PATHFINDER_NEW_MAP: i32 = POST_BRIDGE_LOAD + 1;
    pub const LOOP_ALL_THE_FREAKN_OBJECTS: i32 = POST_BRIDGE_LOAD + 1;
    pub const MAX_ALL_THE_FREAKN_OBJECTS: i32 = 80;
    pub const LOOP_INITIAL_NETWORK_BUILDINGS: i32 = MAX_ALL_THE_FREAKN_OBJECTS + 1;
    pub const POST_INITIAL_NETWORK_BUILDINGS: i32 =
        LOOP_INITIAL_NETWORK_BUILDINGS + MAX_SLOTS as i32 + 1;
    pub const POST_PRELOAD_ASSETS: i32 = POST_INITIAL_NETWORK_BUILDINGS + 1;
    pub const POST_STARTING_CAMERA: i32 = POST_PRELOAD_ASSETS + 1;
    pub const POST_STARTING_CAMERA_2: i32 = POST_STARTING_CAMERA + 1;
    pub const END: i32 = 100;
}

/// One report to the load screen.
#[derive(Debug, Clone, Copy)]
pub enum LoadEvent<'a> {
    /// `updateLoadProgress(percent)`.
    Progress(i32),
    /// The game as `LoadScreen::init` sees it.
    Resolved(&'a GameInfo),
}

/// A load screen's listener.
pub type Listener = Box<dyn FnMut(LoadEvent<'_>)>;

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

/// Sets this thread's listener, returning the one it replaces.
pub fn set_listener(listener: Option<Listener>) -> Option<Listener> {
    LISTENER.with(|l| std::mem::replace(&mut *l.borrow_mut(), listener))
}

fn report(event: LoadEvent<'_>) {
    LISTENER.with(|l| {
        if let Some(listener) = l.borrow_mut().as_mut() {
            listener(event);
        }
    });
}

/// `updateLoadProgress`.
pub fn update(progress: i32) {
    report(LoadEvent::Progress(progress));
}

/// The resolved game, before the load screen's first progress.
pub(crate) fn resolved(game: &GameInfo) {
    report(LoadEvent::Resolved(game));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn the_stages_are_retails_numbers() {
        assert_eq!(stage::POST_SIDE_LIST_INIT, 12);
        assert_eq!(stage::POST_PATHFINDER_NEW_MAP, 21);
        assert_eq!(stage::POST_INITIAL_NETWORK_BUILDINGS, 90);
        assert_eq!(stage::POST_STARTING_CAMERA_2, 93);
    }

    #[test]
    fn only_a_listener_hears_the_reports() {
        update(5);
        let heard = Rc::new(RefCell::new(Vec::new()));
        let sink = heard.clone();
        set_listener(Some(Box::new(move |e| {
            if let LoadEvent::Progress(p) = e {
                sink.borrow_mut().push(p);
            }
        })));
        update(stage::POST_LOAD_MAP);
        update(stage::END);
        set_listener(None);
        update(7);
        assert_eq!(*heard.borrow(), vec![2, 100]);
    }
}
