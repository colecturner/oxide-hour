//! `play`'s input helpers that do not need the window: the team keys
//! (`CommandXlat`'s `MSG_META_CREATE_TEAMn`/`SELECT_TEAMn`/`ADD_TEAMn`),
//! the double click (`SelectionXlat`'s select-all-of-type) and the edge
//! scroll.

use oxide_hour_logic::dispatch::selection::{MSG_ADD_TEAM0, MSG_CREATE_TEAM0, MSG_SELECT_TEAM0};
use oxide_hour_logic::object::ObjectId;

/// The message a team key sends: ctrl makes the team from the selection,
/// shift adds the team to the selection, a bare digit selects it.
pub fn team_message(team: usize, ctrl: bool, shift: bool) -> i32 {
    let team = team.min(9) as i32;
    if ctrl {
        MSG_CREATE_TEAM0 + team
    } else if shift {
        MSG_ADD_TEAM0 + team
    } else {
        MSG_SELECT_TEAM0 + team
    }
}

/// Pixels from the window's border that scroll the camera.
pub const EDGE: f32 = 6.0;

/// The edge scroll's direction for the cursor at `px` in a `size` window:
/// right and forward, each -1, 0 or 1.
pub fn edge_scroll(px: [f32; 2], size: [f32; 2], inside: bool) -> [f32; 2] {
    if !inside || size[0] <= 2.0 * EDGE || size[1] <= 2.0 * EDGE {
        return [0.0, 0.0];
    }
    let axis = |p: f32, extent: f32| {
        if p < EDGE {
            -1.0
        } else if p >= extent - EDGE {
            1.0
        } else {
            0.0
        }
    };
    // Screen y grows downwards; forward is up.
    [axis(px[0], size[0]), -axis(px[1], size[1])]
}

/// `DoubleClickTime`'s default.
pub const DOUBLE_CLICK_SECONDS: f64 = 0.5;
const DOUBLE_CLICK_PIXELS: f32 = 6.0;

/// The last click, to tell a double click.
#[derive(Debug, Default, Clone, Copy)]
pub struct DoubleClick {
    last: Option<(f64, [f32; 2], ObjectId)>,
}

impl DoubleClick {
    /// A click at time `t` (seconds) and `px` on object `id`: whether it
    /// is the second click of a double click on the same object.
    pub fn click(&mut self, t: f64, px: [f32; 2], id: Option<ObjectId>) -> bool {
        let Some(id) = id else {
            self.last = None;
            return false;
        };
        let double = self.last.is_some_and(|(at, p, last)| {
            last == id
                && t - at <= DOUBLE_CLICK_SECONDS
                && (p[0] - px[0]).abs() + (p[1] - px[1]).abs() <= DOUBLE_CLICK_PIXELS
        });
        self.last = if double { None } else { Some((t, px, id)) };
        double
    }
}

/// Not in retail: the clicks that summon the port's secret unit
/// (`oxide_hour_logic::kaiju`). This many left clicks on bare ground...
pub const SUMMON_CLICKS: u32 = 30;
/// ...each this close (world units, on the ground plane) to the run's
/// first click...
pub const SUMMON_RADIUS: f32 = 12.0;
/// ...and each at most this long after the one before.
pub const SUMMON_GAP_SECONDS: f64 = 1.0;

/// The run of clicks toward a summon. Any click that does not count
/// ([`SummonClicks::reset`]) starts it again.
#[derive(Debug, Default, Clone, Copy)]
pub struct SummonClicks {
    /// The run's first click and its count so far.
    anchor: Option<[f32; 3]>,
    count: u32,
    last: f64,
}

impl SummonClicks {
    /// A left click at time `t` (seconds) on the ground at `at`, which
    /// picked no object. Returns the spot to summon at when it completes
    /// the run, which then starts again.
    pub fn ground_click(&mut self, t: f64, at: [f32; 3]) -> Option<[f32; 3]> {
        let near = |a: [f32; 3]| ((a[0] - at[0]).powi(2) + (a[1] - at[1]).powi(2)).sqrt();
        match self.anchor {
            Some(anchor)
                if t - self.last <= SUMMON_GAP_SECONDS && near(anchor) <= SUMMON_RADIUS =>
            {
                self.count += 1;
            }
            _ => {
                self.anchor = Some(at);
                self.count = 1;
            }
        }
        self.last = t;
        if self.count < SUMMON_CLICKS {
            return None;
        }
        let anchor = self.anchor;
        self.reset();
        anchor
    }

    /// A click on an object, a right click, a drag, a control bar or radar
    /// click, or a mode: the run ends.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// One drawable of `TheGameClient`'s list as the cycling keys see it; the
/// list is prepended, so the first is the newest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawableRef {
    pub id: ObjectId,
    pub position: [f32; 3],
    /// `isLocallyControlled`.
    pub own: bool,
    /// `Object::isMobile`.
    pub mobile: bool,
    pub contained: bool,
    pub no_select: bool,
    pub dozer: bool,
}

/// `MSG_META_SELECT_NEXT_UNIT` and its siblings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cycle {
    NextUnit,
    PrevUnit,
    NextWorker,
    PrevWorker,
}

/// The drawable `CommandXlat`'s cycling key selects, as its loops walk the
/// list: with nothing selected the next keys search from the last (oldest)
/// drawable towards the first and the previous keys test only the first;
/// otherwise the next keys walk towards the first from the selected
/// drawable and wrap to the last, the previous keys walk towards the last
/// and wrap to the first, each with retail's predicates and its wrap
/// quirks (`hack`). `None` when nothing qualifies.
pub fn cycle_pick(list: &[DrawableRef], selected: &[ObjectId], kind: Cycle) -> Option<usize> {
    let n = list.len();
    if n == 0 {
        return None;
    }
    let is_selected = |i: usize| selected.contains(&list[i].id);
    let unit = |d: &DrawableRef| d.own && d.mobile && !d.contained && !d.no_select;
    let worker = |d: &DrawableRef| d.own && !d.contained && d.dozer;
    let Some(&first_selected) = selected.first() else {
        return match kind {
            Cycle::NextUnit => (0..n).rev().find(|&i| unit(&list[i])),
            Cycle::NextWorker => (0..n).rev().find(|&i| worker(&list[i])),
            // `temp = firstDrawable(); temp; temp = temp->getPrevDrawable()`:
            // the first's previous is null.
            Cycle::PrevUnit => unit(&list[0]).then_some(0),
            Cycle::PrevWorker => (list[0].mobile && worker(&list[0])).then_some(0),
        };
    };
    let s = list.iter().position(|d| d.id == first_selected)?;
    if !list[s].own {
        return None;
    }
    let prev = |i: Option<usize>| i.and_then(|i| i.checked_sub(1));
    let next = |i: Option<usize>| i.and_then(|i| (i + 1 < n).then_some(i + 1));
    let cap = 4 * n + 8;
    match kind {
        Cycle::NextUnit | Cycle::NextWorker => {
            let pred = |i: usize| match kind {
                Cycle::NextUnit => unit(&list[i]),
                _ => worker(&list[i]),
            };
            let (mut temp, mut hack) = (prev(Some(s)), false);
            for _ in 0..cap {
                if temp == Some(s) {
                    return None;
                }
                if hack {
                    temp = next(temp);
                    hack = false;
                }
                match temp {
                    None => {
                        temp = Some(n - 1);
                        hack = true;
                    }
                    Some(t) if pred(t) => return Some(t),
                    Some(_) => {}
                }
                temp = prev(temp);
            }
            None
        }
        Cycle::PrevUnit | Cycle::PrevWorker => {
            let base = |i: usize| {
                let d = &list[i];
                !is_selected(i) && d.mobile && d.own && !d.contained
            };
            // The wrapped first's own test, and the walk's.
            let (wrapped, walk): (&dyn Fn(usize) -> bool, &dyn Fn(usize) -> bool) = match kind {
                Cycle::PrevUnit => (&|i| base(i) && !list[i].no_select, &base),
                _ => (&base, &|i| base(i) && list[i].dozer),
            };
            let (mut temp, mut hack) = (next(Some(s)), false);
            for _ in 0..cap {
                if temp == Some(s) {
                    return None;
                }
                if hack {
                    temp = Some(0);
                    hack = false;
                    if temp == Some(s) {
                        return None;
                    }
                }
                match temp {
                    None => {
                        temp = Some(0);
                        hack = true;
                        if next(Some(0)) == Some(s) && wrapped(0) {
                            return Some(0);
                        }
                    }
                    Some(t) if walk(t) => return Some(t),
                    Some(_) => {}
                }
                temp = next(temp);
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawable(id: ObjectId, own: bool) -> DrawableRef {
        DrawableRef {
            id,
            position: [0.0; 3],
            own,
            mobile: true,
            contained: false,
            no_select: false,
            dozer: false,
        }
    }

    #[test]
    fn the_next_unit_walks_to_newer_drawables_and_wraps_to_the_oldest() {
        // Newest first: ids 5, 4, 3 (an enemy), 2, 1.
        let list: Vec<DrawableRef> = [5, 4, 3, 2, 1]
            .iter()
            .map(|&id| drawable(id, id != 3))
            .collect();
        assert_eq!(cycle_pick(&list, &[], Cycle::NextUnit), Some(4));
        assert_eq!(cycle_pick(&list, &[2], Cycle::NextUnit), Some(1));
        assert_eq!(cycle_pick(&list, &[5], Cycle::NextUnit), Some(4));
        assert_eq!(cycle_pick(&list, &[1], Cycle::NextUnit), Some(3));
        // Previous: towards older drawables, wrapping to the newest.
        assert_eq!(cycle_pick(&list, &[4], Cycle::PrevUnit), Some(3));
        assert_eq!(cycle_pick(&list, &[1], Cycle::PrevUnit), Some(0));
        // Nothing selected: only the newest is tried.
        assert_eq!(cycle_pick(&list, &[], Cycle::PrevUnit), Some(0));
        let mut enemy_first = list.clone();
        enemy_first[0].own = false;
        assert_eq!(cycle_pick(&enemy_first, &[], Cycle::PrevUnit), None);
    }

    #[test]
    fn the_next_unit_skips_the_oldest_when_the_selection_is_next_to_it() {
        // Retail's wrap lands on the selection before testing the last.
        let list: Vec<DrawableRef> = [3, 2, 1].iter().map(|&id| drawable(id, true)).collect();
        assert_eq!(cycle_pick(&list, &[2], Cycle::NextUnit), Some(0));
        let mut only = list.clone();
        only[0].own = false;
        assert_eq!(cycle_pick(&only, &[2], Cycle::NextUnit), None);
    }

    #[test]
    fn workers_are_the_own_dozers() {
        let mut list: Vec<DrawableRef> =
            [4, 3, 2, 1].iter().map(|&id| drawable(id, true)).collect();
        list[1].dozer = true;
        list[3].dozer = true;
        assert_eq!(cycle_pick(&list, &[], Cycle::NextWorker), Some(3));
        assert_eq!(cycle_pick(&list, &[1], Cycle::NextWorker), Some(1));
        assert_eq!(cycle_pick(&list, &[3], Cycle::PrevWorker), Some(3));
    }

    #[test]
    fn modifiers_pick_the_team_message() {
        assert_eq!(team_message(3, true, false), 1009);
        assert_eq!(team_message(3, true, true), 1009);
        assert_eq!(team_message(3, false, true), 1029);
        assert_eq!(team_message(3, false, false), 1019);
    }

    #[test]
    fn the_border_scrolls() {
        let size = [800.0, 600.0];
        assert_eq!(edge_scroll([400.0, 300.0], size, true), [0.0, 0.0]);
        assert_eq!(edge_scroll([0.0, 300.0], size, true), [-1.0, 0.0]);
        assert_eq!(edge_scroll([799.0, 0.0], size, true), [1.0, 1.0]);
        assert_eq!(edge_scroll([400.0, 599.0], size, true), [0.0, -1.0]);
        assert_eq!(edge_scroll([0.0, 0.0], size, false), [0.0, 0.0]);
    }

    #[test]
    fn thirty_quick_clicks_on_one_spot_summon() {
        let mut clicks = SummonClicks::default();
        let mut t = 10.0;
        for _ in 0..SUMMON_CLICKS - 1 {
            assert_eq!(clicks.ground_click(t, [100.0, 100.0, 5.0]), None);
            t += 0.2;
        }
        // The spot is the run's first click, though the last strays a bit.
        assert_eq!(
            clicks.ground_click(t, [108.0, 104.0, 5.0]),
            Some([100.0, 100.0, 5.0])
        );
        // The run starts again.
        assert_eq!(clicks.ground_click(t + 0.1, [100.0, 100.0, 5.0]), None);
    }

    #[test]
    fn a_slow_far_or_interrupted_click_starts_the_run_again() {
        let run = |clicks: &mut SummonClicks, from: u32, t: &mut f64| {
            let mut got = None;
            for _ in from..SUMMON_CLICKS {
                got = clicks.ground_click(*t, [0.0, 0.0, 0.0]);
                *t += 0.5;
            }
            got
        };
        // A gap just over a second.
        let mut clicks = SummonClicks::default();
        let mut t = 0.0;
        assert_eq!(run(&mut clicks, 1, &mut t), None);
        t += 0.51;
        assert_eq!(run(&mut clicks, 1, &mut t), None);
        assert!(run(&mut clicks, 29, &mut t).is_some());
        // A click 12.1 units off.
        let mut clicks = SummonClicks::default();
        let mut t = 0.0;
        assert_eq!(run(&mut clicks, 2, &mut t), None);
        assert_eq!(clicks.ground_click(t, [12.1, 0.0, 0.0]), None);
        t += 0.5;
        assert_eq!(run(&mut clicks, 1, &mut t), None);
        assert!(run(&mut clicks, 29, &mut t).is_some());
        // A click on an object.
        let mut clicks = SummonClicks::default();
        let mut t = 0.0;
        assert_eq!(run(&mut clicks, 1, &mut t), None);
        clicks.reset();
        assert_eq!(clicks.ground_click(t, [0.0, 0.0, 0.0]), None);
    }

    #[test]
    fn a_double_click_is_two_quick_clicks_on_one_object() {
        let mut d = DoubleClick::default();
        assert!(!d.click(0.0, [10.0, 10.0], Some(7)));
        assert!(d.click(0.3, [11.0, 10.0], Some(7)));
        // A third click starts again.
        assert!(!d.click(0.4, [11.0, 10.0], Some(7)));
        assert!(!d.click(1.0, [11.0, 10.0], Some(7)));
        assert!(!d.click(1.1, [11.0, 10.0], Some(8)));
        assert!(!d.click(1.2, [11.0, 10.0], None));
        assert!(!d.click(1.3, [11.0, 10.0], Some(8)));
    }
}
