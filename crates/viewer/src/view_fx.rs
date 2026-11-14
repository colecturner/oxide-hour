//! The tactical view's screen shakes: `W3DView::shake`'s damped jolt of
//! the look-at point (scripts' `SCREEN_SHAKE` and the FX lists'
//! `ViewShake`), and the C3 camera shakers (`CAMERA_ADD_SHAKER_AT`) that
//! wobble the camera's axes. The window steps both once a client update.

use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;

/// `GlobalData`'s shake settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShakeSettings {
    /// By `View::CameraShakeType`: subtle, normal, strong, severe,
    /// cinematic extreme and insane.
    pub intensities: [f32; 6],
    /// `m_maxShakeIntensity`.
    pub max_intensity: f32,
    /// `m_maxShakeRange`.
    pub max_range: f32,
}

impl ShakeSettings {
    fn of(g: &iron_dunes_data::global_data::GlobalData) -> Self {
        Self {
            intensities: [
                g.shake_subtle_intensity,
                g.shake_normal_intensity,
                g.shake_strong_intensity,
                g.shake_severe_intensity,
                g.shake_cine_extreme_intensity,
                g.shake_cine_insane_intensity,
            ],
            max_intensity: g.max_shake_intensity,
            max_range: g.max_shake_range,
        }
    }

    /// `GameData.ini`'s, over the defaults.
    pub fn load(fs: &mut FileSystem) -> Self {
        let mut data = iron_dunes_data::GameData::default();
        for name in [
            &b"Data\\INI\\Default\\GameData.ini"[..],
            b"Data\\INI\\GameData.ini",
        ] {
            let mut bytes = Vec::new();
            if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
            }
        }
        Self::of(&data.global_data)
    }
}

impl Default for ShakeSettings {
    fn default() -> Self {
        Self::of(&iron_dunes_data::GameData::default().global_data)
    }
}

/// `MIN_OMEGA`, `MAX_OMEGA` and `END_OMEGA`: 12.5 and 15 turns, and one.
const MIN_OMEGA: f32 = 12.5 * 360.0 * std::f32::consts::PI / 180.0;
const MAX_OMEGA: f32 = 15.0 * 360.0 * std::f32::consts::PI / 180.0;
const END_OMEGA: f32 = 360.0 * std::f32::consts::PI / 180.0;
const MAX_PHI: f32 = 360.0 * std::f32::consts::PI / 180.0;
/// `AXIS_ROTATION`: 7.5, 15 and 5 degrees.
const AXIS_ROTATION: [f32; 3] = [
    7.5 * std::f32::consts::PI / 180.0,
    15.0 * std::f32::consts::PI / 180.0,
    5.0 * std::f32::consts::PI / 180.0,
];

/// `CameraShakeSystemClass::CameraShakerClass`.
#[derive(Debug, Clone, PartialEq)]
struct Shaker {
    position: [f32; 3],
    radius: f32,
    duration: f32,
    intensity: f32,
    elapsed: f32,
    omega: [f32; 3],
    phi: [f32; 3],
}

/// The view's shakes.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewShake {
    settings: ShakeSettings,
    /// `m_shakeIntensity`, `m_shakeAngleCos` and `m_shakeAngleSin`.
    intensity: f32,
    cos: f32,
    sin: f32,
    /// `m_shakeOffset`: added to the look-at point.
    pub offset: [f32; 2],
    shakers: Vec<Shaker>,
    /// `m_shakerAngles`: the camera's turn about its own X, Y and Z.
    pub angles: [f32; 3],
    /// The client's random values (`GameClientRandomValueReal`,
    /// `WWMath::Random_Float`).
    seed: u32,
}

impl ViewShake {
    pub fn new(settings: ShakeSettings) -> Self {
        Self {
            settings,
            intensity: 0.0,
            cos: 0.0,
            sin: 0.0,
            offset: [0.0; 2],
            shakers: Vec::new(),
            angles: [0.0; 3],
            seed: 0x2545_f491,
        }
    }

    fn random(&mut self, lo: f32, hi: f32) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        lo + (self.seed >> 8) as f32 / (1u32 << 24) as f32 * (hi - lo)
    }

    /// `W3DView::shake` of the kind at `epicenter`, the view looking at
    /// `view`: a new direction, and the kind's intensity falling off to
    /// nothing at `m_maxShakeRange`, added on. Past
    /// `m_maxShakeIntensity` it drops to 3.
    pub fn shake(&mut self, epicenter: [f32; 2], view: [f32; 2], kind: usize) {
        let angle = self.random(0.0, 2.0 * std::f32::consts::PI);
        self.cos = angle.cos();
        self.sin = angle.sin();
        let mut intensity = self.settings.intensities.get(kind).copied().unwrap_or(0.0);
        let d = [epicenter[0] - view[0], epicenter[1] - view[1]];
        let dist = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if dist > self.settings.max_range {
            return;
        }
        intensity *= 1.0 - dist / self.settings.max_range;
        self.intensity += intensity;
        if self.intensity > self.settings.max_intensity {
            self.intensity = 3.0;
        }
    }

    /// `CameraShakeSystemClass::Add_Camera_Shake`: `amplitude` degrees for
    /// `duration` seconds within `radius` of `position`.
    pub fn add_shaker(&mut self, position: [f32; 3], radius: f32, duration: f32, amplitude: f32) {
        let omega = [(); 3].map(|_| self.random(MIN_OMEGA, MAX_OMEGA));
        let phi = [(); 3].map(|_| self.random(0.0, MAX_PHI));
        self.shakers.push(Shaker {
            position,
            radius,
            duration,
            intensity: amplitude * std::f32::consts::PI / 180.0,
            elapsed: 0.0,
            omega,
            phi,
        });
    }

    /// A client update (`W3DView::update`, then `buildCameraTransform`'s
    /// shakers seen from `eye`): the jolt swings to the other side three
    /// quarters as far, until under a hundredth; each shaker ages a logic
    /// frame and adds its decaying wobble, with noise.
    pub fn update(&mut self, eye: [f32; 3]) {
        if self.intensity > 0.01 {
            self.offset = [self.intensity * self.cos, self.intensity * self.sin];
            self.intensity *= 0.75;
            self.cos = -self.cos;
            self.sin = -self.sin;
        } else {
            self.intensity = 0.0;
            self.offset = [0.0; 2];
        }
        for s in &mut self.shakers {
            s.elapsed += 1.0 / 30.0;
        }
        self.shakers.retain(|s| s.elapsed < s.duration);
        let mut angles = [0.0f32; 3];
        let shakers = std::mem::take(&mut self.shakers);
        for s in &shakers {
            // `Compute_Rotations`.
            let d = [0, 1, 2].map(|i| eye[i] - s.position[i]);
            let len2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            if len2 > s.radius * s.radius {
                continue;
            }
            let t = s.elapsed;
            let intensity = s.intensity * (1.0 - len2.sqrt() / s.radius) * (1.0 - t / s.duration);
            for i in 0..3 {
                let omega = s.omega[i] + (END_OMEGA - s.omega[i]) * t;
                angles[i] += AXIS_ROTATION[i] * intensity * (omega * t + s.phi[i]).sin();
                let minor = intensity * 0.5;
                for a in &mut angles {
                    *a += self.random(-minor, minor);
                }
            }
        }
        self.shakers = shakers;
        // `WWMath::Clamp`'s result is not kept: the angles are not held.
        self.angles = angles;
    }

    /// Whether the view is still shaking.
    #[cfg(test)]
    pub fn is_shaking(&self) -> bool {
        self.intensity > 0.0 || !self.shakers.is_empty()
    }
}

/// The scripts' view filter calls: `doBlackWhiteMode`,
/// `doCameraMotionBlur`, `doCameraMotionBlurJump` and the follow modes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilterOp {
    /// `CAMERA_BW_MODE_BEGIN` / `_END` over that many frames.
    Bw {
        begin: bool,
        frames: i32,
    },
    /// `CAMERA_MOTION_BLUR`.
    Blur {
        zoom_in: bool,
        saturate: bool,
    },
    /// `CAMERA_MOTION_BLUR_JUMP`: in, a look at the waypoint, out.
    BlurJump {
        to: [f32; 2],
        saturate: bool,
    },
    /// `CAMERA_MOTION_BLUR_FOLLOW` with its pan factor, and
    /// `CAMERA_MOTION_BLUR_END_FOLLOW`.
    BlurFollow(i32),
    BlurEndFollow,
}

/// `FilterTypes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilterType {
    Null,
    Bw,
    MotionBlur,
    Default,
}

/// `FilterModes`.
const FM_NULL_MODE: i32 = 0;
const FM_VIEW_BW_BLACK_AND_WHITE: i32 = 1;
const FM_VIEW_BW_RED_AND_WHITE: i32 = 2;
const FM_VIEW_BW_GREEN_AND_WHITE: i32 = 3;
const FM_VIEW_MB_IN_AND_OUT_ALPHA: i32 = 6;
const FM_VIEW_MB_IN_AND_OUT_SATURATE: i32 = 7;
const FM_VIEW_MB_IN_ALPHA: i32 = 8;
const FM_VIEW_MB_OUT_ALPHA: i32 = 9;
const FM_VIEW_MB_IN_SATURATE: i32 = 10;
const FM_VIEW_MB_OUT_SATURATE: i32 = 11;
const FM_VIEW_MB_END_PAN_ALPHA: i32 = 12;
const FM_VIEW_DEFAULT: i32 = 13;
const FM_VIEW_MB_PAN_ALPHA: i32 = 14;
/// `ScreenMotionBlurFilter`'s `COUNT_STEP` and `DEFAULT_PAN_FACTOR`.
const COUNT_STEP: i32 = 5;
pub const DEFAULT_PAN_FACTOR: i32 = 30;

/// What a draw of the view's filter shows.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum FilterDraw {
    #[default]
    None,
    /// `ScreenBWFilter`: `fade` of the way to grey tinted `colour`.
    Grey {
        fade: f32,
        colour: [f32; 3],
    },
    /// The motion blur at `count`; `skip` keeps the last scene drawn.
    Blur {
        count: i32,
        additive: bool,
        skip: bool,
    },
    /// The follow modes, which the window counts from its scrolling.
    Pan {
        factor: i32,
    },
    EndPan,
}

/// `W3DView`'s `m_viewFilter` and `m_viewFilterMode`, with the black and
/// white filter's fade and the motion blur filter's count (their
/// statics and members).
#[derive(Debug, Clone, PartialEq)]
pub struct ViewFilters {
    filter: FilterType,
    mode: i32,
    fade_frames: i32,
    cur_fade_frame: i32,
    cur_fade_value: f32,
    fade_direction: i32,
    decrement: bool,
    max_count: i32,
    additive: bool,
    do_zoom_to: bool,
    pan_factor: i32,
    skip_render: bool,
    /// `m_zoomToPos` while `m_zoomToValid`.
    zoom_to: Option<[f32; 2]>,
}

impl Default for ViewFilters {
    fn default() -> Self {
        Self {
            filter: FilterType::Default,
            mode: FM_VIEW_DEFAULT,
            fade_frames: 0,
            cur_fade_frame: 0,
            cur_fade_value: 0.0,
            fade_direction: 0,
            decrement: false,
            max_count: 0,
            additive: false,
            do_zoom_to: false,
            pan_factor: DEFAULT_PAN_FACTOR,
            skip_render: false,
            zoom_to: None,
        }
    }
}

impl ViewFilters {
    /// `W3DShaderManager::filterSetup`: the motion blur's `setup`; the
    /// others need none. No filter has nothing to set up.
    fn setup(&mut self, filter: FilterType, mode: i32) -> bool {
        match filter {
            FilterType::Null => false,
            FilterType::Bw | FilterType::Default => true,
            FilterType::MotionBlur => {
                self.additive = matches!(
                    mode,
                    FM_VIEW_MB_IN_AND_OUT_SATURATE
                        | FM_VIEW_MB_IN_SATURATE
                        | FM_VIEW_MB_OUT_SATURATE
                );
                self.do_zoom_to = matches!(
                    mode,
                    FM_VIEW_MB_IN_AND_OUT_SATURATE | FM_VIEW_MB_IN_AND_OUT_ALPHA
                );
                if mode >= FM_VIEW_MB_PAN_ALPHA {
                    self.pan_factor = mode - FM_VIEW_MB_PAN_ALPHA;
                    if self.pan_factor < 1 {
                        self.pan_factor = DEFAULT_PAN_FACTOR;
                    }
                }
                if mode != FM_VIEW_MB_END_PAN_ALPHA {
                    self.max_count = 0;
                }
                self.decrement = false;
                self.skip_render = false;
                if matches!(mode, FM_VIEW_MB_OUT_SATURATE | FM_VIEW_MB_OUT_ALPHA) {
                    self.max_count = crate::screen_filter::MAX_COUNT;
                    self.decrement = true;
                }
                true
            }
        }
    }

    /// `setViewFilterMode`: kept unless the filter's setup fails.
    fn set_mode(&mut self, mode: i32) -> bool {
        let old = self.mode;
        self.mode = mode;
        if mode != FM_NULL_MODE && self.filter != FilterType::Null && !self.setup(self.filter, mode)
        {
            self.mode = old;
            return false;
        }
        true
    }

    /// `setViewFilter`.
    fn set_filter(&mut self, filter: FilterType) -> bool {
        let old = self.filter;
        self.filter = filter;
        if self.mode != FM_NULL_MODE && filter != FilterType::Null && !self.setup(filter, self.mode)
        {
            self.filter = old;
            return false;
        }
        true
    }

    /// `setFadeParameters`.
    fn set_fade(&mut self, frames: i32, direction: i32) {
        self.cur_fade_frame = 0;
        self.fade_frames = frames;
        self.fade_direction = direction;
    }

    /// A script's filter call.
    pub fn apply(&mut self, op: FilterOp) {
        match op {
            FilterOp::Bw {
                begin: true,
                frames,
            } => {
                self.set_mode(FM_VIEW_BW_BLACK_AND_WHITE);
                self.set_filter(FilterType::Bw);
                self.set_fade(frames, 1);
            }
            FilterOp::Bw {
                begin: false,
                frames,
            } => {
                if self.filter == FilterType::Bw {
                    self.set_fade(frames, -1);
                }
            }
            FilterOp::Blur { zoom_in, saturate } => {
                if self.set_filter(FilterType::MotionBlur) {
                    let mode = match (saturate, zoom_in) {
                        (true, true) => FM_VIEW_MB_IN_SATURATE,
                        (true, false) => FM_VIEW_MB_OUT_SATURATE,
                        (false, true) => FM_VIEW_MB_IN_ALPHA,
                        (false, false) => FM_VIEW_MB_OUT_ALPHA,
                    };
                    if !self.set_mode(mode) {
                        self.set_filter(FilterType::Null);
                    }
                }
            }
            FilterOp::BlurJump { to, saturate } => {
                // The motion blur always sets up here, so retail's fallback
                // (a look at the point at once) never runs.
                if self.set_filter(FilterType::MotionBlur) {
                    let mode = if saturate {
                        FM_VIEW_MB_IN_AND_OUT_SATURATE
                    } else {
                        FM_VIEW_MB_IN_AND_OUT_ALPHA
                    };
                    if self.set_mode(mode) {
                        self.zoom_to = Some(to);
                    } else {
                        self.set_filter(FilterType::Null);
                    }
                }
            }
            FilterOp::BlurFollow(factor) => {
                self.set_mode(FM_VIEW_MB_PAN_ALPHA + factor);
                self.set_filter(FilterType::MotionBlur);
            }
            FilterOp::BlurEndFollow => {
                self.set_mode(FM_VIEW_MB_END_PAN_ALPHA);
                self.set_filter(FilterType::MotionBlur);
            }
        }
    }

    /// `isCameraMovementFinished`'s first test: the motion blur's zooms
    /// count as a finished camera movement.
    pub fn blur_moves(&self) -> bool {
        self.filter == FilterType::MotionBlur
            && (FM_VIEW_MB_IN_AND_OUT_ALPHA..=FM_VIEW_MB_OUT_SATURATE).contains(&self.mode)
    }

    /// `W3DView::draw`'s filter, once a logic frame: what it draws, and
    /// where the motion blur jump looks at its peak. An effect that ends
    /// leaves the default filter. The follow modes' counts are the
    /// window's (they come from its scrolling), so they never end here;
    /// once ended, retail's default filter is no more black and white
    /// than their mode is.
    pub fn draw(&mut self) -> (FilterDraw, Option<[f32; 2]>) {
        if self.mode == FM_NULL_MODE {
            return (FilterDraw::None, None);
        }
        let skip = match self.filter {
            FilterType::Null => return (FilterDraw::None, None),
            FilterType::Bw => false,
            FilterType::MotionBlur => self.skip_render,
            // `ScreenDefaultFilter` only draws smudges: its pre-render
            // fails, which ends the effect.
            FilterType::Default => {
                self.filter = FilterType::Default;
                self.mode = FM_VIEW_DEFAULT;
                return (FilterDraw::None, None);
            }
        };
        let (go_on, draw, look) = match self.filter {
            FilterType::Bw => self.bw_post(),
            _ => self.blur_post(skip),
        };
        if !go_on {
            self.filter = FilterType::Default;
            self.mode = FM_VIEW_DEFAULT;
        }
        (draw, look)
    }

    /// `ScreenBWFilter::set`'s fade, a frame on; a fade out over clears
    /// the filter.
    fn bw_post(&mut self) -> (bool, FilterDraw, Option<[f32; 2]>) {
        let mode = self.mode;
        if self.fade_direction > 0 {
            self.cur_fade_frame += 1;
            if self.cur_fade_frame < self.fade_frames {
                self.cur_fade_value = self.cur_fade_frame as f32 / self.fade_frames as f32;
            } else {
                self.cur_fade_frame = 0;
                self.cur_fade_value = 1.0;
                self.fade_direction = 0;
            }
        } else if self.fade_direction < 0 {
            self.cur_fade_frame += 1;
            if self.cur_fade_frame < self.fade_frames {
                self.cur_fade_value = 1.0 - self.cur_fade_frame as f32 / self.fade_frames as f32;
            } else {
                self.cur_fade_value = 0.0;
                self.set_mode(FM_NULL_MODE);
                self.set_filter(FilterType::Null);
                self.cur_fade_frame = 0;
                self.fade_direction = 0;
            }
        }
        let colour = match mode {
            FM_VIEW_BW_RED_AND_WHITE => [1.0, 0.0, 0.0],
            FM_VIEW_BW_GREEN_AND_WHITE => [0.0, 1.0, 0.0],
            _ => [1.0; 3],
        };
        let draw = FilterDraw::Grey {
            fade: self.cur_fade_value,
            colour,
        };
        (true, draw, None)
    }

    /// `ScreenMotionBlurFilter::postRender`'s count: up a step a frame to
    /// the top, where the jump looks at its point and comes back down
    /// (the others end there), then down to nothing. The scene is frozen
    /// between the ends.
    fn blur_post(&mut self, skip: bool) -> (bool, FilterDraw, Option<[f32; 2]>) {
        if self.mode >= FM_VIEW_MB_PAN_ALPHA {
            self.decrement = false;
            self.skip_render = false;
            let factor = self.pan_factor;
            return (true, FilterDraw::Pan { factor }, None);
        }
        if self.mode == FM_VIEW_MB_END_PAN_ALPHA {
            self.decrement = false;
            self.skip_render = false;
            return (true, FilterDraw::EndPan, None);
        }
        let mut go_on = true;
        let mut look = None;
        self.skip_render = false;
        if self.decrement {
            self.max_count -= COUNT_STEP;
            if self.max_count < 1 {
                self.decrement = false;
                go_on = false;
            } else {
                self.skip_render = true;
            }
        } else {
            self.max_count += COUNT_STEP;
            if self.max_count >= crate::screen_filter::MAX_COUNT {
                self.decrement = true;
                match self.zoom_to.filter(|_| self.do_zoom_to) {
                    Some(to) => look = Some(to),
                    None => go_on = false,
                }
            } else {
                self.skip_render = true;
            }
        }
        if !go_on {
            self.zoom_to = None;
        }
        let draw = FilterDraw::Blur {
            count: self.max_count,
            additive: self.additive,
            skip,
        };
        (go_on, draw, look)
    }
}

/// The view matrix turned by the shaker's angles: `Rotate_X`, `Rotate_Y`
/// then `Rotate_Z` of the camera's own transform, which turns the world
/// the other way before the look-at.
pub fn shaken_view(view: &[f32; 16], angles: [f32; 3]) -> [f32; 16] {
    if angles == [0.0; 3] {
        return *view;
    }
    let mut out = *view;
    for (axis, angle) in angles.iter().enumerate() {
        out = crate::render3d::mul(&rotation(axis, -angle), &out);
    }
    out
}

/// A column-major rotation about the X, Y or Z axis.
fn rotation(axis: usize, angle: f32) -> [f32; 16] {
    let (s, c) = angle.sin_cos();
    let mut m = [0.0; 16];
    m[15] = 1.0;
    let (a, b) = match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    m[axis * 5] = 1.0;
    // Column a holds (c, s) in rows a and b; column b holds (-s, c).
    m[a * 4 + a] = c;
    m[a * 4 + b] = s;
    m[b * 4 + a] = -s;
    m[b * 4 + b] = c;
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shake_swings_back_and_dies_down() {
        let mut v = ViewShake::new(ShakeSettings::default());
        // Normal (1.0) at half the 150 range: 0.5.
        v.shake([75.0, 0.0], [0.0, 0.0], 1);
        v.update([0.0; 3]);
        let first = v.offset;
        assert!(((first[0].powi(2) + first[1].powi(2)).sqrt() - 0.5).abs() < 1e-5);
        v.update([0.0; 3]);
        assert!((v.offset[0] + first[0] * 0.75).abs() < 1e-5);
        for _ in 0..20 {
            v.update([0.0; 3]);
        }
        assert_eq!(v.offset, [0.0; 2]);
        assert!(!v.is_shaking());
        // Out of range: nothing.
        v.shake([151.0, 0.0], [0.0, 0.0], 3);
        v.update([0.0; 3]);
        assert_eq!(v.offset, [0.0; 2]);
    }

    #[test]
    fn a_shaker_wobbles_within_its_radius_until_it_expires() {
        let mut v = ViewShake::new(ShakeSettings::default());
        v.add_shaker([0.0, 0.0, 0.0], 100.0, 1.0, 5.0);
        v.update([500.0, 0.0, 0.0]);
        assert_eq!(v.angles, [0.0; 3]);
        v.update([10.0, 0.0, 0.0]);
        assert!(v.angles.iter().any(|a| a.abs() > 1e-4));
        for _ in 0..30 {
            v.update([10.0, 0.0, 0.0]);
        }
        assert_eq!(v.angles, [0.0; 3]);
        assert!(!v.is_shaking());
    }

    #[test]
    fn black_and_white_fades_in_and_out() {
        let mut f = ViewFilters::default();
        f.apply(FilterOp::Bw {
            begin: true,
            frames: 4,
        });
        let fades: Vec<f32> = (0..5)
            .map(|_| match f.draw().0 {
                FilterDraw::Grey { fade, .. } => fade,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(fades, [0.25, 0.5, 0.75, 1.0, 1.0]);
        f.apply(FilterOp::Bw {
            begin: false,
            frames: 2,
        });
        let grey = |fade| FilterDraw::Grey {
            fade,
            colour: [1.0; 3],
        };
        assert_eq!(f.draw().0, grey(0.5));
        assert_eq!(f.draw().0, grey(0.0));
        assert_eq!(f.draw().0, FilterDraw::None);
        // Ending it again does nothing: the filter is gone.
        f.apply(FilterOp::Bw {
            begin: false,
            frames: 2,
        });
        assert_eq!(f.draw().0, FilterDraw::None);
    }

    #[test]
    fn the_motion_blur_jump_looks_at_its_peak() {
        let mut f = ViewFilters::default();
        f.apply(FilterOp::BlurJump {
            to: [10.0, 20.0],
            saturate: false,
        });
        assert!(f.blur_moves());
        let mut counts = Vec::new();
        let mut looked = None;
        for frame in 0..30 {
            let (draw, look) = f.draw();
            if let Some(at) = look {
                looked = Some((frame, at));
            }
            match draw {
                FilterDraw::Blur { count, skip, .. } => counts.push((count, skip)),
                FilterDraw::None => break,
                other => panic!("{other:?}"),
            }
        }
        // Up by 5 to 60 (frozen after the first), the look, down to 0.
        assert_eq!(counts.len(), 24);
        assert_eq!(counts[0], (5, false));
        assert_eq!(counts[1], (10, true));
        assert_eq!(counts[11], (60, true));
        assert_eq!(counts[12], (55, false));
        assert_eq!(counts[23], (0, true));
        assert_eq!(looked, Some((11, [10.0, 20.0])));
        assert!(!f.blur_moves());
        // A plain zoom in ends at the top.
        f.apply(FilterOp::Blur {
            zoom_in: true,
            saturate: true,
        });
        let n = std::iter::from_fn(|| match f.draw().0 {
            FilterDraw::Blur { additive, .. } => Some(additive),
            _ => None,
        })
        .inspect(|additive| assert!(additive))
        .count();
        assert_eq!(n, 12);
    }

    #[test]
    fn rotations_turn_the_axes() {
        // A quarter turn about Z takes X to Y.
        let m = rotation(2, std::f32::consts::FRAC_PI_2);
        let x = [m[0], m[1], m[2]];
        assert!((x[0]).abs() < 1e-6 && (x[1] - 1.0).abs() < 1e-6);
        // About X takes Y to Z.
        let m = rotation(0, std::f32::consts::FRAC_PI_2);
        assert!((m[4 + 2] - 1.0).abs() < 1e-6);
        // About Y takes Z to X.
        let m = rotation(1, std::f32::consts::FRAC_PI_2);
        assert!((m[8] - 1.0).abs() < 1e-6);
    }
}
