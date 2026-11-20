// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Walking a straight line cell by cell: `Pathfinder::iterateCellsAlongLine`,
//! `isLinePassable`, and `examineCellOnLine`, which tests each cell of a
//! line when a path is optimized by line of sight (AIPathfind.cpp).

use super::*;

/// `ClipLine2D` (Line2D.cpp): the line from `p1` to `p2` clipped to the
/// inclusive region, each end outside it moved along the line (integer
/// steps) to the top or bottom edge, then the right or left; none when
/// both ends are outside on the same side or a needed step is along a
/// zero difference. The line is visible when both clipped ends are in
/// the region.
pub(super) fn clip_line_2d(
    p1: [i32; 2],
    p2: [i32; 2],
    lo: [i32; 2],
    hi: [i32; 2],
) -> Option<([i32; 2], [i32; 2], bool)> {
    const LEFT: u32 = 1;
    const RIGHT: u32 = 2;
    const BOTTOM: u32 = 4;
    const TOP: u32 = 8;
    let code = |[x, y]: [i32; 2]| {
        let mut c = if x < lo[0] {
            LEFT
        } else if x > hi[0] {
            RIGHT
        } else {
            0
        };
        if y < lo[1] {
            c |= TOP;
        } else if y > hi[1] {
            c |= BOTTOM;
        }
        c
    };
    let (c1, c2) = (code(p1), code(p2));
    if c1 | c2 == 0 {
        return Some((p1, p2, true));
    }
    if c1 & c2 != 0 {
        return None;
    }
    let [mut x1, mut y1] = p1;
    let [mut x2, mut y2] = p2;
    if c1 != 0 {
        if c1 & (TOP | BOTTOM) != 0 {
            let edge = if c1 & TOP != 0 { lo[1] } else { hi[1] };
            let diff = y2 - y1;
            if diff == 0 {
                return None;
            }
            x1 += (x2 - x1) * (edge - y1) / diff;
            y1 = edge;
        }
        if x1 > hi[0] || x1 < lo[0] {
            let edge = if x1 > hi[0] { hi[0] } else { lo[0] };
            let diff = x2 - x1;
            if diff == 0 {
                return None;
            }
            y1 += (y2 - y1) * (edge - x1) / diff;
            x1 = edge;
        }
    }
    if c2 != 0 {
        if c2 & (TOP | BOTTOM) != 0 {
            let edge = if c2 & TOP != 0 { lo[1] } else { hi[1] };
            let diff = y2 - y1;
            if diff == 0 {
                return None;
            }
            x2 += (x2 - x1) * (edge - y2) / diff;
            y2 = edge;
        }
        if x2 > hi[0] || x2 < lo[0] {
            let edge = if x2 > hi[0] { hi[0] } else { lo[0] };
            let diff = x2 - x1;
            if diff == 0 {
                return None;
            }
            y2 += (y2 - y1) * (edge - x2) / diff;
            x2 = edge;
        }
    }
    let inside = |x: i32, y: i32| x >= lo[0] && x <= hi[0] && y >= lo[1] && y <= hi[1];
    Some(([x1, y1], [x2, y2], inside(x1, y1) && inside(x2, y2)))
}

/// `Pathfinder::clip`: the line's cells clipped to the map's extent
/// ([`clip_line_2d`]; even an invisible clipped line moves its ends); a
/// moved end goes to its new cell's corner, 0.05 in. Returns the
/// clipped start and destination.
pub(super) fn clip(list: &ObjectList, from: [f32; 3], to: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let hi = list.pathfinder.extent_hi;
    let cell = |pos: [f32; 3]| [0, 1].map(|a| real_to_int_floor(pos[a] * INV_PATHFIND_CELL_SIZE_F));
    let (from_cell, to_cell) = (cell(from), cell(to));
    let (mut from, mut to) = (from, to);
    if let Some((clip_from, clip_to, _)) = clip_line_2d(from_cell, to_cell, [0, 0], hi) {
        for (pos, was, now) in [
            (&mut from, from_cell, clip_from),
            (&mut to, to_cell, clip_to),
        ] {
            if was != now {
                pos[0] = now[0] as f32 * PATHFIND_CELL_SIZE_F + 0.05;
                pos[1] = now[1] as f32 * PATHFIND_CELL_SIZE_F + 0.05;
            }
        }
    }
    (from, to)
}

/// [`clip`] for the searches that use the start both clipped and not:
/// a start moved onto the map is not ported there.
/// `Pathfinder::iterateCellsAlongLine` from one world position to
/// another: each cell's place on the line (for a callback that never
/// stops it), to look at while what it does changes them.
pub(crate) fn line_cells(
    list: &ObjectList,
    start: [f32; 3],
    end: [f32; 3],
) -> io::Result<Vec<[i32; 2]>> {
    let (start, _) = world_to_cell(list, start);
    let (end, _) = world_to_cell(list, end);
    let mut cells = Vec::new();
    iterate_cells_along_line(&list.pathfinder, start, end, |_, to| {
        cells.push(to);
        Ok(0)
    })?;
    Ok(cells)
}

/// `Pathfinder::iterateCellsAlongLine` on the ground, for the searches
/// that walk no other layer.
pub(super) fn iterate_cells_along_line<F>(
    pathfinder: &Pathfinder,
    start: [i32; 2],
    end: [i32; 2],
    proc: F,
) -> io::Result<i32>
where
    F: FnMut(Option<[i32; 2]>, [i32; 2]) -> io::Result<i32>,
{
    iterate_cells_along_line_on(pathfinder, LAYER_GROUND, start, end, proc)
}

/// `Pathfinder::iterateCellsAlongLine`: Bresenham's line from one place
/// to another of a layer, calling `proc` with each and the one before it
/// (none for the first), until it returns non-zero or the line leaves the
/// map. A layer has a cell (its own or the ground's) wherever the map
/// does, so the caller takes the cells on its layer. A second callback for
/// a place whose row or column changes twice in one step counts as well.
pub(super) fn iterate_cells_along_line_on<F>(
    pathfinder: &Pathfinder,
    layer: u8,
    start: [i32; 2],
    end: [i32; 2],
    mut proc: F,
) -> io::Result<i32>
where
    F: FnMut(Option<[i32; 2]>, [i32; 2]) -> io::Result<i32>,
{
    let mut line = LineWalk::new(start, end);
    while let Some((from, at)) = line.next(pathfinder, layer) {
        let ret = proc(from, at)?;
        if ret != 0 {
            return Ok(ret);
        }
    }
    Ok(0)
}

/// Where a [`LineWalk`] is in `iterateCellsAlongLine`'s loop.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LineStep {
    /// At the top of a pass, before its first place.
    Top,
    /// After the pass's first place, before its extra one.
    First,
    /// After the pass's places, before the step to the next pass.
    Last,
    Done,
}

/// `iterateCellsAlongLine`'s Bresenham walk, one place at a time: each
/// place with the one before it (none for the first), until the line
/// ends or leaves the map. The map's extent is all a place depends on, so
/// the caller may change the search between places.
pub(super) struct LineWalk {
    at: [i32; 2],
    inc1: [i32; 2],
    inc2: [i32; 2],
    den: i32,
    num: i32,
    numadd: i32,
    /// The passes left, the current one included.
    passes: i32,
    from: Option<[i32; 2]>,
    step: LineStep,
    /// The search handles [`Pathfinder::on`] gave the last place returned
    /// and the one before it (on the walk's layer).
    pub(super) cell: usize,
    pub(super) prev_cell: Option<usize>,
}

impl LineWalk {
    pub(super) fn new(start: [i32; 2], end: [i32; 2]) -> Self {
        let delta_x = (end[0] - start[0]).abs();
        let delta_y = (end[1] - start[1]).abs();
        let (mut xinc1, mut xinc2) = if end[0] >= start[0] { (1, 1) } else { (-1, -1) };
        let (mut yinc1, mut yinc2) = if end[1] >= start[1] { (1, 1) } else { (-1, -1) };
        let (den, num, numadd, numpixels);
        if delta_x >= delta_y {
            xinc1 = 0;
            yinc2 = 0;
            den = delta_x;
            num = delta_x / 2;
            numadd = delta_y;
            numpixels = delta_x;
        } else {
            xinc2 = 0;
            yinc1 = 0;
            den = delta_y;
            num = delta_y / 2;
            numadd = delta_x;
            numpixels = delta_y;
        }
        Self {
            at: start,
            inc1: [xinc1, yinc1],
            inc2: [xinc2, yinc2],
            den,
            num,
            numadd,
            passes: numpixels + 1,
            from: None,
            step: LineStep::Top,
            cell: 0,
            prev_cell: None,
        }
    }

    /// The place found at `cell` is the next returned.
    pub(super) fn found(&mut self, cell: usize) -> Option<(Option<[i32; 2]>, [i32; 2])> {
        self.prev_cell = self.from.map(|_| self.cell);
        self.cell = cell;
        Some((self.from, self.at))
    }

    /// The next place on `layer`, and the one before it.
    pub(super) fn next(
        &mut self,
        pathfinder: &Pathfinder,
        layer: u8,
    ) -> Option<(Option<[i32; 2]>, [i32; 2])> {
        loop {
            match self.step {
                LineStep::Top => {
                    if self.passes <= 0 {
                        self.step = LineStep::Done;
                        continue;
                    }
                    let [x, y] = self.at;
                    let Some(cell) = pathfinder.on(layer, x, y) else {
                        self.step = LineStep::Done;
                        continue;
                    };
                    self.step = LineStep::First;
                    return self.found(cell);
                }
                LineStep::First => {
                    self.step = LineStep::Last;
                    self.num += self.numadd;
                    if self.num >= self.den {
                        self.num -= self.den;
                        self.from = Some(self.at);
                        self.at = [self.at[0] + self.inc1[0], self.at[1] + self.inc1[1]];
                        let [x, y] = self.at;
                        let Some(cell) = pathfinder.on(layer, x, y) else {
                            self.step = LineStep::Done;
                            continue;
                        };
                        return self.found(cell);
                    }
                }
                LineStep::Last => {
                    self.from = Some(self.at);
                    self.at = [self.at[0] + self.inc2[0], self.at[1] + self.inc2[1]];
                    self.passes -= 1;
                    self.step = LineStep::Top;
                }
                LineStep::Done => return None,
            }
        }
    }
}

/// `Pathfinder::isLinePassable`: no cell along the line on the layer
/// holds an ally standing fixed, an enemy the unit cannot crush, a pinch
/// (unless allowed), or a type the surfaces cannot cross; a clear cell
/// following another of its bridge's always can be.
#[allow(clippy::too_many_arguments)]
pub(crate) fn is_line_passable(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    layer: u8,
    start: [f32; 3],
    end: [f32; 3],
    blocked: bool,
    allow_pinched: bool,
) -> io::Result<bool> {
    let o = &list.objects[object];
    let (radius, center) = radius_and_center(&o.geometry);
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher: ctx.things.templates[o.template].crusher_level > 0,
        is_human: false,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    let (start, _) = world_to_cell(list, start);
    let (end, _) = world_to_cell(list, end);
    let pathfinder = &list.pathfinder;
    let ret = iterate_cells_along_line(pathfinder, start, end, |from, to| {
        let at = pathfinder
            .on(layer, to[0], to[1])
            .expect("a cell on the line");
        let to_layer = pathfinder.layer_of(at);
        let mut info = Movement::default();
        if !check_for_movement(list, ctx, &s, to_layer, to, blocked, &mut info) {
            return Ok(1);
        }
        if info.ally_fixed_count != 0 || info.enemy_fixed {
            return Ok(1);
        }
        let cell = pathfinder.c(at);
        if !allow_pinched && cell.pinched {
            return Ok(1);
        }
        let from_layer = from.and_then(|f| pathfinder.on(layer, f[0], f[1]));
        if to_layer != LAYER_GROUND
            && from_layer.is_some_and(|f| pathfinder.layer_of(f) == to_layer)
            && cell.kind == CellType::Clear
        {
            return Ok(0);
        }
        if !valid_movement_cell(
            cell,
            list.pathfinder.ignore_obstacle,
            s.crusher,
            s.surfaces,
            list.pathfinder.failover.use_fixed,
        ) {
            return Ok(1);
        }
        Ok(0)
    })?;
    Ok(ret == 0)
}

/// `Pathfinder::examineCellsCallback`: a cell on the straight line to
/// the goal, after the first, is opened as a step from the one before
/// it (at half a step's cost) if the unit can stand and pass there; a
/// cell already on a list keeps a cheaper way. Non-zero stops the line.
#[allow(clippy::too_many_arguments)]
pub(super) fn examine_cell_on_line(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    layer: u8,
    from: Option<[i32; 2]>,
    to: [i32; 2],
    goal_xy: [i32; 2],
    known: Option<(Option<usize>, usize)>,
) -> i32 {
    if list.pathfinder.is_tunneling {
        return 1;
    }
    let Some(from) = from else {
        return 0;
    };
    let pf = &list.pathfinder;
    let on = |c: [i32; 2]| pf.on(layer, c[0], c[1]).expect("a cell on the line");
    let (from, at, ground) = match known {
        Some((Some(prev), at)) => {
            debug_assert_eq!((prev, at), (on(from), on(to)), "the walk's cells");
            (prev, at, layer == LAYER_GROUND)
        }
        _ => (on(from), on(to), false),
    };
    // On the ground, both of the walk's cells are ground cells, so the
    // checks below that read nothing of the line before the cell are
    // answered once a search ([`MovementMemo`]).
    let memo = ground && list.pathfinder.line_memo_usable(s);
    let slot = memo.then(|| list.pathfinder.cells[at].movement);
    let known_verdict = slot
        .filter(|slot| slot.stamp == list.pathfinder.movement_memo.generation)
        .map(|slot| slot.line)
        .filter(|&line| line != LINE_UNKNOWN);
    let passes = match known_verdict {
        Some(line) => {
            #[cfg(debug_assertions)]
            assert_eq!(
                cell_passes_line(list, ctx, s, from, at, to).0,
                line == LINE_PASS,
                "a search's line verdict"
            );
            line == LINE_PASS
        }
        None => {
            let (passes, asked_movement) = cell_passes_line(list, ctx, s, from, at, to);
            if memo && asked_movement {
                list.pathfinder.cells[at].movement.line =
                    if passes { LINE_PASS } else { LINE_STOP };
            }
            passes
        }
    };
    if !passes {
        return 1;
    }
    let pf = &mut list.pathfinder;
    // Most of a walk's cells are already on a list at no more than this
    // step's cost: what follows only clears the cell's blocked-by-ally
    // mark (its info is there to allocate, and a ground cell that is not
    // the start's alias is at its own place). The same, read directly.
    if ground && pf.start_alias.is_none_or(|(alias, _)| alias != at) {
        let from_cost = pf.cells[from]
            .info
            .as_ref()
            .expect("a cell's info")
            .cost_so_far;
        let new_cost = (f32::from(from_cost) + 0.5 * COST_ORTHOGONAL as f32) as u32;
        let fixed = pf.failover.use_fixed;
        let PathfindCell { info, own, .. } = &mut pf.cells[at];
        if let Some(info) = info
            .as_mut()
            .filter(|i| (i.open || i.closed) && u32::from(i.cost_so_far) <= new_cost)
        {
            if fixed {
                own.set_blocked_by_ally(false);
            } else {
                info.blocked_by_ally = false;
            }
            return 0;
        }
    }
    let on_list = pf.on_list(at);
    let new_cost = (f32::from(pf.info(from).cost_so_far) + 0.5 * COST_ORTHOGONAL as f32) as u32;
    let at_xy = pf.xy_at(at, to);
    if !pf.allocate_xy(at, at_xy) {
        return 1;
    }
    pf.set_blocked_by_ally(at, false);
    let cost_remaining = cost_to_goal_xy(at_xy, goal_xy);
    if on_list && u32::from(pf.info(at).cost_so_far) <= new_cost {
        return 0;
    }
    pf.info_mut(at).cost_so_far = new_cost as u16;
    pf.set_parent(at, from);
    pf.info_mut(at).total_cost = (new_cost + cost_remaining) as u16;
    if pf.info(at).closed {
        pf.remove_from_closed_list(at);
    }
    if pf.info(at).open {
        pf.remove_from_open_list(at);
    }
    pf.put_on_sorted_open_list(at);
    0
}

/// `examineCellsCallback`'s checks of a line's cell that change nothing
/// of the search, in its order: the unit can move onto it, its block is
/// passable (on the ground), it is not pinched, a human's unit stays in
/// the logical extent, the cells around it let the unit pass with no
/// enemy it cannot crush, and it is no cliff with no ally standing fixed
/// there. Also whether the cells around it were asked
/// ([`search_check_for_movement`], which remembers its answer).
pub(super) fn cell_passes_line(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    from: usize,
    at: usize,
    to: [i32; 2],
) -> (bool, bool) {
    let pf = &list.pathfinder;
    if !valid_movement_cell(
        pf.c(at),
        pf.ignore_obstacle,
        s.crusher,
        s.surfaces,
        pf.failover.use_fixed,
    ) {
        return (false, false);
    }
    if pf.layer_of(at) == LAYER_GROUND && !pf.is_passable(to[0], to[1]) {
        return (false, false);
    }
    if pf.c(at).pinched {
        return (false, false);
    }
    if s.is_human {
        let [lo, hi] = pf.logical_extent;
        if to[0] < lo[0] || to[1] < lo[1] || to[0] > hi[0] || to[1] > hi[1] {
            return (false, false);
        }
    }
    let mut info = Movement::default();
    let from_layer = pf.layer_of(from);
    if !search_check_for_movement(list, ctx, s, from_layer, to, &mut info) || info.enemy_fixed {
        return (false, true);
    }
    let passes = list.pathfinder.c(at).kind != CellType::Cliff && info.ally_fixed_count == 0;
    (passes, true)
}
