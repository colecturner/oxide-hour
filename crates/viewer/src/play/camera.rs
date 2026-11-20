//! The tactical camera (`W3DView`): its pose, scrolling, zoom and
//! rotation limits, bookmarks, the pan blur, and the projection of the
//! tactical viewport above the command bar.

use super::*;

/// Where the camera looks from, as in watch3d.
#[derive(Debug, Clone, Copy)]
pub(super) struct Camera {
    pub(super) target: [f32; 2],
    pub(super) height: f32,
    pub(super) yaw: f32,
    pub(super) pitch: f32,
    pub(super) ground: f32,
    /// `W3DView::m_FXPitch`, the scripts' pitch: under 1 the camera looks
    /// at a point that much of the way down from it; over 1 it comes that
    /// many times closer above the target.
    pub(super) fx_pitch: f32,
    /// The view's shake: `m_shakeOffset` on the look-at point and the
    /// shakers' `m_shakerAngles`.
    pub(super) shake: [f32; 2],
    pub(super) shaker: [f32; 3],
}

impl Camera {
    pub(super) fn eye(&self) -> Vec3 {
        let mut back = self.height / self.pitch.tan();
        if self.fx_pitch > 1.0 {
            back /= self.fx_pitch;
        }
        let (s, c) = self.yaw.sin_cos();
        [
            self.target[0] + s * back,
            self.target[1] - c * back,
            self.ground + self.height,
        ]
    }

    /// The point looked at: `buildCameraTransform`'s target, raised by an
    /// `m_FXPitch` under 1.
    pub(super) fn look_at(&self) -> Vec3 {
        let z = if self.fx_pitch <= 1.0 {
            self.ground + self.height - self.height * self.fx_pitch
        } else {
            self.ground
        };
        [self.target[0], self.target[1], z]
    }

    pub(super) fn view(&self, width: f32, height: f32) -> View {
        let [dx, dy] = self.shake;
        let [ex, ey, ez] = self.eye();
        let [tx, ty, tz] = self.look_at();
        View {
            eye: [ex + dx, ey + dy, ez],
            target: [tx + dx, ty + dy, tz],
            hfov: HFOV_DEGREES.to_radians(),
            width,
            height,
        }
    }

    pub(super) fn far(&self) -> f32 {
        (self.height * 30.0).max(5000.0)
    }

    /// The tactical view's projection to its own clip space.
    pub(super) fn tactical_proj(&self, view: &View) -> [f32; 16] {
        let look = crate::view_fx::shaken_view(
            &look_at(view.eye, view.target, [0.0, 0.0, 1.0]),
            self.shaker,
        );
        let proj = perspective(
            view.hfov,
            view.width / view.height.max(1.0),
            2.0,
            self.far(),
        );
        mul(&proj, &look)
    }

    /// The projection to the screen's clip space: the tactical view's
    /// (the 50 degree horizontal field of view over the view's own
    /// aspect, `W3DView::setHeight`), in a viewport of the screen's top
    /// `view.height` rows.
    pub(super) fn view_proj(&self, view: &View, screen_height: f32) -> [f32; 16] {
        mul(
            &tactical_viewport(view.height, screen_height),
            &self.tactical_proj(view),
        )
    }

    /// The camera's right and up directions in the world, for the
    /// particles' billboards.
    pub(super) fn axes(&self) -> (Vec3, Vec3) {
        let eye = self.eye();
        let at = self.look_at();
        let f = [at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]];
        let l = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt().max(1e-6);
        let f = f.map(|c| c / l);
        let (s, c) = self.yaw.sin_cos();
        let right = [c, s, 0.0];
        let up = [
            right[1] * f[2] - right[2] * f[1],
            right[2] * f[0] - right[0] * f[2],
            right[0] * f[1] - right[1] * f[0],
        ];
        (right, up)
    }

    pub(super) fn pan(&mut self, right: f32, forward: f32) {
        let (s, c) = self.yaw.sin_cos();
        self.target[0] += c * right - s * forward;
        self.target[1] += s * right + c * forward;
    }
}

/// `ScreenMotionBlurFilter`'s follow modes, counted from the camera's
/// scrolling: `calcDeltaScroll`'s move of the look-at point on the screen
/// since the last update.
#[derive(Debug, Default)]
pub(super) struct PanBlur {
    pub(super) count: i32,
    pub(super) prior: [f32; 2],
    pub(super) ended: bool,
    pub(super) last: Option<[f32; 3]>,
}

impl PanBlur {
    /// The filter's quads for a client update.
    pub(super) fn draw(
        &mut self,
        filter: crate::view_fx::FilterDraw,
        camera: Option<&Camera>,
        view: Option<View>,
    ) -> (crate::screen_filter::ScreenFilter, bool) {
        use crate::screen_filter::{blur_quads, ScreenFilter};
        use crate::view_fx::FilterDraw;
        let at = camera.map(|c| [c.target[0], c.target[1], c.ground]);
        let last = std::mem::replace(&mut self.last, at);
        match filter {
            FilterDraw::None => (ScreenFilter::None, false),
            FilterDraw::Grey { fade, colour } => (ScreenFilter::Grey { fade, colour }, false),
            FilterDraw::Blur {
                count,
                additive,
                skip,
            } => {
                let quads = blur_quads(count, additive, [0.5, 0.5], false);
                (ScreenFilter::Layers { additive, quads }, skip)
            }
            FilterDraw::Pan { factor } => {
                let delta = match (camera, view, last, at) {
                    (Some(c), Some(v), Some(from), Some(to)) => {
                        let vp = c.tactical_proj(&v);
                        match (project(&vp, from), project(&vp, to)) {
                            (Some(a), Some(b)) => [b[0] - a[0], b[1] - a[1]],
                            _ => [0.0; 2],
                        }
                    }
                    _ => [0.0; 2],
                };
                let len = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
                let defaults = crate::view_fx::DEFAULT_PAN_FACTOR as f32;
                let mut count = (len * 200.0 * factor as f32 / defaults) as i32;
                if count < factor / 2 {
                    count = factor / 2;
                }
                if count > factor {
                    count = factor;
                }
                self.count = count;
                self.prior = delta;
                self.ended = false;
                let quads = blur_quads(count, false, [0.5, 0.0], true);
                (
                    ScreenFilter::Layers {
                        additive: false,
                        quads,
                    },
                    false,
                )
            }
            FilterDraw::EndPan if self.ended => (ScreenFilter::None, false),
            FilterDraw::EndPan => {
                let [dx, dy] = self.prior;
                let len = (dx * dx + dy * dy).sqrt();
                let center = if len > 0.0 {
                    [0.5 + 0.5 * (dx / len), 0.5 - 0.5 * (dy / len)]
                } else {
                    [0.5, 0.5]
                };
                self.count -= 1;
                if self.count < 2 {
                    self.ended = true;
                }
                let quads = blur_quads(self.count, false, center, true);
                (
                    ScreenFilter::Layers {
                        additive: false,
                        quads,
                    },
                    false,
                )
            }
        }
    }
}

/// `CameraClass::Project`: a world point's normalized screen position,
/// none outside the frustum.
/// The tactical view's height on a `screen_height` screen: `ShowControlBar`
/// and `ControlBar::setDefaultControlBarConfig` set it to
/// `(Int)(TheDisplay->getHeight() * 0.80f)` while the control bar shows;
/// `HideControlBar` (the letterbox) gives it the whole screen.
pub(super) fn tactical_height(screen_height: f32, bar_shown: bool) -> f32 {
    if bar_shown {
        (screen_height * 0.80).floor().max(1.0)
    } else {
        screen_height
    }
}

/// `ControlBarParent`'s offset below its default place: none in
/// `CONTROL_BAR_STAGE_DEFAULT`; in `setLowControlBarConfig` its top at
/// `TheDisplay->getHeight() - .1 * TheDisplay->getHeight()` (a double,
/// truncated to the `Int` position).
pub(super) fn bar_master_dy(chrome: &crate::chrome::Chrome, low: bool, w: f32, h: f32) -> i32 {
    if !low {
        return 0;
    }
    let Some(default_y) = chrome.default_master_y(w, h) else {
        return 0;
    };
    low_master_y(h) - default_y
}

/// `setLowControlBarConfig`'s `pos.y` on a `screen_height` screen.
pub(super) fn low_master_y(screen_height: f32) -> i32 {
    let height = f64::from(screen_height as i32);
    (height - 0.1 * height) as i32
}

/// `CameraClass::Set_Viewport` of a view `rows` high from the top of a
/// `screen_height` screen: the view's clip y (-1 at its bottom, 1 at its
/// top) to the screen's.
pub(super) fn tactical_viewport(rows: f32, screen_height: f32) -> [f32; 16] {
    let share = rows / screen_height.max(1.0);
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = share;
    m[13] = 1.0 - share;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

pub(super) fn project(view_proj: &[f32; 16], p: [f32; 3]) -> Option<[f32; 2]> {
    let m = view_proj;
    let clip = [0, 1, 2, 3].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]);
    if clip[3] <= 0.0 {
        return None;
    }
    let ndc = [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]];
    (ndc[0].abs() <= 1.0 && ndc[1].abs() <= 1.0 && (0.0..=1.0).contains(&ndc[2]))
        .then_some([ndc[0], ndc[1]])
}

impl App {
    /// `View::shake` (at the view's look-at point when the event has no
    /// epicenter) and `Add_Camera_Shake`.
    pub(super) fn shake_event(
        shake: &mut crate::view_fx::ViewShake,
        camera: Option<&Camera>,
        event: &script_ui::ScriptEvent,
    ) {
        let Some(c) = camera else {
            return;
        };
        match *event {
            script_ui::ScriptEvent::Shake { at, kind } => {
                shake.shake(at.unwrap_or(c.target), c.target, kind);
            }
            script_ui::ScriptEvent::Shaker {
                at,
                amplitude,
                seconds,
                radius,
            } => shake.add_shaker(at, radius, seconds, amplitude),
            _ => {}
        }
    }

    /// The tactical view: the screen's width, and its height less the
    /// control bar's while the bar shows.
    pub(super) fn view(&self) -> Option<View> {
        let (renderer, camera) = (self.renderer.as_ref()?, self.camera.as_ref()?);
        let (w, h) = renderer.size();
        let bar_up = !self.script_ui.control_bar_hidden() && !self.bar_is_low();
        Some(camera.view(w as f32, tactical_height(h.max(1) as f32, bar_up)))
    }

    /// The tactical view looks at a radar point (`TheTacticalView->lookAt`).
    /// The mouse wheel's zoom: `notches` in (positive) or out.
    pub(super) fn wheel_zoom(&mut self, notches: f32) {
        if let Some(camera) = &mut self.camera {
            camera.height = (camera.height / 1.15f32.powf(notches))
                .clamp(self.defaults[2] * 0.25, self.defaults[3] * 8.0);
        }
    }

    pub(super) fn radar_look_at(&mut self, p: Vec3) {
        if let Some(camera) = &mut self.camera {
            camera.target = [p[0], p[1]];
        }
    }

    /// `MSG_META_VIEW_COMMAND_CENTER` (H).
    pub(super) fn view_command_center(&mut self) {
        if let Some([x, y]) = self.latest.as_ref().and_then(|l| l.home) {
            self.radar_look_at([x, y, 0.0]);
        }
    }

    /// `MSG_META_VIEW_TEAMn` (alt and a digit): the camera on the team's
    /// last live object; team 0 does nothing (`group >= 1`).
    pub(super) fn view_team(&mut self, team: usize) {
        if team == 0 {
            return;
        }
        if let Some(p) = self.latest.as_ref().and_then(|l| l.team_views[team]) {
            self.radar_look_at(p);
        }
    }

    /// `MSG_META_SAVE_VIEWn` (ctrl+F1..F8).
    pub(super) fn save_view(&mut self, slot: usize) {
        self.views[slot] = self.camera;
        self.say("GUI:BookmarkXSet", &[&(slot + 1).to_string()]);
    }

    /// `MSG_META_VIEW_VIEWn` (F1..F8); an empty bookmark is the zero
    /// location, which this camera leaves alone.
    pub(super) fn view_view(&mut self, slot: usize) {
        if let (Some(saved), Some(camera)) = (self.views[slot], &mut self.camera) {
            *camera = saved;
        }
    }

    /// `MSG_META_CAMERA_RESET` (keypad 5) and Home: the default height and
    /// angle over the same point.
    pub(super) fn reset_camera(&mut self) {
        if let Some(camera) = &mut self.camera {
            camera.height = self.defaults[3];
            camera.yaw = self.defaults[1].to_radians();
        }
    }

    pub(super) fn screen_point(&self, view: &View, p: Vec3) -> Option<[f32; 2]> {
        let px = view.project(p)?;
        let on_screen = (0.0..view.width).contains(&px[0]) && (30.0..view.height).contains(&px[1]);
        (on_screen && self.hud_hit(px).is_none() && self.radar_point(px).is_none()).then_some(px)
    }
}
