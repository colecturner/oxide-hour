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
