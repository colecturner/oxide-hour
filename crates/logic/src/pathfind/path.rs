// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Path`: the nodes of a unit's path, from its feet to its goal, and the
//! optimized links that skip the nodes a unit can walk past in a
//! straight line.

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
    /// `m_cpopRecentStart`, which only the flight distance keeps.
    pub cpop_recent_start: Option<usize>,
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

    /// `PathNode::append`: a new node follows one that has a next node
    /// (the tail stays as it is, as in the original).
    pub fn append_node(&mut self, after: usize, pos: [f32; 3], layer: u8) -> usize {
        let node = self.nodes.len();
        let next = self.nodes[after].next;
        self.nodes.push(PathNode {
            position: pos,
            layer,
            next,
            prev: Some(after),
            ..PathNode::default()
        });
        if let Some(next) = next {
            self.nodes[next].prev = Some(node);
        }
        self.nodes[after].next = Some(node);
        node
    }

    /// `Path::appendNode`: a new node at the tail (none for a repeat of
    /// the tail on an optimized path), the optimized links followed.
    pub fn append_at_tail(&mut self, pos: [f32; 3], layer: u8) {
        if let Some(tail) = self.tail {
            let at = self.nodes[tail].position;
            if self.is_optimized && pos[0] == at[0] && pos[1] == at[1] {
                return;
            }
            let node = self.append_node(tail, pos, layer);
            if self.is_optimized {
                self.set_next_optimized(tail, Some(node));
            }
            self.tail = Some(node);
        } else {
            self.prepend_node(pos, layer);
        }
    }

    /// `computeFlightDistToGoal`: the node to head for and how far off it
    /// is. From the most recent start, each optimized segment adds the
    /// position's distance before its end along it, the first one that
    /// is not behind the position being the goal; the ones behind are
    /// passed for good. No nodes give the origin and no distance.
    pub fn compute_flight_dist_to_goal(&mut self, pos: [f32; 3]) -> ([f32; 3], f32) {
        let Some(first) = self.first() else {
            return ([0.0; 3], 0.0);
        };
        let mut cur = *self.cpop_recent_start.get_or_insert(first);
        let mut next = self.nodes[cur].next_optimized;
        let mut goal = self.nodes[cur].position;
        let mut distance = 0.0;
        let mut use_next = true;
        while let Some(n) = next {
            if use_next {
                goal = self.nodes[n].position;
            }
            let start = self.nodes[cur].position;
            let end = self.nodes[n].position;
            let to_goal = [end[0] - pos[0], end[1] - pos[1]];
            let mut path = [end[0] - start[0], end[1] - start[1]];
            let len = (path[0] * path[0] + path[1] * path[1]).sqrt();
            if len != 0.0 {
                path = [path[0] / len, path[1] / len];
            }
            let dot = to_goal[0] * path[0] + to_goal[1] * path[1];
            if dot >= 0.0 {
                distance += dot;
                use_next = false;
            } else if use_next {
                self.cpop_recent_start = Some(n);
            }
            cur = n;
            next = self.nodes[cur].next_optimized;
        }
        (goal, distance)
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

    /// `updateLastNode`: the tail moves to a point, onto the layer
    /// `getLayerForDestination` gives it (the caller's `layer`,
    /// `ea-AIPathfind.cpp:452-458`), and the optimized link to it is
    /// measured again.
    pub fn update_last_node(&mut self, pos: [f32; 3], layer: u8) {
        let Some(tail) = self.tail else {
            return;
        };
        self.nodes[tail].position = pos;
        self.nodes[tail].layer = layer;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::LAYER_GROUND;

    /// A flight path with a jog: (0,0) to (10,0) to (10,10).
    fn flight() -> Path {
        let mut path = Path::default();
        path.prepend_node([10.0, 10.0, 5.0], LAYER_GROUND);
        path.prepend_node([0.0, 0.0, 5.0], LAYER_GROUND);
        let first = path.first().unwrap();
        let jog = path.append_node(first, [10.0, 0.0, 5.0], LAYER_GROUND);
        let last = path.last().unwrap();
        assert_eq!(path.nodes[first].next, Some(jog));
        assert_eq!(path.nodes[jog].next, Some(last));
        assert_eq!(path.nodes[last].prev, Some(jog));
        path.set_next_optimized(first, Some(jog));
        path.set_next_optimized(jog, Some(last));
        path
    }

    #[test]
    fn flight_distance_counts_the_segments_ahead() {
        assert_eq!(
            Path::default().compute_flight_dist_to_goal([1.0; 3]),
            ([0.0; 3], 0.0)
        );
        let mut path = flight();
        let (goal, dist) = path.compute_flight_dist_to_goal([4.0, 0.0, 0.0]);
        assert_eq!(goal, [10.0, 0.0, 5.0]);
        assert_eq!(dist, 6.0 + 10.0);
        assert_eq!(path.cpop_recent_start, path.first());
    }

    #[test]
    fn a_segment_behind_the_flight_is_passed_for_good() {
        let mut path = flight();
        let jog = path.nodes[path.first().unwrap()].next;
        let (goal, dist) = path.compute_flight_dist_to_goal([11.0, 3.0, 0.0]);
        assert_eq!(goal, [10.0, 10.0, 5.0]);
        assert_eq!(dist, 7.0);
        assert_eq!(path.cpop_recent_start, jog);
        // Back before the jog, it is not the goal again.
        let (goal, _) = path.compute_flight_dist_to_goal([4.0, 0.0, 0.0]);
        assert_eq!(goal, [10.0, 10.0, 5.0]);
    }

    /// `updateLastNode` moves the tail onto the layer given for the new
    /// point (a bridge's, for a victim on a bridge), not the ground's, and
    /// measures the optimized link to it again.
    #[test]
    fn the_last_node_takes_the_layer_of_its_new_point() {
        let mut path = flight();
        path.is_optimized = true;
        let jog = path.nodes[path.first().unwrap()].next.unwrap();
        path.update_last_node([10.0, 20.0, 7.0], 4);
        let last = path.last().unwrap();
        assert_eq!(path.nodes[last].position, [10.0, 20.0, 7.0]);
        assert_eq!(path.nodes[last].layer, 4);
        assert_eq!(path.nodes[jog].next_optimized_dist, 20.0);
    }
}
