//! `play`'s input helpers that do not need the window: the team keys
//! (`CommandXlat`'s `MSG_META_CREATE_TEAMn`/`SELECT_TEAMn`/`ADD_TEAMn`),
//! the double click (`SelectionXlat`'s select-all-of-type) and the edge
//! scroll.

use iron_dunes_logic::dispatch::selection::{MSG_ADD_TEAM0, MSG_CREATE_TEAM0, MSG_SELECT_TEAM0};
use iron_dunes_logic::object::ObjectId;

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

#[cfg(test)]
mod tests {
    use super::*;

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
