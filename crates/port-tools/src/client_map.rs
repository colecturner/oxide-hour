// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The map objects a game hands its client without making logic objects.
//!
//! `GameLogic::startNewGame` gives each `KINDOF_OPTIMIZED_TREE` map object
//! a drawable only, destroyed again once its `W3DTreeDraw` has passed the
//! tree to the terrain's tree buffer (`W3DTreeBuffer::addTree`): nothing in
//! the logic remembers it. The runners here record those placements for
//! the game they run on this thread, so a client drawing that game can
//! read them back with [`client_trees`].

use oxide_hour_logic::game_logic::Placement;
use std::cell::RefCell;

/// An optimized tree as `W3DTreeDraw::reactToTransformChange` hands it to
/// the tree buffer: its template, the map object's location raised by the
/// ground height, and its normalized angle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClientTree {
    pub template: usize,
    pub position: [f32; 3],
    pub angle: f32,
}

thread_local! {
    static TREES: RefCell<Vec<ClientTree>> = const { RefCell::new(Vec::new()) };
}

/// Records the trees of a game's map placement, replacing the last game's.
pub(crate) fn record(placements: &[Placement]) {
    let trees = placements
        .iter()
        .filter_map(|p| match *p {
            Placement::Tree {
                template,
                position,
                angle,
                ..
            } => Some(ClientTree {
                template,
                position,
                angle,
            }),
            _ => None,
        })
        .collect();
    TREES.with(|t| *t.borrow_mut() = trees);
}

/// The optimized trees of the game last started on this thread, in map
/// order (the tree buffer's order).
pub fn client_trees() -> Vec<ClientTree> {
    TREES.with(|t| t.borrow().clone())
}
