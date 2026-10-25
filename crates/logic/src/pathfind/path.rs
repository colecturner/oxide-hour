// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Path`: the nodes of a unit's path, from its feet to its goal, and the
//! optimized links that skip the nodes a unit can walk past in a
//! straight line.
use crate::object::LAYER_GROUND;

/// `PathNode`. The nodes are the path's, linked by their indices.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PathNode {
    pub position: [f32; 3],
    pub layer: u8,
    /// `m_canOptimize`, false as made.
    pub can_optimize: bool,
    pub next: Option<usize>,
    pub prev: Option<usize>,
    /// `m_nextOpti`, with its direction and length in 2D (at least
    /// 0.01).
    pub next_optimized: Option<usize>,
    pub next_optimized_dir: [f32; 2],
    pub next_optimized_dist: f32,
}

/// `ClosestPointOnPathInfo`: where along a path a unit heads, how far
/// it has left to go, and on which layer.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PointOnPath {
    pub dist_along_path: f32,
    pub pos_on_path: [f32; 3],
    pub layer: u8,
}

/// `MAX_CPOP`: how many times in a row the cached closest point is
/// given back.
pub const MAX_CPOP: i32 = 20;

/// `Path`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Path {
    pub nodes: Vec<PathNode>,
    /// `m_path` and `m_pathTail`.
    pub head: Option<usize>,
    pub tail: Option<usize>,
    pub is_optimized: bool,
    pub blocked_by_ally: bool,
    /// The last closest point computed (`m_cpopIn`, `m_cpopOut`,
    /// `m_cpopValid`) and how many more times it may be given back
    /// (`m_cpopCountdown`, `MAX_CPOP` as made; it matters only once the
    /// cache is valid, which sets it again).
    pub cpop_in: [f32; 3],
    pub cpop_out: PointOnPath,
    pub cpop_valid: bool,
    pub cpop_countdown: i32,
}

impl Path {
    /// `getFirstNode`.
    pub fn first(&self) -> Option<usize> {
        self.head
    }

    /// `getLastNode`.
    pub fn last(&self) -> Option<usize> {
        self.tail
    }

    /// `prependNode`: a new node heads the path, which is no longer
    /// optimized.
    pub fn prepend_node(&mut self, pos: [f32; 3], layer: u8) {
        let node = self.nodes.len();
        self.nodes.push(PathNode {
            position: pos,
            layer,
            next: self.head,
            ..PathNode::default()
        });
        if let Some(head) = self.head {
            self.nodes[head].prev = Some(node);
        }
        self.head = Some(node);
        if self.tail.is_none() {
            self.tail = Some(node);
        }
        self.is_optimized = false;
    }

    /// `PathNode::setNextOptimized`.
    pub fn set_next_optimized(&mut self, node: usize, next: Option<usize>) {
        self.nodes[node].next_optimized = next;
        match next {
            Some(next) => {
                let [x, y, _] = self.nodes[node].position;
                let [nx, ny, _] = self.nodes[next].position;
                let mut dir = [nx - x, ny - y];
                let mut dist = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
                if dist == 0.0 {
                    dist = 0.01;
                }
                dir[0] /= dist;
                dir[1] /= dist;
                self.nodes[node].next_optimized_dir = dir;
                self.nodes[node].next_optimized_dist = dist;
            }
            None => self.nodes[node].next_optimized_dist = 0.0,
        }
    }

    /// `updateLastNode`: the tail moves to a point (on the ground layer,
    /// the only one ported), and the optimized link to it is measured
    /// again.
    pub fn update_last_node(&mut self, pos: [f32; 3]) {
        let Some(tail) = self.tail else {
            return;
        };
        self.nodes[tail].position = pos;
        self.nodes[tail].layer = LAYER_GROUND;
        if self.is_optimized {
            let mut node = self.head;
            while let Some(n) = node {
                if self.nodes[n].next_optimized == Some(tail) {
                    break;
                }
                node = self.nodes[n].next_optimized;
            }
            if let Some(n) = node {
                self.set_next_optimized(n, Some(tail));
            }
        }
    }
}
